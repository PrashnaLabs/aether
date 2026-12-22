//! Several Google accounts for Antigravity. agy signs in through one file, so every new agy
//! run uses the account picked for new runs. When a turn runs that account out of quota,
//! the next account in the user's order takes over and the turn is sent again. Claude and
//! Codex accounts, which are in `accounts`, hand over the same way.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use aether_agent::usage::{PlanUsage, fetch_antigravity_plan_usage};
use aether_core::{
    Account, KeyFailure, Message, MutexExt, Notice, NoticeKind, NoticeState, Provider, Step,
    Update, create_private_dir, home_dir,
};
use aether_driver::agy_accounts::{accounts_root, login_command, login_url, save_current};
use futures::StreamExt;
use gpui_kit::component::{
    ActiveTheme, Disableable, Sizable, button::ButtonVariants, h_flex, v_flex,
};
use gpui_kit::{Context, SharedString, Window, div, prelude::*, px};

use super::api_keys::{due_again, move_among};
use super::{ChatApp, now_ms};

const AGY: Provider = Provider::Antigravity;

#[derive(Default)]
pub(crate) struct AgyAccounts {
    /// A sign-in waiting on the browser.
    login: Option<AgyLogin>,
    /// Quota per account email.
    usage: HashMap<String, PlanUsage>,
    /// Chats whose run ran an account out of quota, with the run and that account; the
    /// turn is sent again on the next account when the run ends.
    spent: HashMap<i64, (u64, String)>,
    /// The last run of each Claude or Codex chat, and the account it started on; empty for
    /// the CLI's default login.
    ran: HashMap<i64, (u64, String)>,
}

/// What an agent is told when the account behind it ran out halfway through its work.
const CARRY_ON: &str = "Your last reply stopped because the account ran out of quota. Another \
    account is in use now. Check what is already done, then carry on from there.";

/// Whether `reply` failed on its account's usage limit.
fn hit_limit(reply: &Message) -> bool {
    let rejected = |s: &Step| {
        matches!(s, Step::Notice(n)
            if n.kind == NoticeKind::RateLimit && n.state == NoticeState::Failed)
    };
    reply.failed && reply.steps.iter().any(rejected)
}

/// How `account` reads in a message; the default login has no name.
fn account_title(account: &str) -> &str {
    if account.is_empty() { "the default login" } else { account }
}

struct AgyLogin {
    /// The sign-in page, for when the browser didn't open.
    url: Option<String>,
    /// Taken to cancel; the waiter then finds it gone.
    child: Arc<Mutex<Option<Child>>>,
}

/// The account to hand over to after `spent` ran out: the first in the user's order that
/// isn't resting.
pub(crate) fn next_account<'a>(
    order: &'a [String],
    spent: &str,
    resting: impl Fn(&str) -> bool,
) -> Option<&'a str> {
    order.iter().map(String::as_str).find(|a| *a != spent && !resting(a))
}

/// "Weekly (Gemini) 18% · Session (Claude/GPT) 75%", what each window has left.
fn quota_summary(usage: &PlanUsage) -> String {
    let left = usage.limits.iter().map(|l| format!("{} {:.0}%", l.label, l.percent_left));
    left.collect::<Vec<_>>().join(" · ")
}

/// How `agy login` ended: `None` when cancelled, else whether it signed in and its last words.
fn wait_login(child: &Mutex<Option<Child>>) -> Option<(bool, String)> {
    let status = loop {
        let mut slot = child.guard();
        match slot.as_mut()?.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {}
            Err(e) => return Some((false, e.to_string())),
        }
        drop(slot);
        std::thread::sleep(Duration::from_millis(250));
    };
    let mut err = String::new();
    if let Some(mut stderr) = child.guard().as_mut().and_then(|c| c.stderr.take()) {
        let _ = stderr.read_to_string(&mut err);
    }
    let why = err.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("agy login failed");
    Some((status.success(), why.trim().trim_start_matches("Error: ").to_string()))
}

impl ChatApp {
    /// Antigravity accounts in the order they take over.
    pub(crate) fn agy_accounts(&self) -> Vec<String> {
        let agy = self.settings.accounts.iter().filter(|a| a.provider == AGY);
        agy.map(|a| a.name.clone()).collect()
    }

    /// Whether account `name` ran out of quota a short while ago.
    pub(super) fn account_resting(&self, provider: Provider, name: &str) -> bool {
        let failed = self.key_failures.get(&(provider, name.to_string()));
        failed.is_some_and(|&(f, at)| !due_again(f, at, now_ms()))
    }

    /// Remembers the account chat `ix`'s `run` starts on, as the user can switch meanwhile.
    pub(in crate::app) fn note_account(&mut self, ix: usize, run: u64) {
        let (id, provider) = (self.chats[ix].id, self.chats[ix].provider);
        if matches!(provider, Provider::Claude | Provider::Codex) {
            let account = self.settings.active_account(provider).map(|a| a.name.clone());
            self.agy.ran.insert(id, (run, account.unwrap_or_default()));
        }
    }

    fn agy_active(&self, email: &str) -> bool {
        self.settings.active_account(AGY).is_some_and(|a| a.name == email)
    }

    /// A chat's run says `email` is out of quota: it rests, and the chat's turn goes to the
    /// next account once it ends.
    pub(in crate::app) fn agy_spent(
        &mut self,
        chat: i64,
        run: u64,
        email: String,
        cx: &mut Context<Self>,
    ) {
        self.key_failures.insert((AGY, email.clone()), (KeyFailure::OutOfCredit, now_ms()));
        self.agy.spent.insert(chat, (run, email));
        cx.notify();
    }

    /// Sends chat `ix`'s turn again on the next account when its `run` ran its account out
    /// of quota; false when it didn't or there's no account left, so the error stands.
    pub(in crate::app) fn fail_over(
        &mut self,
        ix: usize,
        run: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let (id, provider) = (self.chats[ix].id, self.chats[ix].provider);
        let limited = self.chats[ix].messages.last().is_some_and(hit_limit);
        let spent = match provider {
            AGY => self.agy.spent.remove(&id),
            Provider::Claude | Provider::Codex if limited => self.agy.ran.get(&id).cloned(),
            _ => None,
        };
        let Some((spent_run, spent)) = spent else { return false };
        if spent_run != run || self.chats[ix].run != run || self.chats[ix].stopped {
            return false;
        }
        let ours = self.settings.accounts.iter().filter(|a| a.provider == provider);
        let mut order: Vec<String> = ours.map(|a| a.name.clone()).collect();
        if provider != AGY {
            if order.is_empty() {
                return false;
            }
            order.push(String::new());
            let failed = (KeyFailure::OutOfCredit, now_ms());
            self.key_failures.insert((provider, spent.clone()), failed);
        }
        let Some(next) = next_account(&order, &spent, |a| self.account_resting(provider, a)) else {
            return false;
        };
        let next = next.to_string();
        // new runs move over even when this turn can't be sent again
        self.switch_account(provider, Some(next.clone()).filter(|n| !n.is_empty()), cx);
        let sent = if provider == AGY {
            self.retry_chat(ix, window, cx)
        } else {
            self.send_on_next_login(ix, window, cx)
        };
        if !sent {
            return false;
        }
        let text = format!(
            "{} is out of quota on {}. Switched to {}.",
            provider.label(),
            account_title(&spent),
            account_title(&next)
        );
        let notice = Notice::new(format!("account-switch-{spent}"), NoticeKind::RateLimit, text);
        let (reply, run) = (self.chats[ix].messages.len() - 1, self.chats[ix].run);
        self.apply(ix, reply, run, Update::Notice(notice), window, cx);
        true
    }

    /// Sends chat `ix`'s turn again in a new session, as the old one is in the other account's
    /// folder. A reply that already did something stays, and the agent carries on from it.
    fn send_on_next_login(
        &mut self,
        ix: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.can_send_to(ix) {
            return false;
        }
        let chat = &mut self.chats[ix];
        chat.cli_session.clear();
        chat.rollback_to.clear();
        chat.handoff_seen = None;
        let id = chat.id;
        let Some(last) = chat.messages.len().checked_sub(1) else { return false };
        let worked = chat.messages[last].steps.iter().any(|s| matches!(s, Step::Tool(_)));
        if !worked {
            return self.retry_chat(ix, window, cx);
        }
        chat.messages[last].finish();
        self.agent.close_session(&id.to_string());
        self.expire_chat_requests(ix);
        self.snapshot_turn(ix, last, true, cx);
        self.sync_chat_rows(ix, Some(last), cx);
        self.send_unasked(ix, CARRY_ON.into(), window, cx);
        true
    }

    /// Puts `email` on the list in its folder under `root`; the first account becomes the
    /// one new runs use.
    fn list_agy_account(&mut self, root: &Path, email: String, cx: &mut Context<Self>) {
        let dir = root.join(&email).display().to_string();
        let known = self.agy_accounts().contains(&email);
        self.update_settings(cx, |s| {
            if !known {
                s.accounts.push(Account { provider: AGY, name: email.clone(), dir });
            }
            s.default_accounts.entry(AGY.key().into()).or_insert(email);
        });
    }

    /// Signs in another Google account. agy's own login joins the list first, then agy
    /// signs in under a fresh folder in the browser.
    pub(crate) fn add_agy_account(&mut self, cx: &mut Context<Self>) {
        let Some(root) = accounts_root().filter(|_| self.agy.login.is_none()) else { return };
        self.key_error = None;
        match save_current(&home_dir(), &root) {
            Ok(Some(email)) => self.list_agy_account(&root, email, cx),
            Ok(None) => {}
            Err(e) => return self.agy_problem(format!("Couldn't save agy's login ({e})."), cx),
        }
        let pending = root.join(".signing-in");
        let _ = std::fs::remove_dir_all(&pending);
        let binary = self.settings.antigravity_binary.clone();
        let started = create_private_dir(&pending)
            .and_then(|_| login_command(&binary, &pending))
            .and_then(|mut cmd| {
                cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()
            });
        let mut child = match started {
            Ok(child) => child,
            Err(e) => return self.agy_problem(format!("Couldn't start agy login ({e})."), cx),
        };
        let stdout = child.stdout.take();
        let child = Arc::new(Mutex::new(Some(child)));
        self.agy.login = Some(AgyLogin { url: None, child: child.clone() });
        cx.notify();

        let (url_tx, mut url_rx) = futures::channel::mpsc::unbounded();
        if let Some(stdout) = stdout {
            std::thread::spawn(move || {
                for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                    if let Some(url) = login_url(&line) {
                        let _ = url_tx.unbounded_send(url.to_string());
                    }
                }
            });
        }
        cx.spawn(async move |this, cx| {
            while let Some(url) = url_rx.next().await {
                let _ = this.update(cx, |this, cx| {
                    if let Some(login) = &mut this.agy.login {
                        login.url = Some(url);
                        cx.notify();
                    }
                });
            }
        })
        .detach();
        let bg = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let ended = bg.spawn(async move { wait_login(&child) }).await;
            let _ = this.update(cx, |this, cx| this.agy_signed_in(&root, &pending, ended, cx));
        })
        .detach();
    }

    fn agy_signed_in(
        &mut self,
        root: &Path,
        pending: &Path,
        ended: Option<(bool, String)>,
        cx: &mut Context<Self>,
    ) {
        // cancelled: the state was reset then, and a newer sign-in may own the folder now
        let Some(ended) = ended else { return };
        self.agy.login = None;
        let email = match ended {
            (false, why) => {
                self.agy_problem(format!("Sign-in didn't finish: {why}."), cx);
                None
            }
            // another sign-in of a listed account just renews its login
            (true, _) => match save_current(pending, root) {
                Ok(Some(email)) => Some(email),
                Ok(None) => {
                    self.agy_problem("agy finished without signing in.".into(), cx);
                    None
                }
                Err(e) => {
                    self.agy_problem(format!("Couldn't save the new login ({e})."), cx);
                    None
                }
            },
        };
        let _ = std::fs::remove_dir_all(pending);
        if let Some(email) = email {
            // Google picks the browser's signed-in account unless told otherwise
            if self.agy_accounts().contains(&email) {
                self.agy_problem(
                    format!(
                        "Google signed in {email}, which is already listed. To add another \
                         account, choose \"Use another account\" on Google's sign-in page."
                    ),
                    cx,
                );
            }
            self.key_failures.remove(&(AGY, email.clone()));
            self.list_agy_account(root, email, cx);
            self.refresh_agy_usage(cx);
        }
        cx.notify();
    }

    pub(crate) fn cancel_agy_login(&mut self, cx: &mut Context<Self>) {
        if let Some(mut child) = self.agy.login.take().and_then(|l| l.child.guard().take()) {
            let _ = child.kill();
            std::thread::spawn(move || child.wait());
        }
        cx.notify();
    }

    fn agy_problem(&mut self, problem: String, cx: &mut Context<Self>) {
        self.key_error = Some((AGY, problem.into()));
        cx.notify();
    }

    /// Takes `email` off the list and deletes Aether's copy of its login; agy's own login
    /// file is left alone.
    pub(crate) fn confirm_remove_agy_account(&mut self, cx: &mut Context<Self>) {
        let Some((AGY, email)) = self.key_remove.take() else { return };
        let dir = self.settings.accounts.iter().find(|a| a.provider == AGY && a.name == email);
        let dir = dir.map(|a| PathBuf::from(&a.dir));
        let ours = accounts_root().zip(dir).filter(|(root, dir)| dir.parent() == Some(root));
        if let Some((_, dir)) = ours
            && let Err(e) = std::fs::remove_dir_all(&dir)
            && e.kind() != std::io::ErrorKind::NotFound
        {
            return self.agy_problem(format!("Couldn't delete {} ({e}).", dir.display()), cx);
        }
        self.update_settings(cx, |s| {
            s.accounts.retain(|a| !(a.provider == AGY && a.name == email));
            if s.default_accounts.get(AGY.key()) == Some(&email) {
                let first = s.accounts.iter().find(|a| a.provider == AGY).map(|a| a.name.clone());
                match first {
                    Some(first) => drop(s.default_accounts.insert(AGY.key().into(), first)),
                    None => drop(s.default_accounts.remove(AGY.key())),
                }
            }
        });
        self.key_failures.remove(&(AGY, email.clone()));
        self.agy.usage.remove(&email);
        cx.notify();
    }

    fn move_agy_account(&mut self, email: &str, up: bool, cx: &mut Context<Self>) {
        let mut accounts = self.settings.accounts.clone();
        if move_among(&mut accounts, |a| a.provider == AGY, |a| a.name == email, up) {
            self.update_settings(cx, |s| s.accounts = accounts);
        }
    }

    /// Fetches each account's quota, signed in under its own folder; the status bar card
    /// shows the account new runs use. Without accounts, agy's own login.
    pub(in crate::app) fn refresh_agy_usage(&mut self, cx: &mut Context<Self>) {
        // an app started without background services (tests) runs no agy
        if !self.workspace.persistence_enabled {
            return;
        }
        let binary = self.settings.antigravity_binary.clone();
        let mut accounts: Vec<(Option<String>, Option<PathBuf>)> = self
            .settings
            .accounts
            .iter()
            .filter(|a| a.provider == AGY)
            .map(|a| (Some(a.name.clone()), Some(PathBuf::from(&a.dir))))
            .collect();
        if accounts.is_empty() {
            accounts.push((None, None));
        }
        let total = accounts.len();
        for (place, (email, dir)) in accounts.into_iter().enumerate() {
            let (bg, binary) = (cx.background_executor().clone(), binary.clone());
            cx.spawn(async move |this, cx| {
                let usage =
                    bg.spawn(async move { fetch_antigravity_plan_usage(&binary, dir.as_deref()) });
                let Some(mut usage) = usage.await else { return };
                let _ = this.update(cx, |this, cx| {
                    let card = match &email {
                        None => true,
                        Some(email) => {
                            this.agy.usage.insert(email.clone(), usage.clone());
                            this.agy_active(email)
                        }
                    };
                    if card {
                        if let Some(email) = email {
                            usage.plan_name = match total {
                                1 => email,
                                n => format!("{email} · account {} of {n}", place + 1),
                            };
                        }
                        this.store_plan_usage(AGY, usage);
                    }
                    cx.notify();
                });
            })
            .detach();
        }
    }

    /// The accounts in the order they take over, then a button to sign in another.
    pub(crate) fn agy_accounts_rows(&self, cx: &mut Context<Self>) -> impl IntoElement {
        use gpui_kit::assets::IconName as Lucide;
        let (fg, muted) = (cx.theme().foreground, cx.theme().muted_foreground);
        let accounts = self.agy_accounts();
        let icon = |id: String, icon: Lucide, tip: &'static str| {
            aether_ui::button(SharedString::from(id))
                .ghost()
                .xsmall()
                .icon(icon)
                .tooltip(tip)
                .accessibility_label(tip)
        };
        let rows = accounts.iter().enumerate().map(|(i, email)| {
            let resting = self.account_resting(AGY, email);
            let active = self.agy_active(email);
            let state = match (resting, active) {
                (true, _) => "Out of quota",
                (false, true) => "Active",
                (false, false) => "Ready",
            };
            let removing = self.key_remove.as_ref().is_some_and(|(p, n)| *p == AGY && n == email);
            let quota = self.agy.usage.get(email).map(quota_summary).filter(|q| !q.is_empty());
            let id = |what: &str| format!("agy-account-{what}-{i}");
            let (up, down, pick, remove) = (email.clone(), email.clone(), email.clone(), email.clone());
            v_flex()
                .id(SharedString::from(id("row")))
                .debug_selector(move || format!("agy-account-{i}"))
                .gap(px(2.))
                .child(
                    h_flex()
                        .gap_2()
                        .items_center()
                        .child(div().w(px(16.)).flex_none().text_xs().text_color(muted).child(format!("{}", i + 1)))
                        .child(div().flex_1().min_w_0().truncate().text_sm().text_color(fg).child(email.clone()))
                        .child(
                            div()
                                .flex_none()
                                .text_xs()
                                .text_color(if resting { aether_ui::theme::warning_text(cx) } else { muted })
                                .child(state),
                        )
                        .when(!active, |row| {
                            row.child(
                                aether_ui::button(SharedString::from(id("use")))
                                    .ghost()
                                    .xsmall()
                                    .label("Use")
                                    .tooltip("Use for new Antigravity runs")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.switch_account(AGY, Some(pick.clone()), cx)
                                    })),
                            )
                        })
                        .child(
                            icon(id("up"), Lucide::ArrowUp, "Move up")
                                .disabled(i == 0)
                                .on_click(cx.listener(move |this, _, _, cx| this.move_agy_account(&up, true, cx))),
                        )
                        .child(
                            icon(id("down"), Lucide::ArrowDown, "Move down")
                                .disabled(i + 1 >= accounts.len())
                                .on_click(cx.listener(move |this, _, _, cx| this.move_agy_account(&down, false, cx))),
                        )
                        .child(
                            icon(id("remove"), Lucide::Trash, "Remove")
                                .disabled(active)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.key_remove = Some((AGY, remove.clone()));
                                    this.key_error = None;
                                    cx.notify();
                                })),
                        ),
                )
                .children(quota.map(|q| div().pl(px(24.)).text_xs().text_color(muted).child(q)))
                .when(removing, |row| {
                    row.child(
                        h_flex()
                            .pl(px(24.))
                            .gap_2()
                            .items_center()
                            .child(div().text_xs().text_color(fg).child(format!(
                                "Remove {email}? Aether forgets its login; your Google account is untouched."
                            )))
                            .child(
                                aether_ui::button(SharedString::from(id("confirm")))
                                    .danger()
                                    .xsmall()
                                    .label("Remove")
                                    .on_click(cx.listener(|this, _, _, cx| this.confirm_remove_agy_account(cx))),
                            )
                            .child(
                                aether_ui::button(SharedString::from(id("cancel")))
                                    .ghost()
                                    .xsmall()
                                    .label("Cancel")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.key_remove = None;
                                        cx.notify();
                                    })),
                            ),
                    )
                })
        });
        let signing_in = self.agy.login.as_ref();
        let url = signing_in.and_then(|l| l.url.clone());
        v_flex()
            .gap_2()
            .children(rows)
            .when(accounts.is_empty(), |list| {
                list.child(div().text_xs().text_color(muted).child(
                    "Only agy's own login so far. Adding an account keeps that one and signs in another.",
                ))
            })
            .child(match signing_in {
                None => h_flex().child(
                    aether_ui::button("agy-account-add")
                        .small()
                        .label("Add account")
                        .on_click(cx.listener(|this, _, _, cx| this.add_agy_account(cx))),
                ),
                Some(_) => h_flex()
                    .gap_2()
                    .items_center()
                    .child(div().text_xs().text_color(fg).child("Finish signing in in your browser."))
                    .when_some(url, |row, url| {
                        row.child(
                            aether_ui::button("agy-account-open")
                                .ghost()
                                .xsmall()
                                .label("Open sign-in page")
                                .on_click(move |_, _, cx| cx.open_url(&url)),
                        )
                    })
                    .child(
                        aether_ui::button("agy-account-cancel")
                            .ghost()
                            .xsmall()
                            .label("Cancel")
                            .on_click(cx.listener(|this, _, _, cx| this.cancel_agy_login(cx))),
                    ),
            })
            .children(
                self.key_error_for(AGY)
                    .map(|e| div().text_xs().text_color(aether_ui::theme::warning_text(cx)).child(e)),
            )
    }
}

#[cfg(test)]
#[path = "../../tests/unit/app/agy_accounts.rs"]
mod tests;
