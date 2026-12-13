use std::collections::HashMap;

use aether_core::Message;
use aether_driver::CliModel;
use aether_ui::{FoldLine, FootFacts, TurnFooter, TurnOutcome, tool_counts};
use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::button::ButtonVariants;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{Icon, Sizable, h_flex};
use gpui_kit::{AnyElement, App, SharedString, div, prelude::*};

use super::checks::{checks_detail, checks_label, first_failed};
use crate::app::ChatApp;
use crate::app::format::{cost_text, format_time, reply_spend};
use crate::app::sidebar::model_label;

fn foot_facts(
    message: &Message,
    models: &[CliModel],
    prices: &HashMap<String, (f64, f64)>,
    stopped: bool,
) -> FootFacts {
    let (tools, subagents) = tool_counts(&message.steps);
    let model = message.served_model.clone().or(message.model.clone());
    let (micros, estimated) = reply_spend(message, prices);
    let cost = cost_text(micros, estimated);
    FootFacts {
        outcome: TurnOutcome::of(message, stopped),
        duration_ms: message.elapsed_ms,
        tools,
        subagents,
        model: model.map(|m| model_label(models, &m)),
        tokens_in: message.prompt_tokens,
        tokens_out: message.completion_tokens,
        cached: message.cached_tokens,
        cost,
        at: message.ended_at_ms.and_then(format_time),
    }
}

impl ChatApp {
    fn stopped(&self, msg: usize) -> bool {
        let chat = &self.chats[self.active];
        chat.stopped && msg + 1 == chat.messages.len()
    }

    pub(in crate::app) fn fold_row(
        &self,
        msg: usize,
        view: &crate::app::SessionHandle,
    ) -> AnyElement {
        let chat = &self.chats[self.active];
        let Some(message) = chat.messages.get(msg) else {
            return div().into_any_element();
        };
        let open = chat.open_steps.get(&msg).copied().unwrap_or(false);
        let view = view.clone();
        FoldLine::new(
            format!("{}-{msg}-fold", chat.session),
            message,
            TurnOutcome::of(message, self.stopped(msg)),
            message.elapsed_ms,
            open,
        )
        .on_toggle(move |open, _, cx| {
            view.update(cx, |this, cx| this.set_steps_open(msg, open, cx));
        })
        .into_any_element()
    }

    /// The turn's after-turn checks: running, passed, or failed with a way to ask for a fix.
    fn checks_badge(
        &self,
        msg: usize,
        view: &crate::app::SessionHandle,
        cx: &App,
    ) -> Option<AnyElement> {
        let chat = &self.chats[self.active];
        let message = chat.messages.get(msg)?;
        let id = SharedString::from(format!("{}-{msg}-checks", chat.session));
        if self.checks_running(chat.id, chat.epoch, msg) {
            let row = h_flex().gap_1().items_center().child(Icon::new(Lucide::ListChecks).xsmall());
            return Some(row.child("Checking…").into_any_element());
        }
        if message.checks.is_empty() {
            return None;
        }
        let (label, detail) = (checks_label(&message.checks), checks_detail(&message.checks));
        if first_failed(&message.checks).is_some() {
            let view = view.clone();
            let tip = format!("{detail}\nClick to ask the agent to fix it.");
            return Some(
                aether_ui::button(id)
                    .ghost()
                    .xsmall()
                    .icon(Lucide::CircleX)
                    .label(label)
                    .text_color(aether_ui::theme::danger_text(cx))
                    .tooltip(tip)
                    .on_click(move |_, window, cx| {
                        view.update(cx, |this, cx| this.ask_to_fix_check(msg, window, cx));
                    })
                    .into_any_element(),
            );
        }
        let tip = SharedString::from(detail);
        Some(
            h_flex()
                .id(id)
                .gap_1()
                .items_center()
                .child(
                    Icon::new(Lucide::CircleCheck)
                        .xsmall()
                        .text_color(aether_ui::theme::success_text(cx)),
                )
                .child(label)
                .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                .into_any_element(),
        )
    }

    pub(in crate::app) fn footer_row(
        &self,
        msg: usize,
        view: &crate::app::SessionHandle,
        cx: &App,
    ) -> Option<AnyElement> {
        let chat = &self.chats[self.active];
        let message = chat.messages.get(msg)?;
        let last = msg + 1 == chat.messages.len();
        let busy = chat.cancel.is_some();
        let (copy_it, retry_it) = (!message.text.trim().is_empty(), last && !busy);
        let (retry, copy, save_note) = (view.clone(), view.clone(), view.clone());
        let undo = (!busy && self.can_undo(msg)).then(|| view.clone());
        let note_text = message.text.clone();
        let models = self.probes.get(&chat.provider).map_or(&[][..], |probe| &probe.models);
        let facts = foot_facts(message, models, &self.model_prices, self.stopped(msg));
        let badge = self.checks_badge(msg, view, cx);
        let footer = TurnFooter::new(format!("{}-{msg}-foot", chat.session), &facts)
            .when_some(badge, |footer, badge| footer.badge(badge))
            .when(copy_it && self.settings.notes_enabled, |footer| {
                footer.on_save_note(move |_, window, cx| {
                    save_note.update(cx, |this, cx| {
                        this.save_chat_note(note_text.clone(), window, cx);
                    });
                })
            })
            .when(copy_it, |footer| {
                footer.copied(self.copied == Some((self.active, msg))).on_copy(move |_, _, cx| {
                    copy.update(cx, |this, cx| this.copy_message(msg, cx));
                })
            })
            .when_some(undo, |footer, undo| {
                footer.on_undo(move |_, window, cx| {
                    undo.update(cx, |this, cx| this.confirm_undo_turn(msg, window, cx));
                })
            })
            .when(retry_it, |footer| {
                footer.on_retry(move |_, window, cx| {
                    retry.update(cx, |this, cx| this.retry(window, cx));
                })
            });
        Some(footer.into_any_element())
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/app/chat/turn.rs"]
mod tests;
