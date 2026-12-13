//! Reviewing agents' changes: diff lines quoted into the message to the agent,
//! and the queue of turns whose file changes wait for the user to look at them.

use aether_core::Role;
use aether_ui::LineQuote;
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

impl ChatApp {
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
