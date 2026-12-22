//! Keeps the shell commands of an agent that Aether itself runs to the chat's folder, with
//! `sandbox-exec` on macOS and bubblewrap on Linux. It stops accidents, not an attacker:
//! commands can still read what the user can.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;

use aether_core::{CommandSandbox, SANDBOX_ENV};

/// The sandbox the launch asks for.
pub(crate) fn asked(env: &[(String, String)]) -> CommandSandbox {
    let value = env.iter().find(|(k, _)| k == SANDBOX_ENV).map(|(_, v)| v.as_str());
    match value {
        None => CommandSandbox::Off,
        Some(v) if v == CommandSandbox::Folder.key() => CommandSandbox::Folder,
        Some(_) => CommandSandbox::Offline,
    }
}

pub(crate) struct Sandbox {
    offline: bool,
    /// Folders commands may write in.
    writable: Vec<PathBuf>,
    /// Paths in those that stay as they are: git would run what's in them outside the sandbox.
    kept: Vec<PathBuf>,
}

impl Sandbox {
    /// Worked out before any command ran, so none can point it at another folder.
    pub(crate) fn new(env: &[(String, String)], cwd: &Path) -> Option<Self> {
        let asked = asked(env);
        if asked == CommandSandbox::Off {
            return None;
        }
        // both take real paths only
        let real = |p: &Path| aether_core::canonicalize(p).ok();
        let folders = [cwd.to_path_buf(), std::env::temp_dir(), "/tmp".into()];
        let mut writable: Vec<PathBuf> = folders.iter().filter_map(|p| real(p)).collect();
        let mut kept = Vec::new();
        if let Some((own, shared)) = git_dirs(cwd) {
            kept.extend([shared.join("hooks"), shared.join("config")]);
            if own != shared {
                // a linked worktree: these two say where its repository is
                kept.push(own.join("commondir"));
                kept.extend(writable.first().map(|cwd| cwd.join(".git")).filter(|p| p.is_file()));
            }
            writable.push(shared);
        }
        Some(Self { offline: asked == CommandSandbox::Offline, writable, kept })
    }

    /// `/bin/sh` inside the sandbox; the caller adds the shell's arguments.
    pub(crate) fn shell(&self) -> Result<Command, String> {
        let (program, args) = if cfg!(target_os = "macos") {
            (PathBuf::from("/usr/bin/sandbox-exec"), self.seatbelt())
        } else if cfg!(target_os = "linux") {
            let bwrap = aether_core::find_binary("bwrap", "")
                .ok_or("The command sandbox needs bubblewrap (bwrap). Install it, or turn the sandbox off in Settings.")?;
            (bwrap, self.bubblewrap())
        } else {
            return Err("The command sandbox doesn't work on this system. Turn it off in Settings to run commands.".into());
        };
        let mut cmd = aether_core::command(program);
        cmd.args(args).arg("/bin/sh");
        Ok(cmd)
    }

    /// `sandbox-exec` arguments. The last rule that matches wins.
    fn seatbelt(&self) -> Vec<OsString> {
        // another app or a launchd job would run outside the sandbox
        let mut profile = String::from(
            "(version 1)(allow default)(deny appleevent-send)(deny lsopen)(deny job-creation)\
             (deny file-write*)(allow file-write* (subpath \"/dev\"))",
        );
        if self.offline {
            profile += "(deny network*)";
        }
        let mut args = Vec::new();
        let mut define = |name: String, path: &Path| {
            let mut value = OsString::from(format!("{name}="));
            value.push(path);
            args.extend([OsString::from("-D"), value]);
        };
        for (i, path) in self.writable.iter().enumerate() {
            define(format!("W{i}"), path);
            profile += &format!("(allow file-write* (subpath (param \"W{i}\")))");
        }
        // a renamed .git would leave room for one with hooks
        for i in 0..self.writable.len() {
            profile += &format!("(deny file-write-unlink (literal (param \"W{i}\")))");
        }
        for (i, path) in self.kept.iter().enumerate() {
            define(format!("K{i}"), path);
            profile += &format!("(deny file-write* (subpath (param \"K{i}\")))");
        }
        args.extend([OsString::from("-p"), profile.into()]);
        args
    }

    /// `bwrap` arguments. Later mounts go over earlier ones.
    fn bubblewrap(&self) -> Vec<OsString> {
        let mut args: Vec<OsString> =
            ["--die-with-parent", "--new-session", "--unshare-pid", "--ro-bind", "/", "/"]
                .into_iter()
                .chain(["--dev", "/dev", "--proc", "/proc"])
                .map(Into::into)
                .collect();
        if self.offline {
            args.push("--unshare-net".into());
        }
        let binds = self.writable.iter().map(|p| ("--bind", p));
        for (how, path) in binds.chain(self.kept.iter().map(|p| ("--ro-bind-try", p))) {
            args.extend([OsString::from(how), path.into(), path.into()]);
        }
        args
    }
}

/// `cwd`'s own git folder and the one its worktrees share.
fn git_dirs(cwd: &Path) -> Option<(PathBuf, PathBuf)> {
    let out = aether_core::command("git")
        .args(["rev-parse", "--path-format=absolute", "--git-dir", "--git-common-dir"])
        .current_dir(cwd)
        .env("PATH", aether_core::repaired_path())
        .output()
        .ok()
        .filter(|out| out.status.success())?;
    let text = String::from_utf8(out.stdout).ok()?;
    let mut dirs = text.lines().map(|line| aether_core::canonicalize(Path::new(line)).ok());
    Some((dirs.next()??, dirs.next()??))
}

#[cfg(test)]
#[path = "../tests/unit/sandbox.rs"]
mod tests;
