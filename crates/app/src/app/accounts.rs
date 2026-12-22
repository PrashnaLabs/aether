//! Several accounts for each coding agent. A CLI's account is a folder of its own that
//! holds its login; an ACP account is another command, a local one another server.
//! Antigravity's accounts are in `agy_accounts`.

use std::path::PathBuf;

use aether_core::{Account, Provider, Settings, config_dir, create_private_dir};
use gpui_kit::component::{
    ActiveTheme, Disableable, Sizable, button::ButtonVariants, h_flex, v_flex,
};
use gpui_kit::{Context, SharedString, Window, div, prelude::*, px};

use super::ChatApp;
use crate::settings_view::labeled_input;
use crate::terminal::account_cli;

/// Example of what an account points at, for providers where that isn't a login folder.
pub(crate) fn value_hint(provider: Provider) -> Option<&'static str> {
    match provider {
        Provider::Acp => Some("goose acp"),
        Provider::LocalAgent => Some("http://localhost:1234/v1"),
        _ => None,
    }
}

/// What the CLI calls signing in; `None` when Aether has nothing to run for it.
fn sign_in_args(provider: Provider) -> Option<&'static str> {
    match provider {
        Provider::Claude => Some("auth login"),
        Provider::Codex => Some("login"),
        // the background service would save the login as its own
        Provider::OpenCode => Some("auth login --standalone"),
        // Pi signs in from inside, with /login
        Provider::Pi => Some(""),
        _ => None,
    }
}

/// The shell command that signs account `name` in.
fn sign_in_command(settings: &Settings, provider: Provider, name: &str) -> Option<String> {
    let args = sign_in_args(provider)?;
    let mut settings = settings.clone();
    settings.default_accounts.insert(provider.key().into(), name.into());
    settings.active_account(provider)?;
    Some(format!("{} {args}", account_cli(&settings, provider)?).trim_end().to_string())
}

/// Why `name` can't be a new account's name, which also names its folder.
fn name_problem(name: &str) -> Option<&'static str> {
    let bad = |c: char| c.is_control() || "/\\:*?\"<>|".contains(c);
    if name.is_empty() {
        Some("Give the account a name.")
    } else if name.chars().count() > 60 {
        Some("That name is too long.")
    } else if name.starts_with('.') || name.ends_with('.') || name.contains(bad) {
        Some("A name can't start or end with a dot or contain / \\ : * ? \" < > |")
    } else {
        None
    }
}

/// Where Aether keeps account `name`'s login; `None` for a name that isn't a plain folder.
fn account_folder(provider: Provider, name: &str) -> Option<PathBuf> {
    if name_problem(name).is_some() {
        return None;
    }
    Some(config_dir()?.join("accounts").join(provider.key()).join(name))
}

/// The account to add for `name` and, where the provider needs one, `value`.
fn new_account(
    accounts: &[Account],
    provider: Provider,
    name: &str,
    value: &str,
) -> Result<Account, String> {
    let (name, value) = (name.trim(), value.trim());
    if let Some(problem) = name_problem(name) {
        return Err(problem.into());
    }
    // folders on macOS and Windows ignore case
    let taken =
        |a: &Account| a.provider == provider && a.name.to_lowercase() == name.to_lowercase();
    if accounts.iter().any(taken) {
        return Err(format!("{name} is already listed."));
    }
    let dir = match provider {
        Provider::Acp if value.is_empty() => {
            return Err("Enter the command that starts this agent.".into());
        }
        Provider::LocalAgent if value.is_empty() || value.contains(char::is_whitespace) => {
            return Err("Enter the server's URL.".into());
        }
        Provider::Acp | Provider::LocalAgent => value.to_string(),
        _ => {
            let dir = account_folder(provider, name).ok_or("No folder to keep the login in.")?;
            dir.to_string_lossy().into_owned()
        }
    };
    Ok(Account { provider, name: name.into(), dir })
}

impl ChatApp {
    fn account_problem(&mut self, provider: Provider, problem: String, cx: &mut Context<Self>) {
        self.key_error = Some((provider, problem.into()));
        cx.notify();
    }

    fn add_account(&mut self, provider: Provider, window: &mut Window, cx: &mut Context<Self>) {
        let Some((name, value)) = self.account_inputs.get(&provider).cloned() else { return };
        self.key_error = None;
        let (typed, target) = (name.read(cx).value(), value.read(cx).value());
        let account = match new_account(&self.settings.accounts, provider, &typed, &target) {
            Ok(account) => account,
            Err(problem) => return self.account_problem(provider, problem, cx),
        };
        if value_hint(provider).is_none()
            && let Err(e) = create_private_dir(&PathBuf::from(&account.dir))
        {
            let problem = format!("Couldn't create {} ({e}).", account.dir);
            return self.account_problem(provider, problem, cx);
        }
        self.update_settings(cx, |s| s.accounts.push(account));
        for input in [name, value] {
            input.update(cx, |s, cx| s.set_value("", window, cx));
        }
        cx.notify();
    }

    /// Takes `name` off the list. Deletes its folder only when Aether made it.
    fn remove_account(&mut self, provider: Provider, name: &str, cx: &mut Context<Self>) {
        self.key_remove = None;
        let mine = |a: &Account| a.provider == provider && a.name == name;
        let Some(dir) = self.settings.accounts.iter().find(|a| mine(a)).map(|a| &a.dir) else {
            return cx.notify();
        };
        let dir = PathBuf::from(dir);
        if account_folder(provider, name).is_some_and(|ours| ours == dir)
            && let Err(e) = std::fs::remove_dir_all(&dir)
            && e.kind() != std::io::ErrorKind::NotFound
        {
            let problem = format!("Couldn't delete {} ({e}).", dir.display());
            return self.account_problem(provider, problem, cx);
        }
        self.update_settings(cx, |s| s.accounts.retain(|a| !mine(a)));
        cx.notify();
    }

    /// Runs the CLI's own sign-in for account `name` in Aether's terminal.
    fn sign_in_account(
        &mut self,
        provider: Provider,
        name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(command) = sign_in_command(&self.settings, provider, name) else { return };
        let key = SharedString::from(format!("sign-in-{}-{name}", provider.key()));
        let title = SharedString::from(format!("{} sign-in", provider.label()));
        self.run_in_global_terminal(key, title, command, window, cx);
    }

    /// `provider`'s own login, its accounts, and a form that adds one.
    pub(crate) fn account_rows(
        &self,
        provider: Provider,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let (fg, muted) = (cx.theme().foreground, cx.theme().muted_foreground);
        let hint = match provider {
            Provider::Acp => {
                "More ACP agents, each with its own command. The one in use starts new sessions."
            }
            Provider::LocalAgent => "More model servers. The one in use answers new sessions.",
            Provider::Pi => {
                "Each account has its own login, settings and history. To sign in, type /login once Pi opens."
            }
            _ => {
                "Each account has its own login, settings and history. The one in use starts new sessions."
            }
        };
        let own = match provider {
            Provider::Acp => "Command above",
            Provider::LocalAgent => "Direct Chat's server",
            _ => "Default login",
        };
        let active = self.settings.active_account(provider).map(|a| a.name.clone());
        // the sign-in line is written for a Unix shell
        let signs_in = cfg!(unix) && sign_in_args(provider).is_some();
        let accounts = self.settings.accounts.iter().filter(|a| a.provider == provider);
        let rows: Vec<_> = std::iter::once((None, String::new()))
            .chain(accounts.map(|a| (Some(a.name.clone()), a.dir.clone())))
            .enumerate()
            .map(|(i, (name, dir))| {
                let id = |what: &str| {
                    SharedString::from(format!("account-{}-{what}-{i}", provider.key()))
                };
                let selector = format!("account-{}-{i}", provider.key());
                let used = active == name;
                let removing = name.is_some()
                    && self
                        .key_remove
                        .as_ref()
                        .is_some_and(|(p, n)| *p == provider && Some(n) == name.as_ref());
                let (pick, title) = (name.clone(), name.clone().unwrap_or(own.into()));
                let mut line = h_flex()
                    .gap_2()
                    .items_center()
                    .child(div().flex_1().min_w_0().truncate().text_sm().text_color(fg).child(title));
                if self.account_resting(provider, name.as_deref().unwrap_or_default()) {
                    line = line.child(
                        div().flex_none().text_xs().text_color(muted).child("Out of quota"),
                    );
                }
                line = if used {
                    line.child(div().flex_none().text_xs().text_color(muted).child("Active"))
                } else {
                    line.child(
                        aether_ui::button(id("use"))
                            .ghost()
                            .xsmall()
                            .label("Use")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.switch_account(provider, pick.clone(), cx)
                            })),
                    )
                };
                if let Some(name) = name.clone() {
                    let remove = name.clone();
                    line = line
                        .when(signs_in, |line| {
                            line.child(
                                aether_ui::button(id("sign-in"))
                                    .ghost()
                                    .xsmall()
                                    .label("Sign in")
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.sign_in_account(provider, &name, window, cx)
                                    })),
                            )
                        })
                        .child(
                            aether_ui::button(id("remove"))
                                .ghost()
                                .xsmall()
                                .label("Remove")
                                .disabled(used)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.key_remove = Some((provider, remove.clone()));
                                    this.key_error = None;
                                    cx.notify();
                                })),
                        );
                }
                let confirm = name.filter(|_| removing).map(|name| {
                    let ours = account_folder(provider, &name)
                        .is_some_and(|folder| folder == PathBuf::from(&dir));
                    let warning = if ours && value_hint(provider).is_none() {
                        format!("Remove {name}? This deletes its login, settings and history from this computer.")
                    } else {
                        format!("Remove {name} from the list?")
                    };
                    h_flex()
                        .gap_2()
                        .items_center()
                        .child(div().text_xs().text_color(fg).child(warning))
                        .child(
                            aether_ui::button(id("confirm"))
                                .danger()
                                .xsmall()
                                .label("Remove")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.remove_account(provider, &name, cx)
                                })),
                        )
                        .child(aether_ui::button(id("cancel")).ghost().xsmall().label("Cancel").on_click(
                            cx.listener(|this, _, _, cx| {
                                this.key_remove = None;
                                cx.notify();
                            }),
                        ))
                });
                v_flex()
                    .id(id("row"))
                    .debug_selector(move || selector)
                    .gap(px(2.))
                    .child(line)
                    .when(!dir.is_empty(), |row| {
                        row.child(div().truncate().text_xs().text_color(muted).child(dir))
                    })
                    .children(confirm)
            })
            .collect();
        let form = self.account_inputs.get(&provider).map(|(name, value)| {
            let target = match provider {
                Provider::Acp => Some("Its command"),
                Provider::LocalAgent => Some("Its URL"),
                _ => None,
            };
            h_flex()
                .gap_3()
                .items_end()
                .child(labeled_input("New account", name, muted))
                .children(target.map(|label| labeled_input(label, value, muted)))
                .child(
                    aether_ui::button(SharedString::from(format!(
                        "account-{}-add",
                        provider.key()
                    )))
                    .small()
                    .label("Add")
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.add_account(provider, window, cx)
                    })),
                )
        });
        v_flex()
            .gap_2()
            .child(div().text_xs().text_color(muted).child(hint))
            .children(rows)
            .children(form)
            .children(
                self.key_error_for(provider).map(|e| {
                    div().text_xs().text_color(aether_ui::theme::warning_text(cx)).child(e)
                }),
            )
    }
}

#[cfg(test)]
#[path = "../../tests/unit/app/accounts.rs"]
mod tests;
