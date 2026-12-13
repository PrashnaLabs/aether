//! Snapshots of a work tree as git tree objects, and putting files back from one.
//! Everything goes through a throwaway index, so the real index, HEAD and refs
//! are never touched.
//!
//! ponytail: no refs keep a snapshot alive; git prunes it after its prune expiry
//! (two weeks by default). Keep refs under refs/aether if undo must outlive that.

use std::collections::HashSet;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use crate::{Output, STDOUT_CAP, git_error, run_with, safe_path};

const SNAPSHOT: Duration = Duration::from_secs(20);
/// Paths per command line, well under every platform's argument limit.
const CHUNK: usize = 200;

/// What [`undo`] did: the files put back, the ones left alone because they
/// changed again after the turn, and a snapshot of the tree just before.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Undone {
    pub restored: Vec<String>,
    pub skipped: Vec<String>,
    pub before_undo: String,
}

/// A temp index file, removed with its lock when dropped.
struct TempIndex(PathBuf);

impl TempIndex {
    fn new() -> Self {
        static N: AtomicU64 = AtomicU64::new(0);
        let n = N.fetch_add(1, Ordering::Relaxed);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.subsec_nanos());
        Self(std::env::temp_dir().join(format!("aether-index-{}-{n}-{nanos}", std::process::id())))
    }

    fn env(&self) -> String {
        self.0.display().to_string()
    }
}

impl Drop for TempIndex {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
        let _ = std::fs::remove_file(self.0.with_extension("lock"));
    }
}

fn git_in(
    top: &Path,
    args: &[&str],
    index: Option<&TempIndex>,
    timeout: Duration,
) -> Result<Output, String> {
    let env = index.map(TempIndex::env);
    let envs: Vec<(&str, &str)> =
        env.as_deref().map(|path| ("GIT_INDEX_FILE", path)).into_iter().collect();
    let args: Vec<&OsStr> = args.iter().map(OsStr::new).collect();
    run_with(top, &args, timeout, &AtomicBool::new(false), &envs, STDOUT_CAP)
}

fn ok(out: Output) -> Result<String, String> {
    if out.ok { Ok(out.stdout) } else { Err(git_error(&out)) }
}

/// The work tree's top folder.
pub fn top(cwd: &Path) -> Result<PathBuf, String> {
    let out = ok(git_in(cwd, &["rev-parse", "--show-toplevel"], None, SNAPSHOT)?)?;
    Ok(PathBuf::from(out.trim()))
}

/// The tree id of every file in `cwd`'s work tree that git would add: tracked
/// files as they are on disk plus untracked ones not ignored. Blocking.
pub fn snapshot(cwd: &Path) -> Result<String, String> {
    let top = top(cwd)?;
    snapshot_at(&top)
}

fn snapshot_at(top: &Path) -> Result<String, String> {
    let index = TempIndex::new();
    let real = ok(git_in(top, &["rev-parse", "--git-path", "index"], None, SNAPSHOT)?)?;
    let real = top.join(real.trim());
    // starting from the real index lets git skip hashing files whose stat didn't change
    if real.is_file() {
        std::fs::copy(&real, &index.0).map_err(|e| format!("Couldn't copy the index: {e}"))?;
    }
    ok(git_in(top, &["add", "-A", "--ignore-errors"], Some(&index), SNAPSHOT)?)?;
    let tree = ok(git_in(top, &["write-tree"], Some(&index), SNAPSHOT)?)?;
    let tree = tree.trim();
    if tree.len() < 40 || !tree.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(format!("Git wrote an unexpected tree id: {tree}"));
    }
    Ok(tree.to_string())
}

fn names(out: &str) -> Vec<String> {
    out.split('\0').filter(|p| !p.is_empty()).map(str::to_owned).collect()
}

fn changed(top: &Path, from: &str, to: &str) -> Result<Vec<String>, String> {
    let args = ["diff", "--name-only", "-z", "--no-renames", "--no-ext-diff", from, to];
    Ok(names(&ok(git_in(top, &args, None, SNAPSHOT)?)?))
}

/// Paths, from the top of the work tree, that differ between two snapshots.
pub fn turn_paths(cwd: &Path, before: &str, after: &str) -> Result<Vec<String>, String> {
    changed(&top(cwd)?, before, after)
}

/// The patch from one snapshot to another, cut at [`STDOUT_CAP`].
pub fn tree_diff(cwd: &Path, before: &str, after: &str) -> Result<String, String> {
    let top = top(cwd)?;
    let args = [
        "-c",
        "diff.noprefix=false",
        "diff",
        "--no-color",
        "--no-ext-diff",
        "--no-textconv",
        "--no-renames",
        before,
        after,
    ];
    ok(git_in(&top, &args, None, SNAPSHOT)?)
}

/// Puts back the files a turn changed, from `before`, unless they changed
/// again after the turn ended (`after`); those are left as they are. Files
/// the turn added are deleted. The real index is not touched. Blocking.
pub fn undo(cwd: &Path, before: &str, after: &str) -> Result<Undone, String> {
    let top = top(cwd)?;
    let now = snapshot_at(&top)?;
    let turn = changed(&top, before, after)?;
    let since: HashSet<String> = changed(&top, after, &now)?.into_iter().collect();
    let (mut skipped, restore): (Vec<String>, Vec<String>) =
        turn.into_iter().partition(|p| since.contains(p));
    for path in &restore {
        safe_path(path)?;
    }
    let index = TempIndex::new();
    ok(git_in(&top, &["read-tree", before], Some(&index), SNAPSHOT)?)?;
    let mut kept = HashSet::new();
    for chunk in restore.chunks(CHUNK) {
        let mut args = vec!["--literal-pathspecs", "ls-files", "-z", "--"];
        args.extend(chunk.iter().map(String::as_str));
        kept.extend(names(&ok(git_in(&top, &args, Some(&index), SNAPSHOT)?)?));
    }
    let back: Vec<&str> =
        restore.iter().filter(|p| kept.contains(*p)).map(String::as_str).collect();
    for chunk in back.chunks(CHUNK) {
        let mut args = vec!["checkout-index", "-f", "--"];
        args.extend(chunk);
        ok(git_in(&top, &args, Some(&index), SNAPSHOT)?)?;
    }
    for path in restore.iter().filter(|p| !kept.contains(*p)) {
        let file = top.join(path);
        // a gitlink or folder is left alone; only what the turn wrote as a file goes
        let is_file = std::fs::symlink_metadata(&file).is_ok_and(|m| !m.is_dir());
        if is_file && let Err(e) = std::fs::remove_file(&file) {
            return Err(format!("Couldn't delete {path}: {e}"));
        }
    }
    skipped.sort();
    Ok(Undone { restored: restore, skipped, before_undo: now })
}

#[cfg(test)]
#[path = "../tests/unit/checkpoint.rs"]
mod tests;
