//! Several Google accounts for agy, which signs in through a file in the home folder and,
//! on macOS, a keychain copy it reads first. Each account keeps its own copy of the file in
//! `<root>/<email>`, a folder agy can also run in as `HOME` to sign in or read the account's
//! quota: there agy can't reach the keychain and keeps to the file. New runs use the account
//! whose copy is put in place of agy's own, with the keychain copy removed; the login it
//! replaces is saved to its own folder first.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;

use aether_core::{config_dir, find_binary, repaired_path};

/// Where each account's folder lives.
pub fn accounts_root() -> Option<PathBuf> {
    Some(config_dir()?.join("accounts/antigravity"))
}

/// agy's login files, in the order it reads them. A sign-in in a fresh home writes the
/// second, which agy also takes under the first name.
const LOGIN_FILES: [&str; 2] = ["antigravity-oauth-token", "antigravity-oauth-token-unified"];

/// agy's login file under `home`, the one Aether writes.
pub fn token_file(home: &Path) -> PathBuf {
    home.join(".gemini/antigravity-cli").join(LOGIN_FILES[0])
}

/// The login agy finds under `home`.
fn read_login(home: &Path) -> Option<Vec<u8>> {
    let dir = home.join(".gemini/antigravity-cli");
    LOGIN_FILES.iter().find_map(|f| fs::read(dir.join(f)).ok().filter(|t| email_of(t).is_some()))
}

/// Puts `token` in every login file agy may read under `home`.
fn write_login(home: &Path, token: &[u8]) -> io::Result<()> {
    let dir = home.join(".gemini/antigravity-cli");
    for (i, name) in LOGIN_FILES.iter().enumerate() {
        let path = dir.join(name);
        if i == 0 || path.exists() {
            write_private(&path, token)?;
        }
    }
    Ok(())
}

/// The Google account agy is signed in to under `home`.
pub fn token_email(home: &Path) -> Option<String> {
    email_of(&read_login(home)?)
}

/// The login's email, when it can name a folder.
fn email_of(token: &[u8]) -> Option<String> {
    let v: Value = serde_json::from_slice(token).ok()?;
    let email = v["id_token_email"].as_str()?.trim();
    let safe = email.contains('@')
        && !email.starts_with('.')
        && !email.contains(['/', '\\', '\0'])
        && !email.contains("..");
    safe.then(|| email.to_string())
}

/// Copies agy's current login into `<root>/<email>`, returning the email.
pub fn save_current(home: &Path, root: &Path) -> io::Result<Option<String>> {
    let Some(token) = read_login(home) else { return Ok(None) };
    let Some(email) = email_of(&token) else { return Ok(None) };
    write_private(&token_file(&root.join(&email)), &token)?;
    Ok(Some(email))
}

/// Makes the login in `account` (a `<root>/<email>` folder) agy's for new runs, and returns
/// its email. agy's copy of the same account wins, since agy refreshes it in place; a
/// different account's login is saved beside `account` under its own email, never lost.
pub fn activate(home: &Path, account: &Path) -> io::Result<String> {
    let wanted = read_login(account)
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no login in account folder"))?;
    let email = email_of(&wanted).unwrap_or_default();
    let current = read_login(home);
    match current.as_deref().map(|c| (c, email_of(c))) {
        Some((c, Some(e))) if e == email => {
            if c != wanted {
                write_private(&token_file(account), c)?;
            }
            return Ok(email);
        }
        Some((_, Some(_))) => {
            let root = account.parent().unwrap_or(account);
            save_current(home, root)?;
        }
        _ => {}
    }
    write_login(home, &wanted)?;
    Ok(email)
}

/// Removes agy's keychain copy of its login, which agy reads before the file, so it signs
/// in from the file; agy saves a new copy for the account it then runs as.
// ponytail: macOS only, as checked with agy 1.5.30; Linux and Windows keyrings untouched
pub fn forget_keychain_login() {
    #[cfg(target_os = "macos")]
    let _ = Command::new("/usr/bin/security")
        .args(["delete-generic-password", "-s", "gemini", "-a", "antigravity"])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
}

/// `agy login` signing in under `home`; agy opens the browser and prints the URL too.
pub fn login_command(binary: &str, home: &Path) -> io::Result<Command> {
    let bin = find_binary("agy", binary)
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "agy is not installed"))?;
    let mut cmd = aether_core::command(bin);
    cmd.arg("login").env("PATH", repaired_path()).env("HOME", home);
    Ok(cmd)
}

/// The sign-in link in a line of `agy login` output.
pub fn login_url(line: &str) -> Option<&str> {
    let line = line.trim();
    line.starts_with("https://").then_some(line)
}

// ponytail: agy doesn't document its errors; this matches the wording it classes as quota
// itself (RESOURCE_EXHAUSTED, "quota") and leaves model capacity, which agy retries, alone
pub fn out_of_quota(error: &str) -> bool {
    let e = error.to_lowercase();
    (e.contains("quota") || e.contains("resource_exhausted") || e.contains("resource exhausted"))
        && !e.contains("capacity")
}

/// Writes `bytes` owner-only, all at once: agy may read the file at any moment.
fn write_private(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let dir = path.parent().unwrap_or(Path::new("."));
    aether_core::create_private_dir(dir)?;
    let tmp = dir.join(format!(".aether-{}.tmp", std::process::id()));
    {
        let mut open = fs::OpenOptions::new();
        open.write(true).create(true).truncate(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut open, 0o600);
        io::Write::write_all(&mut open.open(&tmp)?, bytes)?;
    }
    fs::rename(&tmp, path)
}

#[cfg(test)]
#[path = "../tests/unit/agy_accounts.rs"]
mod tests;
