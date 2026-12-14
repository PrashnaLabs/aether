//! Reviewing agents' changes: diff lines quoted into the message to the agent,
//! and the queue of turns whose file changes wait for the user to look at them.

use aether_core::{Message, Provider, Role};
use aether_ui::{FileEdits, LineQuote};
use gpui_kit::{Context, Window};

use crate::app::{Chat, ChatApp};

/// One quoted diff line: where it is, then its code.
pub(crate) fn diff_quote_text(q: &LineQuote) -> String {
    let at = q.line.map_or_else(|| q.path.clone(), |n| format!("{}:{n}", q.path));
    format!("{at}: {}", q.text.trim())
}

/// The chat's quote with `line` added under what's already quoted.
pub(crate) fn join_quote(prev: Option<&str>, line: &str) -> String {
    match prev.map(str::trim_end).filter(|p| !p.is_empty()) {
        Some(prev) => format!("{prev}\n{line}"),
        None => line.to_string(),
    }
}

/// Replies whose changes wait for review, as (chat index, reply index), oldest first.
pub(crate) fn review_queue(chats: &[Chat]) -> Vec<(usize, usize)> {
    let mut queue: Vec<(i64, usize, usize)> = chats
        .iter()
        .enumerate()
        .filter(|(_, c)| !c.archived)
        .flat_map(|(ix, c)| {
            c.messages
                .iter()
                .enumerate()
                .filter(|(_, msg)| msg.role == Role::Assistant && msg.reviewed == Some(false))
                .map(move |(m, msg)| (msg.ended_at_ms.unwrap_or(i64::MAX), ix, m))
        })
        .collect();
    queue.sort();
    queue.into_iter().map(|(_, ix, m)| (ix, m)).collect()
}

/// The diff a second opinion reads; longer ones are cut.
const REVIEW_DIFF_CAP: usize = 60 * 1024;

/// Reviewers to try, best first; the chat's own agent is skipped.
const REVIEWERS: [Provider; 5] =
    [Provider::Claude, Provider::Codex, Provider::OpenCode, Provider::Antigravity, Provider::Pi];

/// Another agent than `lead`'s, among those `ready`, to review its changes.
pub(crate) fn pick_reviewer(lead: Provider, ready: impl Fn(Provider) -> bool) -> Option<Provider> {
    REVIEWERS.into_iter().find(|&p| p != lead && ready(p))
}

/// A reply's edits as one diff, file by file, cut at `cap` bytes.
pub(crate) fn edits_diff(files: &[FileEdits], cap: usize) -> String {
    let mut diff: String =
        files.iter().map(|f| format!("--- {}\n{}\n", f.path, f.diffs.join("\n"))).collect();
    if diff.len() > cap {
        diff.truncate(diff.floor_char_boundary(cap));
        diff.push_str("\n[the rest of the diff was cut]\n");
    }
    diff
}

/// What the reviewer is asked: the user's request, then the diff.
pub(crate) fn second_opinion_prompt(author: Provider, request: &str, diff: &str) -> String {
    format!(
        "Another coding agent ({}) just changed files in this project for this request:\n\n{}\n\n\
         Review its changes below. Read files if you need more context, but do not change anything. \
         List only real problems: bugs, parts of the request it missed, risky or needless edits. \
         Give each one's file and line and why it matters. If the change looks right, say so in one line.\n\n\
         ```diff\n{diff}```",
        author.label(),
        request.trim()
    )
}

/// The user message reply `reply` answers.
fn request_for(messages: &[Message], reply: usize) -> &str {
    messages[..reply].iter().rev().find(|m| m.role == Role::User).map_or("", |m| m.text.as_str())
}

impl ChatApp {
    /// The agent that would give a second opinion on the active chat's changes.
    pub(crate) fn reviewer(&self) -> Option<Provider> {
        let ready = |p| self.probes.get(&p).is_some_and(|pr| pr.installed && pr.degraded.is_none());
        pick_reviewer(self.chats[self.active].provider, ready)
    }

    /// Asks another vendor's agent, read-only, to review reply `reply`'s changes.
    pub(crate) fn second_opinion(&mut self, reply: usize, cx: &mut Context<Self>) {
        let Some(reviewer) = self.reviewer() else { return };
        let chat = &self.chats[self.active];
        let Some(message) = chat.messages.get(reply) else { return };
        let cwd = chat.folder(&self.settings.workspace_root);
        let files = aether_ui::reply_edits(
            &message.steps,
            cwd.as_ref().map(|c| c.to_string_lossy()).as_deref(),
        );
        if files.is_empty() {
            return;
        }
        let diff = edits_diff(&files, REVIEW_DIFF_CAP);
        let prompt =
            second_opinion_prompt(chat.provider, request_for(&chat.messages, reply), &diff);
        let label = format!("Second opinion from {} on these changes", reviewer.label());
        self.ask_reviewer(self.active, reviewer, label, prompt, cx);
    }

    /// Reply `reply_ix` of chat `ix` changed files: it waits for review unless it was looked at.
    pub(in crate::app) fn mark_to_review(&mut self, ix: usize, reply_ix: usize) {
        if let Some(reply) = self.chats[ix].messages.get_mut(reply_ix)
            && reply.reviewed.is_none()
        {
            reply.reviewed = Some(false);
            self.persist(ix);
        }
    }

    /// The user looked at reply `reply_ix`'s changes.
    pub(crate) fn mark_reviewed(&mut self, ix: usize, reply_ix: usize) {
        if let Some(reply) = self.chats.get_mut(ix).and_then(|c| c.messages.get_mut(reply_ix))
            && reply.reviewed == Some(false)
        {
            reply.reviewed = Some(true);
            self.persist(ix);
        }
    }

    /// The user moved on in chat `ix`, so its earlier changes count as seen.
    pub(in crate::app) fn mark_all_reviewed(&mut self, ix: usize) {
        let mut changed = false;
        for reply in &mut self.chats[ix].messages {
            if reply.reviewed == Some(false) {
                reply.reviewed = Some(true);
                changed = true;
            }
        }
        if changed {
            self.persist(ix);
        }
    }

    pub(crate) fn review_count(&self) -> usize {
        review_queue(&self.chats).len()
    }

    /// Opens the oldest change waiting for review in its chat's diff panel.
    pub(crate) fn review_next(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(&(ix, msg)) = review_queue(&self.chats).first() else { return };
        if ix != self.active || self.page != crate::app::Page::Chat {
            self.select(ix, window, cx);
        }
        self.open_reply_diff(msg, None, window, cx);
        // a chat that can't show a diff (its folder is gone) mustn't hold the queue
        self.mark_reviewed(ix, msg);
        cx.notify();
    }

    /// Adds a diff line to the active chat's quote and focuses the composer, so
    /// the comment typed there goes to the agent with the line above it.
    pub(crate) fn quote_diff_line(
        &mut self,
        q: LineQuote,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let chat = self.chats[self.active].id;
        let quote = join_quote(self.quotes.get(&chat).map(|q| q.as_ref()), &diff_quote_text(&q));
        self.quotes.insert(chat, quote.into());
        self.focus_composer(window, cx);
        cx.notify();
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/app/chat/review.rs"]
mod tests;
