//! Removes worktrees nobody uses any more: by itself every few hours once a limit is set,
//! or on "Clean up unused…". Only Aether's own, only without uncommitted changes, and
//! their branches stay.

use std::path::{Path, PathBuf};

use aether_git::Listed;
use gpui_kit::component::button::ButtonVariant;
use gpui_kit::component::notification::Notification;
use gpui_kit::component::{WindowExt, v_flex};
use gpui_kit::{Context, Window, div, prelude::*};

use super::notice;
use super::remove::RemoveTarget;
use crate::app::format::display_path;
use crate::app::{ChatApp, WorktreeJob, now_ms};

/// Days unused before a worktree goes; 0 is never.
pub(crate) const CLEANUP_DAYS: [u32; 5] = [0, 3, 7, 14, 30];
/// What "Clean up unused…" goes by for open chats while the setting is on Never.
const MANUAL_DAYS: u32 = 7;
const DAY_MS: i64 = 24 * 60 * 60 * 1000;
const EVERY_MS: i64 = 6 * 60 * 60 * 1000;

/// Paths the cleanup dialog names before it counts the rest.
const NAMED: usize = 6;

/// The latest time, in ms, a worktree may have been used to go; `None` keeps it.
/// `chat` is the chat bound to it: when it was last active, and whether it's archived.
fn used_before(chat: Option<(i64, bool)>, days: u32, manual: bool, now: i64) -> Option<i64> {
    let limit = now - i64::from(days) * DAY_MS;
    match chat {
        // asked for by hand, and no open chat needs it
        None | Some((_, true)) if manual => Some(now),
        Some((active, _)) if active > limit => None,
        _ => Some(limit),
    }
}

/// "Removed 3 unused worktrees and freed 1.2 GB. Kept 1 that changed or that git refused."
fn cleaned_text(removed: usize, bytes: u64, kept: usize) -> String {
    let noun = if removed == 1 { "worktree" } else { "worktrees" };
    let mut text = format!("Removed {removed} unused {noun}");
    if removed > 0 {
        text += &format!(" and freed about {}", aether_ui::format_size(bytes));
    }
    text.push('.');
    if kept > 0 {
        text += &format!(" Kept {kept} that changed or that git refused to remove.");
    }
    text
}

impl ChatApp {
    /// The automatic cleanup, when it's on and due.
    pub(in crate::app) fn run_cleanup_if_due(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let now = now_ms();
        // an app started without background services (tests) touches no worktrees
        if self.settings.worktree_cleanup_days == 0
            || now < self.cleanup_at
            || !self.workspace.persistence_enabled
        {
            return;
        }
        self.cleanup_at = now + EVERY_MS;
        self.clean_worktrees(false, window, cx);
    }

    /// Finds unused worktrees; `manual` lists them in a dialog first.
    pub(crate) fn clean_worktrees(
        &mut self,
        manual: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.cleaning {
            return;
        }
        self.cleaning = true;
        let listed = self.agent.list_worktrees(self.worktree_repos());
        cx.spawn_in(window, async move |this, cx| {
            let listed = listed.await;
            let Ok(checks) = this.update(cx, |this, cx| {
                let found: Vec<_> = listed
                    .iter()
                    .filter_map(|l| {
                        let (target, before) = this.unused_target(l, manual, cx)?;
                        let size = this.agent.spare_worktree(target.path.clone(), before);
                        Some((target, before, size))
                    })
                    .collect();
                found
            }) else {
                return;
            };
            let mut found = Vec::new();
            for (target, before, size) in checks {
                if let Some(bytes) = size.await {
                    found.push(Spare { target, before, bytes });
                }
            }
            this.update_in(cx, |this, window, cx| {
                this.cleaning = false;
                match (found.is_empty(), manual) {
                    (true, true) => notice(
                        "Nothing to clean up",
                        "Every worktree is in use, was used recently, has uncommitted changes, \
                         is locked, or wasn't made by Aether.",
                        window,
                        cx,
                    ),
                    (true, false) => {}
                    (false, true) => this.confirm_cleanup(found, window, cx),
                    (false, false) => this.remove_spares(found, manual, window, cx),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    /// Whether nothing in Aether needs `listed`, and the latest it may have been used to go.
    fn unused_target(
        &self,
        listed: &Listed,
        manual: bool,
        cx: &gpui_kit::App,
    ) -> Option<(RemoveTarget, i64)> {
        // a missing folder may be on a drive that's unplugged, so that stays a manual prune
        if !listed.managed || listed.main || listed.missing || listed.locked.is_some() {
            return None;
        }
        let owner = self.free_owner(&listed.path, cx)?;
        let days = match self.settings.worktree_cleanup_days {
            0 => MANUAL_DAYS,
            days => days,
        };
        let chat = owner.map(|ix| (self.chats[ix].activity(), self.chats[ix].archived));
        let before = used_before(chat, days, manual, now_ms())?;
        let target = RemoveTarget {
            path: listed.path.clone(),
            project: listed.repo.clone(),
            chat: owner.map(|ix| self.chats[ix].id),
        };
        Some((target, before))
    }

    /// The chat bound to the worktree at `path`, if any; `None` when something still needs it.
    fn free_owner(&self, path: &Path, cx: &gpui_kit::App) -> Option<Option<usize>> {
        let picked = |c: &crate::app::Chat| {
            c.new_worktree_existing.as_deref() == Some(path)
                || c.fresh_worktree.as_deref() == Some(path)
        };
        if self.removing.contains(path) || self.chats.iter().any(picked) {
            return None;
        }
        let owner = self.remove_blocker(path).ok()?;
        if let Some(ix) = owner {
            let chat = &self.chats[ix];
            let needed = ix == self.active
                || self.workspace.model.pane_for(chat.id).is_some()
                || chat.pinned
                || chat.busy()
                || !chat.queue.is_empty()
                || !chat.draft.trim().is_empty()
                || self.settings.timers.iter().any(|t| t.chat == chat.id)
                || self.terminal_running(chat.id, cx);
            if needed {
                return None;
            }
        }
        Some(owner)
    }

    fn confirm_cleanup(&mut self, found: Vec<Spare>, window: &mut Window, cx: &mut Context<Self>) {
        let bytes = aether_ui::format_size(found.iter().map(|s| s.bytes).sum());
        let title = match found.len() {
            1 => "Remove 1 unused worktree?".to_string(),
            n => format!("Remove {n} unused worktrees?"),
        };
        let home = aether_core::home_dir();
        let mut lines: Vec<String> = found
            .iter()
            .take(NAMED)
            .map(|s| {
                let path = display_path(&s.target.path.display().to_string(), &home);
                format!("{path} · {}", aether_ui::format_size(s.bytes))
            })
            .collect();
        if found.len() > NAMED {
            lines.push(format!("and {} more", found.len() - NAMED));
        }
        lines.push(format!(
            "Frees about {bytes}. None has uncommitted changes, and branches are kept."
        ));
        lines.push("Ignored files, such as build output and .env files, are deleted too.".into());
        let view = cx.entity();
        aether_ui::theme::open_alert(window, cx, move |alert, _, _| {
            let (view, found) = (view.clone(), found.clone());
            alert
                .confirm()
                .title(title.clone())
                .description(
                    v_flex().gap_2().children(lines.iter().map(|line| div().child(line.clone()))),
                )
                .ok_text("Remove")
                .ok_variant(ButtonVariant::Danger)
                .on_ok(move |_, window, cx| {
                    let found = found.clone();
                    view.update(cx, |this, cx| this.remove_spares(found, true, window, cx));
                    true
                })
        });
    }

    /// Removes `found` one by one, each checked again right before it goes.
    fn remove_spares(
        &mut self,
        found: Vec<Spare>,
        manual: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.cleaning {
            return;
        }
        self.cleaning = true;
        cx.spawn_in(window, async move |this, cx| {
            let (mut removed, mut bytes, mut kept) = (0, 0, 0);
            for Spare { target, before, bytes: size } in found {
                let Ok(task) = this.update(cx, |this, cx| {
                    // a chat may have moved in, or its own chat woken up, since the check
                    let owner = this.free_owner(&target.path, cx)?;
                    if owner.map(|ix| this.chats[ix].id) != target.chat
                        || owner.is_some_and(|ix| this.chats[ix].activity() > before)
                    {
                        return None;
                    }
                    this.set_removing(&target, Some(WorktreeJob::Removing));
                    if let Some(id) = target.chat {
                        // its idle CLI session runs in the folder that's going away
                        this.agent.close_session(&id.to_string());
                    }
                    cx.notify();
                    Some(this.agent.clean_worktree(
                        target.path.clone(),
                        target.project.clone(),
                        before,
                    ))
                }) else {
                    return;
                };
                let gone = match task {
                    Some(task) => task.await,
                    None => {
                        kept += 1;
                        continue;
                    }
                };
                let done = this.update(cx, |this, cx| {
                    this.set_removing(&target, None);
                    if gone {
                        if let Some(id) = target.chat {
                            this.close_terminal(id, cx);
                        }
                        this.forget_worktree(&target.path);
                    }
                    cx.notify();
                });
                if done.is_err() {
                    return;
                }
                if gone {
                    (removed, bytes) = (removed + 1, bytes + size);
                } else {
                    kept += 1;
                }
            }
            this.update_in(cx, |this, window, cx| {
                this.cleaning = false;
                if removed > 0 {
                    this.worktrees_changed(cx);
                }
                if manual || removed > 0 {
                    let text = cleaned_text(removed, bytes, kept);
                    window.push_notification(Notification::info(text), cx);
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    /// The repos of every agent chat, to look for worktrees in.
    pub(super) fn worktree_repos(&self) -> Vec<PathBuf> {
        let root = &self.settings.workspace_root;
        let agents = self.chats.iter().filter(|c| !c.provider.is_api());
        let mut repos: Vec<PathBuf> = agents.map(|c| crate::app::project_dir(c, root)).collect();
        repos.sort();
        repos.dedup();
        repos
    }
}

/// A worktree that can go.
#[derive(Clone)]
struct Spare {
    target: RemoveTarget,
    /// It must not have been used after this, in Unix ms.
    before: i64,
    bytes: u64,
}

#[cfg(test)]
#[path = "../../../tests/unit/app/worktree/cleanup.rs"]
mod tests;
