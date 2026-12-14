//! Secrets in the system keychain. On macOS they go through Apple's `security` tool, which
//! the items it saves trust: Aether isn't signed with an Apple certificate, so macOS takes
//! each build for a new app and would ask for the password once per item after every
//! install. As with gh and Claude Code, any program running as the user can read them too.

use std::io;

/// The secret saved for `service` and `account`; an empty `account` matches any.
pub fn get(service: &str, account: &str) -> Option<String> {
    #[cfg(target_os = "macos")]
    {
        let mut cmd = security();
        cmd.args(["find-generic-password", "-s", service, "-w"]);
        if !account.is_empty() {
            cmd.args(["-a", account]);
        }
        let out = cmd.output().ok()?;
        let secret = String::from_utf8_lossy(&out.stdout);
        out.status.success().then(|| secret.trim_end_matches('\n').to_string())
    }
    #[cfg(not(target_os = "macos"))]
    keyring::Entry::new(service, account).and_then(|e| e.get_password()).ok()
}

/// Saves `secret`, replacing any saved before. `service` and `account` must be plain words.
pub fn set(service: &str, account: &str, secret: &str) -> io::Result<()> {
    #[cfg(target_os = "macos")]
    {
        use std::io::Write;
        // through stdin and in hex: never in the process list, and nothing to quote
        let hex: String = secret.bytes().map(|b| format!("{b:02x}")).collect();
        let mut child = security()
            .arg("-i")
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()?;
        if let Some(mut stdin) = child.stdin.take() {
            writeln!(stdin, "add-generic-password -U -s {service} -a {account} -X {hex}")?;
        }
        child.wait()?;
        // `security -i` reports a failed command only on stderr
        match get(service, account) {
            Some(saved) if saved == secret => Ok(()),
            _ => Err(io::Error::other("the keychain didn't keep it")),
        }
    }
    #[cfg(not(target_os = "macos"))]
    keyring::Entry::new(service, account)
        .and_then(|e| e.set_password(secret))
        .map_err(|e| io::Error::other(e.to_string()))
}

/// Deletes the secret; one that isn't there is already gone.
pub fn delete(service: &str, account: &str) -> io::Result<()> {
    #[cfg(target_os = "macos")]
    {
        let out =
            security().args(["delete-generic-password", "-s", service, "-a", account]).output()?;
        // 44: no such item
        match out.status.code() {
            Some(0 | 44) => Ok(()),
            _ => Err(io::Error::other(String::from_utf8_lossy(&out.stderr).trim().to_string())),
        }
    }
    #[cfg(not(target_os = "macos"))]
    match keyring::Entry::new(service, account).and_then(|e| e.delete_credential()) {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(e) => Err(io::Error::other(e.to_string())),
    }
}

#[cfg(target_os = "macos")]
fn security() -> std::process::Command {
    let mut cmd = std::process::Command::new("/usr/bin/security");
    cmd.stdin(std::process::Stdio::null());
    cmd
}

#[cfg(test)]
#[path = "../tests/unit/keychain.rs"]
mod tests;
