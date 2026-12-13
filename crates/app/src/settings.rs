use std::path::PathBuf;
use std::{env, fs};

use aether_core::{ApiKey, Provider, Settings, create_private_dir};

const SERVICE: &str = "aether";

/// Name a key from the environment variable goes by.
pub const ENV_KEY_NAME: &str = "Environment";

/// An API key ready to send with, in the order it's tried.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LoadedKey {
    pub name: String,
    pub secret: String,
    /// Keychain account; `None` for the environment's key, which Settings can't change.
    pub keychain: Option<String>,
}

fn path() -> Option<PathBuf> {
    aether_core::config_dir().map(|dir| dir.join("settings.json"))
}

pub fn load() -> Settings {
    let mut settings = load_saved();
    let home = env::var_os("CODEX_HOME")
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".codex")));
    if let Some(home) = home {
        let before = settings.model_windows.len();
        seed_model_windows(&mut settings, &home.join("models_cache.json"));
        if settings.model_windows.len() != before {
            save(&settings);
        }
    }
    settings
}

fn seed_model_windows(settings: &mut Settings, path: &std::path::Path) {
    #[derive(serde::Deserialize)]
    struct Cache {
        models: Vec<Model>,
    }
    #[derive(serde::Deserialize)]
    struct Model {
        slug: String,
        context_window: u64,
    }
    let Some(cache) =
        fs::read(path).ok().and_then(|bytes| serde_json::from_slice::<Cache>(&bytes).ok())
    else {
        return;
    };
    for model in cache.models {
        settings.model_windows.entry(model.slug).or_insert(model.context_window);
    }
}

fn load_saved() -> Settings {
    let Some(path) = path() else {
        return Settings::default();
    };
    match fs::read_to_string(&path) {
        Ok(json) => serde_json::from_str(&json).unwrap_or_else(|e| {
            eprintln!("ignoring unreadable {}: {e}", path.display());
            Settings::default()
        }),
        Err(_) => Settings {
            model: env::var("OPENROUTER_MODEL").unwrap_or_else(|_| Settings::default().model),
            ..Settings::default()
        },
    }
}

pub fn save(settings: &Settings) {
    if cfg!(test) {
        return;
    }
    let Some(path) = path() else { return };
    let tmp = path.with_extension("json.tmp");
    let result =
        serde_json::to_vec_pretty(settings).map_err(std::io::Error::other).and_then(|bytes| {
            path.parent().map_or(Ok(()), create_private_dir)?;
            let mut opts = fs::OpenOptions::new();
            opts.write(true).create(true).truncate(true);
            #[cfg(unix)]
            std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o600);
            opts.open(&tmp).and_then(|mut f| std::io::Write::write_all(&mut f, &bytes))?;
            fs::rename(&tmp, &path)
        });
    if let Err(e) = result {
        eprintln!("couldn't save {}: {e}", path.display());
    }
}

/// Keychain account and environment variable holding an API provider's key.
pub fn key_names(provider: Provider) -> (&'static str, &'static str) {
    match provider {
        Provider::DeepSeek => ("deepseek-api-key", "DEEPSEEK_API_KEY"),
        _ => ("openrouter-api-key", "OPENROUTER_API_KEY"),
    }
}

fn read_key(account: &str) -> Option<String> {
    let key = keyring::Entry::new(SERVICE, account).and_then(|entry| entry.get_password()).ok()?;
    Some(key.trim().to_string()).filter(|key| !key.is_empty())
}

/// Lists the key saved before there could be several, so it keeps working.
/// True when `settings` changed.
pub fn adopt_legacy_key(settings: &mut Settings, provider: Provider) -> bool {
    let account = key_names(provider).0;
    if settings.api_keys.iter().any(|k| k.provider == provider) || read_key(account).is_none() {
        return false;
    }
    settings.api_keys.push(ApiKey { provider, name: "Default".into(), keychain: account.into() });
    true
}

/// `provider`'s keys in the order they're tried: the saved ones the keychain still
/// holds, then the environment's.
pub fn load_keys(settings: &Settings, provider: Provider) -> Vec<LoadedKey> {
    let saved = settings.api_keys.iter().filter(|k| k.provider == provider).filter_map(|k| {
        Some(LoadedKey {
            name: k.name.clone(),
            secret: read_key(&k.keychain)?,
            keychain: Some(k.keychain.clone()),
        })
    });
    let mut keys: Vec<LoadedKey> = saved.collect();
    let env = env::var(key_names(provider).1).ok().map(|k| k.trim().to_string());
    if let Some(secret) = env.filter(|k| !k.is_empty())
        && !keys.iter().any(|k| k.secret == secret)
    {
        keys.push(LoadedKey { name: ENV_KEY_NAME.into(), secret, keychain: None });
    }
    keys
}

/// A keychain account no listed key uses yet.
pub fn new_account(provider: Provider, taken: &[ApiKey], now_ms: i64) -> String {
    (now_ms..)
        .map(|n| format!("{}-{n}", key_names(provider).0))
        .find(|account| taken.iter().all(|k| k.keychain != *account))
        .unwrap_or_default()
}

pub fn store_key(account: &str, key: &str) -> keyring::Result<()> {
    keyring::Entry::new(SERVICE, account)?.set_password(key)
}

pub fn delete_key(account: &str) -> keyring::Result<()> {
    match keyring::Entry::new(SERVICE, account)?.delete_credential() {
        Err(keyring::Error::NoEntry) => Ok(()),
        done => done,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codex_cache_seeds_missing_windows() {
        let path = env::temp_dir().join(format!(
            "aether-model-windows-{}.json",
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
        ));
        let mut settings = Settings::default();
        settings.model_windows.insert("learned".into(), 123);
        seed_model_windows(&mut settings, &path);
        fs::write(&path, r#"{"models":[{"slug":"learned","context_window":999},{"slug":"fresh","context_window":272000}]}"#).unwrap();
        seed_model_windows(&mut settings, &path);
        assert_eq!(settings.model_windows.get("learned"), Some(&123));
        assert_eq!(settings.model_windows.get("fresh"), Some(&272_000));
        fs::write(&path, "invalid").unwrap();
        seed_model_windows(&mut settings, &path);
        assert_eq!(settings.model_windows.len(), 2);
        fs::remove_file(path).unwrap();
    }
}
