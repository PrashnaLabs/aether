use std::collections::HashMap;
use std::sync::Arc;

use adk_rust::GenerateContentConfig;
use adk_rust::model::deepseek::{ReasoningEffort, ThinkingMode};
use adk_rust::model::retry::RetryConfig;
use adk_rust::prelude::*;
use aether_core::{
    Attachment, DIRECT_INLINE_BYTES, INLINE_TEXT_BYTES, Provider, Reasoning, Settings, Skill,
    Update, is_text,
};
use futures::StreamExt;
use futures::channel::mpsc::UnboundedSender;

use crate::agent::{AGENT, APP, USER};
use crate::events;
use crate::failover::Failover;

const BASE_PROMPT: &str = "You are a helpful assistant.";
const SEARCH_PROMPT: &str = "Use the web_search tool for recent events or facts you are unsure \
    of, and cite the URLs you used.";
const ASK_PROMPT: &str = "If you need a decision or a detail only the user can give, ask with \
    ask_user instead of guessing.";
const PLAN_PROMPT: &str = "Plan mode is on. Before doing the work, call propose_plan with a \
    short numbered plan and wait. Follow the approved plan; if it's rejected, revise it with the \
    feedback and propose it again.";
const SKILLS_PROMPT: &str = "You have skills: instructions for particular kinds of tasks. When a \
    request matches a skill below, call load_skill with its name before answering, then follow \
    what it returns.";
const INVOKED_PROMPT: &str = "The user invoked these skills for this message. Follow them:";
/// Long descriptions are cut in the catalog; the full skill loads on demand.
const MAX_DESCRIPTION: usize = 400;

/// Everything needed to answer one user message.
pub(crate) struct Turn {
    /// API keys as (name, key), in the order they're tried.
    pub keys: Vec<(String, String)>,
    pub settings: Settings,
    pub sessions: Arc<InMemorySessionService>,
    pub session: String,
    pub tools: Vec<Arc<dyn Tool>>,
    pub skills: Vec<Skill>,
    pub invoked: Vec<Skill>,
}

impl Turn {
    pub async fn run(
        self,
        text: String,
        attachments: Vec<Attachment>,
        tx: &UnboundedSender<Update>,
    ) -> Result<()> {
        let content = tokio::task::spawn_blocking(move || user_content(text, &attachments))
            .await
            .map_err(|e| AdkError::agent(format!("attachment read failed: {e}")))??;
        let provider = self.settings.provider();
        let model = self.settings.api_model(provider);
        let llm: Arc<dyn Llm> = match provider {
            Provider::Local => Arc::new(LocalLlm::new(&self.settings.local_base(), model)?),
            _ => {
                // with no key the provider's own error explains what's missing
                let keys = if self.keys.is_empty() { vec![Default::default()] } else { self.keys };
                let reasoning = self.settings.reasoning;
                let clients =
                    keys.into_iter()
                        .map(|(name, key)| {
                            let llm: Arc<dyn Llm> = match provider {
                                Provider::DeepSeek => Arc::new(DeepSeekClient::new(
                                    deepseek_config(key, model.clone(), reasoning),
                                )?),
                                _ => Arc::new(OpenRouterClient::new(OpenRouterConfig::new(
                                    key,
                                    model.clone(),
                                ))?),
                            };
                            Ok((name, llm))
                        })
                        .collect::<Result<Vec<_>>>()?;
                Arc::new(Failover::new(clients, tx.clone()))
            }
        };
        let agent = self
            .tools
            .into_iter()
            .fold(LlmAgentBuilder::new(AGENT), |agent, tool| agent.tool(tool))
            .model(llm)
            .generate_content_config(request_config(provider, self.settings.reasoning)?)
            .instruction(system_prompt(&self.settings, &self.skills, &self.invoked))
            .build()?;
        let runner = Runner::builder()
            .app_name(APP)
            .agent(Arc::new(agent))
            .session_service(self.sessions)
            .build()?;
        let mut events = runner.run_str(USER, &self.session, content).await?;
        let mut inputs = HashMap::new();
        while let Some(event) = events.next().await {
            for update in events::to_updates(event, &mut inputs) {
                if tx.unbounded_send(update).is_err() {
                    return Ok(());
                }
            }
        }
        Ok(())
    }
}

fn user_content(text: String, files: &[Attachment]) -> Result<Content> {
    let mut content = Content::new("user");
    // an empty text part next to files can be refused upstream
    if !text.is_empty() || files.is_empty() {
        content = content.with_text(text);
    }
    for f in files {
        let bytes =
            std::fs::read(&f.path).map_err(|e| AdkError::agent(format!("{}: {e}", f.name)))?;
        if bytes.len() as u64 > DIRECT_INLINE_BYTES {
            return Err(AdkError::agent(format!("{} is over 10 MB", f.name)));
        }
        let inline = is_text(&f.mime) && bytes.len() as u64 <= INLINE_TEXT_BYTES;
        content = match std::str::from_utf8(&bytes) {
            Ok(contents) if inline => {
                content.with_text(format!("File: {}\n```\n{contents}\n```", f.name))
            }
            _ => content.with_inline_data(&f.mime, bytes),
        };
    }
    Ok(content)
}

/// A local OpenAI-compatible server (Ollama, LM Studio, llama.cpp, vLLM).
/// ponytail: rides DeepSeek's client, which sends plain chat completions to any
/// base URL; move to adk's `OpenAICompatible` (the `openai` feature) if a server needs more.
pub(crate) struct LocalLlm(DeepSeekClient);

impl LocalLlm {
    pub(crate) fn new(base: &str, model: String) -> Result<Self> {
        let mut config = DeepSeekConfig::new("local", model);
        config.base_url = Some(base.into());
        // a server that isn't running won't start between retries
        Ok(Self(DeepSeekClient::new(config)?.with_retry_config(RetryConfig::disabled())))
    }
}

/// DeepSeek's client names itself in errors; a local chat's errors name the server.
pub(crate) fn local_error(mut e: AdkError) -> AdkError {
    e.message = e
        .message
        .replace("DeepSeek API request failed", "Couldn't reach the local model server")
        .replace("DeepSeek API error", "Local model server error")
        .replace(
            "invalid DeepSeek event data",
            "the local model server sent a reply Aether can't read",
        );
    e
}

#[async_trait]
impl Llm for LocalLlm {
    fn name(&self) -> &str {
        "local"
    }

    async fn generate_content(
        &self,
        req: LlmRequest,
        stream: bool,
    ) -> Result<adk_rust::LlmResponseStream> {
        let replies = self.0.generate_content(req, stream).await.map_err(local_error)?;
        Ok(Box::pin(replies.map(|reply| reply.map_err(local_error))))
    }
}

/// DeepSeek takes thinking on or off plus `high` or `max`; Off leaves the model's default.
pub(crate) fn deepseek_config(key: String, model: String, reasoning: Reasoning) -> DeepSeekConfig {
    let mut config = DeepSeekConfig::new(key, model);
    if reasoning != Reasoning::Off {
        config.thinking = Some(ThinkingMode::Enabled);
        config.reasoning_effort = Some(match reasoning {
            Reasoning::High => ReasoningEffort::Max,
            _ => ReasoningEffort::High,
        });
    }
    config
}

/// OpenRouter's reasoning request; DeepSeek's lives in its client config.
fn request_config(provider: Provider, reasoning: Reasoning) -> Result<GenerateContentConfig> {
    let mut config = GenerateContentConfig::default();
    if let Some(effort) = reasoning.effort().filter(|_| provider == Provider::OpenRouter) {
        OpenRouterRequestOptions::default()
            .with_reasoning(OpenRouterReasoningConfig {
                effort: Some(effort.into()),
                ..Default::default()
            })
            .insert_into_config(&mut config)?;
    }
    Ok(config)
}

fn system_prompt(settings: &Settings, skills: &[Skill], invoked: &[Skill]) -> String {
    let mut prompt = format!("{BASE_PROMPT} {ASK_PROMPT}");
    if settings.web_search {
        prompt = format!("{prompt} {SEARCH_PROMPT}");
    }
    if settings.plan_mode {
        prompt = format!("{prompt}\n\n{PLAN_PROMPT}");
    }
    if !skills.is_empty() {
        prompt = format!("{prompt}\n\n{SKILLS_PROMPT}");
        for skill in skills {
            let description: String = skill.description.chars().take(MAX_DESCRIPTION).collect();
            prompt = format!("{prompt}\n- {}: {description}", skill.name);
        }
    }
    if !invoked.is_empty() {
        prompt = format!("{prompt}\n\n{INVOKED_PROMPT}");
        for skill in invoked {
            prompt = format!("{prompt}\n\n## {}\n{}", skill.name, skill.instructions.trim());
        }
    }
    let instructions = settings.instructions.trim();
    if !instructions.is_empty() {
        prompt = format!("{prompt}\n\nUser instructions:\n{instructions}");
    }
    prompt
}

#[cfg(test)]
#[path = "../tests/unit/turn.rs"]
mod tests;
