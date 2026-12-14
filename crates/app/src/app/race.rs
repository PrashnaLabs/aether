//! `/race <task>`: the same task to up to three agents at once, each in its own
//! worktree, side by side, tracked on one board card where the user keeps one.

use aether_core::{AccessMode, Provider};
use gpui_kit::component::WindowExt;
use gpui_kit::component::notification::Notification;
use gpui_kit::{Context, Window};
use serde_json::json;

use super::orchestrate::{child_access, worktree_base};
use super::{CLIS, Chat, ChatApp, chat_cwd};
use crate::board::model::Col;

/// Agents in one race, the chat's own included.
const RACERS: usize = 3;
/// The label a race card carries; a decided one has `KEPT` too.
pub(crate) const RACE: &str = "race";
pub(crate) const KEPT: &str = "kept";

/// The task after `/race`; `Some("")` when none follows.
pub(crate) fn race_task(text: &str) -> Option<&str> {
    let rest = text.trim().strip_prefix("/race")?;
    (rest.is_empty() || rest.starts_with(char::is_whitespace)).then(|| rest.trim())
}

/// The chat's own agent first, then other `usable` ones, up to `RACERS`.
pub(crate) fn racers(own: Provider, usable: impl Fn(Provider) -> bool) -> Vec<Provider> {
    let others = CLIS.into_iter().filter(|&p| p != own);
    std::iter::once(own).chain(others).filter(|&p| usable(p)).take(RACERS).collect()
}

/// A short card and chat title from the task's first line.
pub(crate) fn race_title(task: &str) -> String {
    let line = task.lines().next().unwrap_or_default().trim();
    match line.char_indices().nth(48) {
        Some((at, _)) => format!("{}…", line[..at].trim_end()),
        None => line.to_string(),
    }
}

/// One racer's result in words: "+12 −3 in 2 files · $0.41 · Check failed: test".
pub(crate) fn racer_summary(
    chat: &Chat,
    prices: &std::collections::HashMap<String, (f64, f64)>,
) -> String {
    let steps = chat.messages.iter().flat_map(|m| &m.steps);
    let (added, removed) = aether_ui::edit_totals(steps.clone());
    let files = aether_ui::edited_paths(steps, None).len();
    let mut parts = vec![match files {
        0 => "No changes".to_string(),
        1 => format!("+{added} −{removed} in 1 file"),
        n => format!("+{added} −{removed} in {n} files"),
    }];
    let spend = super::format::chat_spend(chat, prices);
    if spend > 0. {
        parts.push(super::format::format_cost(spend));
    }
    if let Some(checked) = chat.messages.iter().rev().find(|m| !m.checks.is_empty()) {
        parts.push(super::chat::checks_label(&checked.checks));
    }
    parts.join(" · ")
}

impl ChatApp {
    /// Starts a race on `task` from chat `ix`: a card, then one worktree chat per racer.
    pub(in crate::app) fn start_race(
        &mut self,
        ix: usize,
        task: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let chat = &self.chats[ix];
        let ready = |p: Provider| {
            self.probes.get(&p).is_some_and(|pr| pr.installed && pr.degraded.is_none())
                // a racer that could only read can't do the task
                && child_access(chat.access, p).is_ok_and(|m| m != AccessMode::ReadOnly)
        };
        let racers = racers(chat.provider, ready);
        let error = if task.is_empty() {
            Some("Say what to race on: /race add a dark mode toggle".to_string())
        } else if racers.len() < 2 {
            Some("A race needs at least two agent CLIs installed and signed in.".into())
        } else if !self.is_agent_chat(chat) {
            Some("Race from an agent chat in a git project.".into())
        } else {
            worktree_base(chat, &chat_cwd(chat, &self.settings.workspace_root)).err()
        };
        if let Some(error) = error {
            return window.push_notification(Notification::error(error), cx);
        }
        let title = race_title(task);
        let project = self.lead_project(ix);
        let card =
            self.board_add(format!("Race: {title}"), task.into(), Col::Doing, project, None, false);
        if let Some(c) = self.cards.iter_mut().find(|c| c.id == card) {
            c.labels.push(RACE.into());
            self.board_save(card);
        }
        let mut started = Vec::new();
        for p in racers {
            let args = json!({
                "provider": p.key(),
                "title": format!("{title} · {}", p.label()),
                "task": task,
                "worktree": true,
                "card": card,
            });
            match self.spawn_capped(ix, &args, false, window, cx) {
                Ok(reply) => started.extend(reply["id"].as_i64()),
                Err(e) => {
                    self.board_add_note(card, &format!("{} didn't start: {e}", p.label()), cx)
                }
            }
        }
        // side by side: each racer gets a pane next to the chat
        for &id in &started {
            self.workspace.model.open(id, 0);
        }
        if let Some(first) = started.first().and_then(|&id| self.chat_ix(id)) {
            self.select(first, window, cx);
        }
        cx.notify();
    }

    /// The user keeps racer `winner` on race card `card`: the others stop, and
    /// their rows offer to remove their worktrees.
    pub(crate) fn keep_racer(&mut self, card: i64, winner: i64, cx: &mut Context<Self>) {
        let Some(c) = self.cards.iter_mut().find(|c| c.id == card) else { return };
        c.chats.retain(|&id| id != winner);
        let losers = c.chats.clone();
        c.chats.push(winner);
        if !c.labels.iter().any(|l| l == KEPT) {
            c.labels.push(KEPT.into());
        }
        let losers: Vec<usize> = losers.iter().filter_map(|&id| self.chat_ix(id)).collect();
        for ix in losers {
            self.stop_chat(ix, cx);
        }
        let name =
            self.chat_ix(winner).map(|ix| self.chats[ix].title.to_string()).unwrap_or_default();
        self.board_add_note(card, &format!("Kept “{name}”."), cx);
    }
}

#[cfg(test)]
#[path = "../../tests/unit/app/race.rs"]
mod tests;
