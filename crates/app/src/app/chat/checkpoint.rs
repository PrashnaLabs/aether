//! Work-tree snapshots around each agent turn, and undoing a turn's file changes.

use aether_core::{Checkpoint, Role};
use aether_git::checkpoint::{Undone, snapshot, undo};
use gpui_kit::component::WindowExt;
use gpui_kit::component::button::ButtonVariant;
use gpui_kit::component::notification::Notification;
use gpui_kit::{Context, SharedString, Window};

use crate::app::{ChatApp, chat_cwd};

/// The toast after an undo, in words.
pub(crate) fn undone_text(undone: &Undone) -> String {
    let files = |n: usize| if n == 1 { "1 file".to_string() } else { format!("{n} files") };
    let mut text = match undone.restored.len() {
        0 => "Nothing to undo: every file this turn changed has changed again since.".to_string(),
        n => format!("Put back {}.", files(n)),
    };
    if !undone.restored.is_empty() && !undone.skipped.is_empty() {
        let shown: Vec<&str> = undone.skipped.iter().take(3).map(String::as_str).collect();
        let more = undone.skipped.len().saturating_sub(shown.len());
        let tail = if more > 0 { format!(" and {more} more") } else { String::new() };
        text.push_str(&format!(
            " Left {} changed since: {}{tail}.",
            files(undone.skipped.len()),
            shown.join(", ")
        ));
    }
    text
}

/// What went wrong, in words; a pruned snapshot gets its own explanation.
pub(crate) fn undo_error(e: &str) -> String {
    if e.contains("not a valid object") || e.contains("bad tree") || e.contains("unable to read") {
        "This turn's snapshot is no longer in git (it was pruned), so its changes can't be undone."
            .into()
    } else {
        format!("Couldn't undo this turn: {e}")
    }
}

/// The user message right before reply `msg`, when undoing `msg` should also rewind the chat to it.
pub(crate) fn rewind_to(messages: &[aether_core::Message], msg: usize) -> Option<usize> {
    let user = msg.checked_sub(1)?;
    (msg + 1 == messages.len() && messages[user].role == Role::User).then_some(user)
}

impl ChatApp {
    /// Snapshots chat `ix`'s folder for reply `reply_ix`: the start of its turn, or
    /// with `end` the end. Off the UI thread; outside a git repo nothing is kept.
    pub(in crate::app) fn snapshot_turn(
        &mut self,
        ix: usize,
        reply_ix: usize,
        end: bool,
        cx: &mut Context<Self>,
    ) {
        let chat = &self.chats[ix];
        if !self.is_agent_chat(chat) {
            return;
        }
        // the end waits for the start; when that lands after the turn ended it asks again
        let started = chat.messages.get(reply_ix).is_some_and(|m| m.checkpoint.is_some());
        if end != started {
            return;
        }
        let cwd = chat_cwd(chat, &self.settings.workspace_root);
        let (id, epoch) = (chat.id, chat.epoch);
        cx.spawn(async move |this, cx| {
            let tree = cx.background_executor().spawn(async move { snapshot(&cwd) }).await;
            let Ok(tree) = tree else { return };
            this.update(cx, |this, cx| this.snapshot_landed(id, epoch, reply_ix, end, tree, cx))
                .ok();
        })
        .detach();
    }

    fn snapshot_landed(
        &mut self,
        id: i64,
        epoch: u64,
        reply_ix: usize,
        end: bool,
        tree: String,
        cx: &mut Context<Self>,
    ) {
        let Some(ix) = self.chat_ix(id) else { return };
        let chat = &mut self.chats[ix];
        if chat.epoch != epoch {
            return;
        }
        let Some(reply) = chat.messages.get_mut(reply_ix) else { return };
        if end {
            let Some(checkpoint) = &mut reply.checkpoint else { return };
            let changed = checkpoint.before != tree;
            checkpoint.after = tree;
            if changed {
                self.mark_to_review(ix, reply_ix);
                self.start_checks(ix, reply_ix, cx);
            }
        } else {
            reply.checkpoint = Some(Checkpoint { before: tree, after: String::new() });
            if reply.ended_at_ms.is_some() {
                self.snapshot_turn(ix, reply_ix, true, cx);
            }
        }
        self.persist(ix);
        self.sync_chat_rows(ix, Some(reply_ix), cx);
    }

    /// Whether reply `msg` of the active chat can be undone now.
    pub(in crate::app) fn can_undo(&self, msg: usize) -> bool {
        let chat = &self.chats[self.active];
        !chat.busy()
            && !self.locked(self.active)
            && chat
                .messages
                .get(msg)
                .and_then(|m| m.checkpoint.as_ref())
                .is_some_and(|c| !c.after.is_empty())
    }

    /// Asks before undoing reply `msg`'s file changes in the active chat.
    pub(crate) fn confirm_undo_turn(
        &mut self,
        msg: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.can_undo(msg) {
            return;
        }
        let chat = &self.chats[self.active];
        let rewinds = rewind_to(&chat.messages, msg).is_some();
        let (view, id) = (cx.entity(), chat.id);
        let description = if rewinds {
            "The files this turn changed go back to how they were before it, and the chat goes \
             back to before your message, which returns to the message box. Files changed again \
             since the turn are left as they are."
        } else {
            "The files this turn changed go back to how they were before it. Files changed again \
             since the turn are left as they are, and the conversation stays."
        };
        aether_ui::theme::open_alert(window, cx, move |alert, _, _| {
            let view = view.clone();
            alert
                .confirm()
                .title(SharedString::from("Undo this turn's changes?"))
                .description(SharedString::from(description))
                .ok_text("Undo changes")
                .ok_variant(ButtonVariant::Danger)
                .on_ok(move |_, window, cx| {
                    view.update(cx, |this, cx| this.undo_turn(id, msg, window, cx));
                    true
                })
        });
    }

    fn undo_turn(&mut self, id: i64, msg: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ix) = self.chat_ix(id) else { return };
        let chat = &self.chats[ix];
        if chat.busy() {
            return window.push_notification(
                Notification::error("Stop the agent before undoing its turn."),
                cx,
            );
        }
        let Some(checkpoint) = chat.messages.get(msg).and_then(|m| m.checkpoint.clone()) else {
            return;
        };
        let cwd = chat_cwd(chat, &self.settings.workspace_root);
        let epoch = chat.epoch;
        cx.spawn_in(window, async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { undo(&cwd, &checkpoint.before, &checkpoint.after) })
                .await;
            this.update_in(cx, |this, window, cx| {
                this.turn_undone(id, epoch, msg, result, window, cx)
            })
            .ok();
        })
        .detach();
    }

    fn turn_undone(
        &mut self,
        id: i64,
        epoch: u64,
        msg: usize,
        result: Result<Undone, String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let undone = match result {
            Ok(undone) => undone,
            Err(e) => return window.push_notification(Notification::error(undo_error(&e)), cx),
        };
        if let Some(ix) = self.chat_ix(id) {
            self.mark_reviewed(ix, msg);
        }
        self.rewind_after_undo(id, epoch, msg, &undone, window, cx);
        self.refresh_git(false, cx);
        window.push_notification(Notification::info(undone_text(&undone)), cx);
        cx.notify();
    }

    /// After undoing the chat's last turn, goes back to before its message and
    /// returns that message to the composer.
    pub(in crate::app) fn rewind_after_undo(
        &mut self,
        id: i64,
        epoch: u64,
        msg: usize,
        undone: &Undone,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(ix) = self.chat_ix(id).filter(|&ix| self.chats[ix].epoch == epoch) else {
            return;
        };
        if undone.restored.is_empty() || self.chats[ix].busy() {
            return;
        }
        let Some(user) = rewind_to(&self.chats[ix].messages, msg) else { return };
        let sent = &self.chats[ix].messages[user];
        let (text, attachments) = (sent.text.clone(), sent.attachments.clone());
        self.rewind(ix, user, cx);
        self.persist(ix);
        let chat = &mut self.chats[ix];
        chat.pending.extend(attachments);
        if self.draft_owner == Some(id) {
            self.composer.update(cx, |s, cx| {
                s.set_value(text, window, cx);
                s.focus(window, cx);
            });
        } else {
            chat.draft = text;
        }
        self.sync_chat_rows(ix, None, cx);
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/app/chat/checkpoint.rs"]
mod tests;
