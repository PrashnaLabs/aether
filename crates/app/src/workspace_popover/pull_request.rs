//! The pull request form: title and description, typed or written by the
//! chat's agent, opened with `gh` without leaving the app.

use std::path::PathBuf;

use aether_git::GitOp;
use aether_ui::{field, field_area};
use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::button::ButtonVariants;
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::notification::Notification;
use gpui_kit::component::{ActiveTheme, Disableable, Sizable, WindowExt, h_flex, v_flex};
use gpui_kit::{AnyElement, Context, Window, div, prelude::*, px};

use super::model::pr_args;
use super::{PUBLISH_NAME_CONTEXT, PopConfirm, PopView, gh};
use crate::app::{ChatApp, pr_prompt, split_pr};

impl ChatApp {
    /// Shows the form; text typed for another repo or branch is dropped.
    pub(super) fn open_pr_view(
        &mut self,
        top: PathBuf,
        branch: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let target = Some((top, branch));
        if self.workspace_pop.pr_for != target {
            self.workspace_pop.pr_for = target;
            self.set_pr_text("", "", window, cx);
        }
        self.pop_view(PopView::PullRequest, window, cx);
    }

    fn set_pr_text(
        &mut self,
        title: &str,
        body: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let pop = &self.workspace_pop;
        pop.pr_title.update(cx, |s, cx| s.set_value(title.to_string(), window, cx));
        pop.pr_body.update(cx, |s, cx| s.set_value(body.to_string(), window, cx));
    }

    fn write_pr(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(target) = self.workspace_pop.pr_for.clone() else { return };
        if self.workspace_pop.pr_writing {
            return;
        }
        self.workspace_pop.pr_writing = true;
        self.workspace_pop.error = None;
        let task = self.agent.git_branch_context(target.0.clone());
        cx.spawn_in(window, async move |this, cx| {
            let context = task.await;
            this.update_in(cx, |this, window, cx| match context {
                Err(e) => {
                    this.workspace_pop.pr_writing = false;
                    this.pop_error(e, cx);
                }
                Ok(context) => {
                    this.draft_text(pr_prompt(&context), window, cx, move |this, r, window, cx| {
                        this.workspace_pop.pr_writing = false;
                        match r {
                            Err(e) => this.pop_error(e, cx),
                            // the form moved to another branch meanwhile
                            Ok(_) if this.workspace_pop.pr_for.as_ref() != Some(&target) => {}
                            Ok(text) => {
                                let (title, body) = split_pr(&text);
                                this.set_pr_text(&title, &body, window, cx);
                            }
                        }
                    })
                }
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    /// Pushes what the remote lacks, then opens the pull request.
    fn submit_pr(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.pr_off(cx).is_some() || self.workspace_pop.pr_creating {
            return;
        }
        let Some(target) = self.workspace_pop.pr_for.clone() else { return };
        let Some(status) = self.git_status() else { return };
        let ahead = status.ahead_behind.is_none_or(|(ahead, _)| ahead > 0);
        let pop = &mut self.workspace_pop;
        let title = pop.pr_title.read(cx).value().trim().to_string();
        let args = pr_args(&title, pop.pr_body.read(cx).value().trim(), pop.pr_draft);
        pop.pr_creating = true;
        pop.error = None;
        let top = target.0.clone();
        let push = ahead.then(|| self.agent.git_apply(top.clone(), GitOp::Push));
        cx.spawn_in(window, async move |this, cx| {
            let pushed = match push {
                Some(push) => push.await.map(drop),
                None => Ok(()),
            };
            let result = match pushed {
                Err(e) => Err(format!("Couldn't push the branch: {e}")),
                Ok(()) => {
                    cx.background_executor()
                        .spawn(async move { gh::output(&top, &args, gh::SLOW) })
                        .await
                }
            };
            this.update_in(cx, |this, window, cx| {
                this.workspace_pop.pr_creating = false;
                this.refresh_git(false, cx);
                match result {
                    Err(e) => this.pop_error(e, cx),
                    Ok(out) => {
                        let url = out.lines().rev().map(str::trim).find(|l| l.starts_with("https"));
                        let note = Notification::success(format!("Opened pull request: {title}"));
                        window.push_notification(
                            match url.map(str::to_string) {
                                Some(url) => note
                                    .title("Click to open it on GitHub")
                                    .on_click(move |_, _, cx| cx.open_url(&url)),
                                None => note,
                            },
                            cx,
                        );
                        if this.workspace_pop.pr_for.as_ref() == Some(&target) {
                            this.workspace_pop.pr_for = None;
                            if this.workspace_pop.view == PopView::PullRequest {
                                this.pop_view(PopView::Main, window, cx);
                            }
                        }
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    /// Why the form can't be sent now.
    fn pr_off(&self, cx: &Context<Self>) -> Option<&'static str> {
        let status = self.git_status();
        let here = status.map(|s| (s.top.clone(), s.branch.clone().unwrap_or_default()));
        if here.is_none() || here != self.workspace_pop.pr_for {
            Some("The branch changed. Go back and open the form again")
        } else if self.git.busy() {
            Some("Another git command is running")
        } else {
            let title = self.workspace_pop.pr_title.read(cx).value();
            title.trim().is_empty().then_some("Give it a title")
        }
    }

    pub(super) fn pop_pull_request(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        self.workspace_pop.rows(1, cx);
        let off = self.pr_off(cx);
        let ahead = self.git_status().and_then(|s| s.ahead_behind).map_or(0, |(ahead, _)| ahead);
        let muted = cx.theme().muted_foreground;
        let label = |t: &'static str| div().text_xs().text_color(muted).child(t);
        let note = match (off, ahead) {
            (Some(why), _) => why.to_string(),
            (None, 0) => "Opens it on GitHub via gh".to_string(),
            (None, n) => format!("Pushes {n} commit{} first", if n == 1 { "" } else { "s" }),
        };
        let pop = &self.workspace_pop;
        let (writing, creating) = (pop.pr_writing, pop.pr_creating);
        vec![
            v_flex()
                .gap(px(4.))
                .px(px(10.))
                .pb(px(4.))
                .child(label("Title"))
                .child(
                    div()
                        .key_context(PUBLISH_NAME_CONTEXT)
                        .on_action(cx.listener(|this, _: &PopConfirm, window, cx| {
                            this.submit_pr(window, cx)
                        }))
                        .child(field(&pop.pr_title).small().aria_label("Pull request title")),
                )
                .child(label("Description"))
                .child(field_area(&pop.pr_body).aria_label("Pull request description"))
                .into_any_element(),
            div()
                .px(px(10.))
                .py(px(4.))
                .child(
                    Checkbox::new("pop-pr-draft")
                        .label("Open as a draft")
                        .checked(pop.pr_draft)
                        .on_click(cx.listener(|this, checked: &bool, _, cx| {
                            this.workspace_pop.pr_draft = *checked;
                            cx.notify();
                        })),
                )
                .into_any_element(),
            div().px(px(10.)).text_xs().text_color(muted).child(note).into_any_element(),
            h_flex()
                .gap(px(8.))
                .justify_end()
                .px(px(10.))
                .pt(px(6.))
                .pb(px(2.))
                .child(
                    aether_ui::button("pop-pr-write")
                        .outline()
                        .icon(Lucide::Sparkles)
                        .label("Write with AI")
                        .tooltip("Have this chat's agent write both from the branch's commits")
                        .loading(writing)
                        .disabled(writing || creating)
                        .on_click(cx.listener(|this, _, window, cx| this.write_pr(window, cx))),
                )
                .child(
                    aether_ui::button("pop-pr-create")
                        .primary()
                        .label("Create")
                        .loading(creating)
                        .disabled(off.is_some() || creating || writing)
                        .on_click(cx.listener(|this, _, window, cx| this.submit_pr(window, cx))),
                )
                .into_any_element(),
        ]
    }
}
