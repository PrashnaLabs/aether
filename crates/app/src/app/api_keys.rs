//! Several keys per API provider, tried in the user's order: a key that runs out of
//! credit, is rate limited or is rejected hands over to the next.

use std::collections::HashMap;

use aether_agent::usage::fetch_key_usage;
use aether_core::{ApiKey, KeyFailure, Provider};
use gpui_kit::component::input::InputState;
use gpui_kit::{Context, Entity, SharedString, Window};

use super::providers::deepseek_probe;
use super::{ChatApp, now_ms};
use crate::settings::{self, LoadedKey};

const RATE_LIMIT_RETRY_MS: i64 = 60_000;
// ponytail: a 402 can't say when credit comes back, so the key gets another try every
// 15 min (one quick failed call); read OpenRouter's account balance if a management key is ever added
const OUT_OF_CREDIT_RETRY_MS: i64 = 15 * 60_000;

/// Whether a key that failed with `failure` at `at` is due another try at `now`.
/// A rejected key waits until the user replaces it.
pub(crate) fn due_again(failure: KeyFailure, at: i64, now: i64) -> bool {
    match failure {
        KeyFailure::RateLimited => now - at >= RATE_LIMIT_RETRY_MS,
        KeyFailure::OutOfCredit => now - at >= OUT_OF_CREDIT_RETRY_MS,
        KeyFailure::Rejected => false,
    }
}

/// `keys` in the order to send with: working ones in the user's order, then resting
/// ones that may have recovered. With every key rejected, all of them, so the
/// provider's own error says why.
pub(crate) fn send_order(
    keys: &[LoadedKey],
    failed: impl Fn(&str) -> Option<(KeyFailure, i64)>,
    now: i64,
) -> Vec<&LoadedKey> {
    let rest = |k: &LoadedKey| failed(&k.name).filter(|&(f, at)| !due_again(f, at, now));
    let (mut order, resting): (Vec<_>, Vec<_>) = keys.iter().partition(|k| rest(k).is_none());
    order.extend(
        resting.into_iter().filter(|k| rest(k).is_some_and(|(f, _)| f != KeyFailure::Rejected)),
    );
    if order.is_empty() { keys.iter().collect() } else { order }
}

/// The key's last four characters, enough to match it against the provider's key list.
/// Short keys get no hint, so the hint never gives away most of a key.
pub(crate) fn key_hint(key: &str) -> String {
    let chars: Vec<char> = key.chars().collect();
    if chars.len() < 12 {
        return String::new();
    }
    format!("ends in {}", chars[chars.len() - 4..].iter().collect::<String>())
}

/// Why `name` can't be a new name among `keys`, if it can't.
pub(crate) fn name_problem(keys: &[LoadedKey], name: &str) -> Option<String> {
    keys.iter()
        .any(|k| k.name.eq_ignore_ascii_case(name))
        .then(|| format!("A key named \"{name}\" is already listed."))
}

/// Moves `provider`'s saved key `name` one place up or down among that provider's keys.
pub(crate) fn move_saved(keys: &mut [ApiKey], provider: Provider, name: &str, up: bool) -> bool {
    move_among(keys, |k| k.provider == provider, |k| k.name == name, up)
}

/// Moves the item `is_it` one place up or down among the items `ours` picks.
pub(crate) fn move_among<T>(
    items: &mut [T],
    ours: impl Fn(&T) -> bool,
    is_it: impl Fn(&T) -> bool,
    up: bool,
) -> bool {
    let ours: Vec<usize> = (0..items.len()).filter(|&i| ours(&items[i])).collect();
    let Some(at) = ours.iter().position(|&i| is_it(&items[i])) else { return false };
    let other = if up { at.checked_sub(1) } else { Some(at + 1) };
    let Some(&other) = other.and_then(|o| ours.get(o)) else { return false };
    items.swap(ours[at], other);
    true
}

impl ChatApp {
    fn key_inputs(&self, provider: Provider) -> (Entity<InputState>, Entity<InputState>) {
        match provider {
            Provider::DeepSeek => {
                (self.deepseek_key_name_input.clone(), self.deepseek_key_input.clone())
            }
            _ => (self.key_name_input.clone(), self.key_input.clone()),
        }
    }

    pub(crate) fn keys(&self, provider: Provider) -> &[LoadedKey] {
        self.api_keys.get(&provider).map_or(&[], Vec::as_slice)
    }

    fn failure(&self, provider: Provider, name: &str) -> Option<(KeyFailure, i64)> {
        self.key_failures.get(&(provider, name.to_string())).copied()
    }

    /// `provider`'s keys as (name, key), in the order a new run tries them.
    pub(crate) fn keys_for(&self, provider: Provider) -> Vec<(String, String)> {
        send_order(self.keys(provider), |n| self.failure(provider, n), now_ms())
            .into_iter()
            .map(|k| (k.name.clone(), k.secret.clone()))
            .collect()
    }

    /// The key a new run of `provider` starts with.
    pub(crate) fn active_key(&self, provider: Provider) -> Option<&LoadedKey> {
        send_order(self.keys(provider), |n| self.failure(provider, n), now_ms()).first().copied()
    }

    /// "Active", "Ready", or why the key is resting.
    pub(crate) fn key_state_label(&self, provider: Provider, name: &str) -> (&'static str, bool) {
        match self.failure(provider, name).filter(|&(f, at)| !due_again(f, at, now_ms())) {
            Some((failure, _)) => (failure.label(), false),
            None if self.active_key(provider).is_some_and(|k| k.name == name) => ("Active", true),
            None => ("Ready", true),
        }
    }

    /// A run reported that `name` failed; new runs skip it until it's due another try.
    pub(crate) fn mark_key_failed(
        &mut self,
        provider: Provider,
        name: String,
        failure: KeyFailure,
        cx: &mut Context<Self>,
    ) {
        self.key_failures.insert((provider, name), (failure, now_ms()));
        if provider.is_api() {
            self.show_active_key_usage(provider);
        }
        cx.notify();
    }

    /// Saves the key typed for `provider` under the typed name, last in the order.
    pub(crate) fn add_key(
        &mut self,
        provider: Provider,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (name_input, key_input) = self.key_inputs(provider);
        let secret = key_input.read(cx).value().trim().to_string();
        if secret.is_empty() {
            return;
        }
        let saved = self.settings.api_keys.iter().filter(|k| k.provider == provider).count();
        let typed = name_input.read(cx).value().trim().to_string();
        let name = if typed.is_empty() { format!("Key {}", saved + 1) } else { typed };
        let problem = name_problem(self.keys(provider), &name).or_else(|| {
            let same = self.keys(provider).iter().find(|k| k.secret == secret)?;
            Some(format!("That key is already listed as \"{}\".", same.name))
        });
        if let Some(problem) = problem {
            self.key_error = Some((provider, problem.into()));
            return cx.notify();
        }
        let account = settings::new_account(provider, &self.settings.api_keys, now_ms());
        if let Err(e) = settings::store_key(&account, &secret) {
            self.key_error =
                Some((provider, format!("Couldn't save to the system keychain ({e}).").into()));
            return cx.notify();
        }
        self.update_settings(cx, |s| {
            s.api_keys.push(ApiKey { provider, name: name.clone(), keychain: account.clone() })
        });
        let keys = self.api_keys.entry(provider).or_default();
        // saved keys come before the environment's
        let at = keys.iter().position(|k| k.keychain.is_none()).unwrap_or(keys.len());
        keys.insert(at, LoadedKey { name, secret, keychain: Some(account) });
        self.key_error = None;
        name_input.update(cx, |input, cx| input.clean(window, cx));
        key_input.update(cx, |input, cx| input.clean(window, cx));
        self.keys_changed(provider, window, cx);
    }

    pub(crate) fn ask_remove_key(
        &mut self,
        provider: Provider,
        name: String,
        cx: &mut Context<Self>,
    ) {
        self.key_remove = Some((provider, name));
        self.key_error = None;
        cx.notify();
    }

    /// Deletes the key waiting for confirmation from the keychain and the list.
    pub(crate) fn confirm_remove_key(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((provider, name)) = self.key_remove.take() else { return };
        let account =
            self.keys(provider).iter().find(|k| k.name == name).and_then(|k| k.keychain.clone());
        let Some(account) = account else { return cx.notify() };
        if let Err(e) = settings::delete_key(&account) {
            self.key_error = Some((
                provider,
                format!("Couldn't delete it from the system keychain ({e}).").into(),
            ));
            return cx.notify();
        }
        self.update_settings(cx, |s| s.api_keys.retain(|k| k.keychain != account));
        if let Some(keys) = self.api_keys.get_mut(&provider) {
            keys.retain(|k| k.name != name);
        }
        let id = (provider, name);
        self.key_failures.remove(&id);
        self.key_usage.remove(&id);
        self.keys_changed(provider, window, cx);
    }

    pub(crate) fn move_key(
        &mut self,
        provider: Provider,
        name: &str,
        up: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut saved = self.settings.api_keys.clone();
        if !move_saved(&mut saved, provider, name, up) {
            return;
        }
        self.update_settings(cx, |s| s.api_keys = saved);
        let rank: HashMap<String, usize> = self
            .settings
            .api_keys
            .iter()
            .filter(|k| k.provider == provider)
            .enumerate()
            .map(|(i, k)| (k.keychain.clone(), i))
            .collect();
        if let Some(keys) = self.api_keys.get_mut(&provider) {
            keys.sort_by_key(|k| {
                k.keychain.as_ref().and_then(|a| rank.get(a)).copied().unwrap_or(usize::MAX)
            });
        }
        self.keys_changed(provider, window, cx);
    }

    pub(crate) fn start_key_rename(
        &mut self,
        provider: Provider,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.key_rename_input.update(cx, |input, cx| {
            input.set_value(name.clone(), window, cx);
            input.focus(window, cx);
        });
        self.key_rename = Some((provider, name));
        self.key_error = None;
        cx.notify();
    }

    pub(crate) fn finish_key_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((provider, old)) = self.key_rename.take() else { return };
        let new = self.key_rename_input.read(cx).value().trim().to_string();
        if new.is_empty() || new == old {
            return cx.notify();
        }
        let others: Vec<LoadedKey> =
            self.keys(provider).iter().filter(|k| k.name != old).cloned().collect();
        if let Some(problem) = name_problem(&others, &new) {
            self.key_error = Some((provider, problem.into()));
            self.key_rename = Some((provider, old));
            return cx.notify();
        }
        self.update_settings(cx, |s| {
            for k in s.api_keys.iter_mut().filter(|k| k.provider == provider && k.name == old) {
                k.name = new.clone();
            }
        });
        if let Some(k) = self
            .api_keys
            .get_mut(&provider)
            .and_then(|keys| keys.iter_mut().find(|k| k.name == old))
        {
            k.name = new.clone();
        }
        let (from, to) = ((provider, old), (provider, new));
        if let Some(f) = self.key_failures.remove(&from) {
            self.key_failures.insert(to.clone(), f);
        }
        if let Some(u) = self.key_usage.remove(&from) {
            self.key_usage.insert(to, u);
        }
        self.keys_changed(provider, window, cx);
    }

    /// After the list changed: models, the composer's choices and usage follow the new order.
    fn keys_changed(&mut self, provider: Provider, window: &mut Window, cx: &mut Context<Self>) {
        if provider == Provider::DeepSeek {
            let has_key = !self.keys(provider).is_empty();
            self.probes.insert(Provider::DeepSeek, deepseek_probe(has_key));
            self.sync_selector(cx);
        }
        if provider == Provider::OpenRouter && self.workspace.persistence_enabled {
            self.load_models(window, cx);
        }
        self.refresh_key_usage(provider, cx);
        cx.notify();
    }

    /// Fetches spend and what's left for each of `provider`'s keys.
    pub(super) fn refresh_key_usage(&mut self, provider: Provider, cx: &mut Context<Self>) {
        self.show_active_key_usage(provider);
        // an app started without background services (tests) stays off the network
        if !self.workspace.persistence_enabled {
            return;
        }
        for key in self.keys(provider).to_vec() {
            let bg = cx.background_executor().clone();
            cx.spawn(async move |this, cx| {
                let secret = key.secret;
                let Some(usage) = bg.spawn(async move { fetch_key_usage(provider, &secret) }).await
                else {
                    return;
                };
                let _ = this.update(cx, |this, cx| {
                    let id = (provider, key.name);
                    let recovered = usage.available == Some(true)
                        && this
                            .key_failures
                            .get(&id)
                            .is_some_and(|(f, _)| *f == KeyFailure::OutOfCredit);
                    if recovered {
                        this.key_failures.remove(&id);
                    }
                    this.key_usage.insert(id, usage);
                    this.show_active_key_usage(provider);
                    cx.notify();
                });
            })
            .detach();
        }
    }

    /// The status bar card shows the key a new run would use.
    fn show_active_key_usage(&mut self, provider: Provider) {
        let total = self.keys(provider).len();
        let Some(active) = self.active_key(provider).map(|k| k.name.clone()) else {
            self.provider_plan_usages.remove(&provider);
            return;
        };
        let Some(usage) = self.key_usage.get(&(provider, active.clone())) else { return };
        let place = self.keys(provider).iter().position(|k| k.name == active).unwrap_or(0) + 1;
        let title = if total > 1 { format!("{active} · key {place} of {total}") } else { active };
        let card = usage.plan_usage(title);
        self.store_plan_usage(provider, card);
    }

    /// The add, rename or remove problem for `provider`'s section.
    pub(crate) fn key_error_for(&self, provider: Provider) -> Option<SharedString> {
        self.key_error.as_ref().filter(|(p, _)| *p == provider).map(|(_, e)| e.clone())
    }
}

#[cfg(test)]
#[path = "../../tests/unit/app/api_keys.rs"]
mod tests;
