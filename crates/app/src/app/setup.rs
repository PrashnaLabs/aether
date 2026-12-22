//! The start screen's agent setup card: which agent CLIs are ready, how to
//! install the rest, shown on first run with none ready or when asked for.

use aether_core::Provider;
use aether_driver::ProviderProbe;
use aether_ui::theme::Corners;
use gpui_kit::component::button::ButtonVariants;
use gpui_kit::component::clipboard::Clipboard;
use gpui_kit::component::{ActiveTheme, Sizable, h_flex, v_flex};
use gpui_kit::{AnyElement, Context, SharedString, Window, div, prelude::*, px};

use super::{CLIS, ChatApp};

/// The command that installs `provider`'s CLI; Antigravity has no one-liner here.
pub(crate) fn install_command(provider: Provider) -> Option<&'static str> {
    match provider {
        Provider::Claude => Some("npm install -g @anthropic-ai/claude-code"),
        Provider::Codex => Some("npm install -g @openai/codex"),
        Provider::OpenCode => Some("npm install -g opencode-ai"),
        Provider::Pi => Some("npm install -g @earendil-works/pi-coding-agent"),
        _ => None,
    }
}

/// One CLI's state in words; `None` while it's still being checked.
pub(crate) fn setup_state(provider: Provider, probe: Option<&ProviderProbe>) -> Option<String> {
    let probe = probe?;
    Some(match (&probe.degraded, probe.installed) {
        (_, false) if provider == Provider::Antigravity => {
            "Not installed. Get it from antigravity.google".into()
        }
        (_, false) if provider == Provider::Acp => {
            "Not set up. Add its command in Settings → Coding agents".into()
        }
        (_, false) if provider == Provider::LocalAgent => {
            "No local model found. Start Ollama or LM Studio".into()
        }
        (_, false) => "Not installed".into(),
        (Some(why), true) => why.clone(),
        (None, true) => match &probe.version {
            Some(v) => format!("Ready · {v}"),
            None => "Ready".into(),
        },
    })
}

impl ChatApp {
    fn cli_ready(&self, p: Provider) -> bool {
        self.probes.get(&p).is_some_and(|pr| pr.installed && pr.degraded.is_none())
    }

    /// On first run with no agent ready, once every CLI was checked, or when asked for.
    pub(crate) fn setup_shown(&self) -> bool {
        self.setup_open
            || (!self.settings.setup_seen
                && CLIS.iter().all(|p| self.probes.contains_key(p))
                && !CLIS.iter().any(|&p| self.cli_ready(p)))
    }

    /// "Check agent setup": shows the card on a new chat and checks every CLI again.
    pub(crate) fn check_setup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.setup_open = true;
        self.probe_providers(&CLIS, window, cx);
        if !self.chats[self.active].messages.is_empty() {
            self.new_chat_in_current_project(window, cx);
        }
    }

    pub(crate) fn render_setup(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let (muted, border) = (theme.muted_foreground, theme.border);
        let rows = CLIS.map(|p| {
            let state = setup_state(p, self.probes.get(&p)).unwrap_or_else(|| "Checking…".into());
            let command = (!self.probes.get(&p).is_some_and(|pr| pr.installed))
                .then(|| install_command(p))
                .flatten();
            h_flex()
                .gap(px(8.))
                .items_center()
                .min_h(px(28.))
                .child(aether_ui::provider_icon(p).size(px(14.)))
                .child(div().w(px(110.)).flex_none().child(p.label()))
                .child(div().flex_1().min_w_0().truncate().text_color(muted).child(state))
                .children(command.map(|c| {
                    h_flex()
                        .gap(px(4.))
                        .items_center()
                        .px(px(6.))
                        .corner(px(6.))
                        .border_1()
                        .border_color(border)
                        .font_family(theme.mono_font_family.clone())
                        .text_size(px(11.5))
                        .child(c)
                        .child(
                            Clipboard::new(SharedString::from(format!("setup-copy-{}", p.key())))
                                .value(c)
                                .tooltip("Copy command"),
                        )
                }))
        });
        let recheck = aether_ui::button("setup-recheck")
            .outline()
            .small()
            .label("Recheck")
            .tooltip("Check every agent CLI again")
            .on_click(cx.listener(|this, _, window, cx| this.probe_providers(&CLIS, window, cx)));
        let done = aether_ui::button("setup-done").primary().small().label("Done").on_click(
            cx.listener(|this, _, _, cx| {
                this.setup_open = false;
                this.update_settings(cx, |s| s.setup_seen = true);
                cx.notify();
            }),
        );
        v_flex()
            .id("setup-card")
            .debug_selector(|| "setup-card".into())
            .w_full()
            .max_w(aether_ui::theme::CONTENT_WIDTH)
            .mx_auto()
            .p(px(16.))
            .gap(px(8.))
            .corner(px(12.))
            .border_1()
            .border_color(border)
            .text_size(px(13.))
            .child(div().text_size(px(15.)).child("Set up your agents"))
            .child(div().text_color(muted).child(
                "Aether runs the agent CLIs on your computer. Install one, sign in to it once in a terminal, then Recheck.",
            ))
            .children(rows)
            .child(h_flex().pt(px(4.)).gap(px(8.)).justify_end().child(recheck).child(done))
            .into_any_element()
    }
}

#[cfg(test)]
#[path = "../../tests/unit/app/setup.rs"]
mod tests;
