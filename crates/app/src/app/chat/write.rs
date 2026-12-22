//! Text the chat's own agent drafts from a diff: commit messages and pull
//! requests. The user edits and confirms both; nothing here commits or sends.

use aether_agent::Reply;
use aether_core::{AccessMode, Answer, Update};
use futures::StreamExt;
use gpui_kit::{Context, Window};

use crate::app::{ChatApp, now_ms};

/// The diff a draft is written from; longer ones are cut.
const DIFF_CAP: usize = 60 * 1024;

fn cut(text: &str) -> String {
    if text.len() <= DIFF_CAP {
        return text.to_string();
    }
    format!("{}\n[the rest was cut]", &text[..text.floor_char_boundary(DIFF_CAP)])
}

pub(crate) fn commit_prompt(context: &str) -> String {
    format!(
        "Write the git commit message for the changes below. Match the style of this repository's \
         recent commits. First line: a summary under 72 characters. Add a body, after a blank line, \
         only if the reason isn't obvious from the summary. Don't change any files and don't commit. \
         Reply with the message alone: no code fence, no comments about it.\n\n{}",
        cut(context)
    )
}

pub(crate) fn pr_prompt(context: &str) -> String {
    format!(
        "Write the pull request for the commits and diff below. First line: the title, under 72 \
         characters. Then a blank line, then a short Markdown description: what changed and why, and \
         how it was tested if the commits say so. Never claim tests that aren't mentioned. Don't \
         change any files and don't open the pull request. Reply with the title and description \
         alone: no code fence, no comments about them.\n\n{}",
        cut(context)
    )
}

/// The draft without the code fence some models wrap it in anyway.
pub(crate) fn unfenced(reply: &str) -> &str {
    let text = reply.trim();
    let inner = text
        .strip_prefix("```")
        .and_then(|rest| rest.split_once('\n'))
        .and_then(|(_, rest)| rest.strip_suffix("```"));
    inner.map_or(text, str::trim)
}

/// A drafted pull request's title and description.
pub(crate) fn split_pr(reply: &str) -> (String, String) {
    let (title, body) = unfenced(reply).split_once('\n').unwrap_or((unfenced(reply), ""));
    let title = title.trim().trim_start_matches('#').trim();
    let title = title.strip_prefix("Title:").unwrap_or(title).trim();
    (title.to_string(), body.trim().to_string())
}

impl ChatApp {
    /// Asks the active chat's agent `prompt` once, read-only and outside the
    /// chat, then hands `done` its whole answer.
    pub(crate) fn draft_text(
        &mut self,
        prompt: String,
        window: &mut Window,
        cx: &mut Context<Self>,
        done: impl FnOnce(&mut Self, Result<String, String>, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let (settings, session) = self.cli_request(self.active);
        let session = aether_agent::ChatSession {
            key: format!("draft-{}", now_ms()),
            cwd: session.cwd,
            access: AccessMode::ReadOnly,
            effort: String::new(),
            resume: String::new(),
            rollback: String::new(),
            fork: false,
            lead: false,
            ephemeral: true,
            delta_from: None,
            window: None,
            used: None,
        };
        let key = session.key.clone();
        let Reply { mut updates, cancel } =
            self.agent.send(&key, prompt, Vec::new(), &settings, &[], Vec::new(), &[], &session);
        cx.spawn_in(window, async move |this, cx| {
            let _cancel = cancel;
            let mut text = String::new();
            let mut error = None;
            while let Some(update) = updates.next().await {
                match update {
                    Update::Delta(delta) => text.push_str(&delta),
                    Update::Final(whole) if !whole.is_empty() => text = whole,
                    Update::Error(e) => error = Some(e),
                    Update::Ask { id, .. } => {
                        this.update(cx, |this, _| this.agent.answer(id, Answer::Deny)).ok();
                    }
                    _ => {}
                }
            }
            let result = match error {
                Some(e) => Err(e),
                None if text.trim().is_empty() => Err("The agent wrote nothing".into()),
                None => Ok(text),
            };
            this.update_in(cx, |this, window, cx| {
                this.agent.close_session(&key);
                this.agent.delete_session(&key);
                done(this, result, window, cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/app/chat/write.rs"]
mod tests;
