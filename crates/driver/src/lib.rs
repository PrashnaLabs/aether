use std::path::PathBuf;

use aether_core::{
    AccessMode, Answer, Attachment, CommandSandbox, Provider, SANDBOX_ENV, Settings, Update,
};
use futures::channel::mpsc::UnboundedSender;

pub mod acp;
pub mod agy_accounts;
pub mod antigravity;
pub mod catalog;
pub mod claude;
pub mod codex;
mod lines;
pub mod local;
pub mod opencode;
pub mod pi;
pub mod record;
mod sandbox;
pub mod spawn;
mod tool;
pub mod version;

pub use acp::AcpDriver;
pub use antigravity::AntigravityDriver;
pub use catalog::{CliModel, ProviderProbe};
pub use claude::ClaudeDriver;
pub use codex::CodexDriver;
pub use local::LocalDriver;
pub use opencode::OpencodeDriver;
pub use pi::PiDriver;
pub use tool::{INPUT_CHARS, clip, head_tail, logged_call};

#[derive(Clone)]
pub struct DriverStartOptions {
    pub binary: String,
    pub cwd: PathBuf,
    pub model: String,
    pub effort: String,
    pub access: AccessMode,
    pub resume: String,
    pub rollback: String,
    pub fork: bool,
    /// Opened for a reply left unfinished at quit; one that ended meanwhile is closed out.
    pub reattach: bool,
    /// This chat's attachment folder, where tool result images are saved.
    pub attachments: Option<PathBuf>,
    /// Background row ids of the reply a reattach picks up; ones whose work ended get settled.
    pub background: Vec<String>,
    /// Aether tools to attach to this chat's CLI; set only for a lead chat.
    pub lead: Option<LeadTools>,
    /// A `/btw` side run: the CLI shouldn't save its session.
    pub ephemeral: bool,
    /// Extra env for the CLI, such as the account's config dir.
    pub env: Vec<(String, String)>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct LeadTools {
    pub exe: PathBuf,
    pub sock: PathBuf,
    pub token: String,
    pub specs: serde_json::Value,
}

pub fn mcp_config_json(lead: &LeadTools) -> String {
    serde_json::json!({"mcpServers": {"aether": {
        "command": lead.exe,
        "args": ["mcp"],
        "env": {"AETHER_ORCH_SOCK": lead.sock, "AETHER_ORCH_TOKEN": lead.token},
    }}})
    .to_string()
}

impl DriverStartOptions {
    pub fn for_provider(s: &Settings, p: Provider, cwd: impl Into<PathBuf>) -> Self {
        let (key, binary) = match p {
            Provider::Claude => ("claude", s.claude_binary.clone()),
            Provider::Codex => ("codex", s.codex_binary.clone()),
            Provider::Pi => ("pi", s.pi_binary.clone()),
            Provider::OpenCode => ("opencode", s.opencode_binary.clone()),
            Provider::Antigravity => ("antigravity", s.antigravity_binary.clone()),
            Provider::Acp => ("acp", s.active_acp_command().to_string()),
            // its "binary" is the server
            Provider::LocalAgent => ("localagent", s.local_agent_base()),
            Provider::OpenRouter | Provider::DeepSeek | Provider::Local => {
                return Self {
                    binary: String::new(),
                    cwd: cwd.into(),
                    model: s.api_model(p),
                    effort: String::new(),
                    access: AccessMode::default(),
                    resume: String::new(),
                    rollback: String::new(),
                    fork: false,
                    reattach: false,
                    attachments: None,
                    background: Vec::new(),
                    lead: None,
                    ephemeral: false,
                    env: Vec::new(),
                };
            }
        };
        let mut env = s.account_env(p);
        // in the env, so that changing it restarts a live session as another account does
        if matches!(p, Provider::Claude | Provider::LocalAgent)
            && s.command_sandbox != CommandSandbox::Off
        {
            env.push((SANDBOX_ENV.into(), s.command_sandbox.key().into()));
        }
        Self {
            binary,
            cwd: cwd.into(),
            model: s.provider_models.get(key).cloned().unwrap_or_default(),
            effort: String::new(),
            access: AccessMode::default(),
            resume: String::new(),
            rollback: String::new(),
            fork: false,
            reattach: false,
            attachments: None,
            background: Vec::new(),
            lead: None,
            ephemeral: false,
            env,
        }
    }
}

pub trait Driver: Send {
    /// Starts a turn with `text` and the `images` this provider takes inline.
    fn prompt(&mut self, text: String, images: Vec<Attachment>);
    /// Adds `text` to the running turn. False, doing nothing, when no turn runs.
    fn steer(&mut self, text: String, images: Vec<Attachment>) -> bool;
    /// Switches model and effort for later turns; false when only a respawn can.
    fn set_options(&mut self, _model: &str, _effort: &str) -> bool {
        false
    }
    /// Stops the running turn; the session stays alive.
    fn cancel(&mut self);
    /// Answers the driver's own Ask `id`.
    fn answer(&mut self, _id: u64, _answer: Answer) {}
    /// True when a non-empty `resume` id was reattached.
    fn resumed(&self) -> bool;
    /// False once the session can no longer run prompts.
    fn alive(&self) -> bool {
        true
    }
    fn pid(&self) -> Option<u32> {
        None
    }
    /// True when the Driver itself emits `Update::Steered` once the CLI consumes the steer.
    /// Only such Drivers may send `Update::SteerRefused`, with the text minus attached files.
    fn reports_steered(&self) -> bool {
        false
    }
    /// Stops one background task or terminal by tool row id; false when the CLI can't.
    fn stop_tool(&mut self, _id: &str) -> bool {
        false
    }
    /// Runs a notice action, offered by a notice whose `url` is `"aether:<action>"`.
    fn notice_action(&mut self, _action: &str) {}
    /// Asks `question` natively, off the main turn: the answer comes on `reply` as one
    /// `Update::Final` or an `Update::Error`, never on the driver's own stream. False,
    /// sending nothing, when the CLI can't.
    /// Loads earlier messages as native history before the first prompt; `false` when the CLI
    /// can't, and the caller puts them in the prompt instead.
    fn seed_history(&mut self, _context: &str, _messages: &[(aether_core::Role, String)]) -> bool {
        false
    }

    fn side_question(&mut self, _question: &str, _reply: UnboundedSender<Update>) -> bool {
        false
    }
}

#[cfg(test)]
#[path = "../tests/unit/lib.rs"]
mod tests;
