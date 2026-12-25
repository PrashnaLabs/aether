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

use crate::hunk::run_stdin;
use crate::{LS_FILES_CAP, Output, STDOUT_CAP, git_error, run_with, safe_path};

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

/// A path in the temp folder nothing else uses.
fn temp_path(what: &str) -> PathBuf {
    static N: AtomicU64 = AtomicU64::new(0);
    let n = N.fetch_add(1, Ordering::Relaxed);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.subsec_nanos());
    std::env::temp_dir().join(format!("aether-{what}-{}-{n}-{nanos}", std::process::id()))
}

/// A temp index file, removed with its lock when dropped.
struct TempIndex(PathBuf);

impl TempIndex {
    fn new() -> Self {
        Self(temp_path("index"))
    }

    /// A copy of the index at `real`, with its time: git compares that to each file's
    /// to tell which ones may have changed within the second the index was written.
    fn copy(real: &Path) -> std::io::Result<Self> {
        let index = Self::new();
        std::fs::copy(real, &index.0)?;
        let written = std::fs::metadata(real)?.modified()?;
        std::fs::File::options().append(true).open(&index.0)?.set_modified(written)?;
        Ok(index)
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

/// A temp folder, removed with what's in it when dropped.
struct TempFolder(PathBuf);

impl TempFolder {
    fn new() -> std::io::Result<Self> {
        let path = temp_path("rules");
        std::fs::create_dir(&path)?;
        Ok(Self(path))
    }
}

impl Drop for TempFolder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn git_in(
    top: &Path,
    args: &[&str],
    index: Option<&TempIndex>,
    timeout: Duration,
) -> Result<Output, String> {
    git_capped(top, args, index, timeout, STDOUT_CAP)
}

fn git_capped(
    top: &Path,
    args: &[&str],
    index: Option<&TempIndex>,
    timeout: Duration,
    cap: u64,
) -> Result<Output, String> {
    let env = index.map(TempIndex::env);
    let envs: Vec<(&str, &str)> =
        env.as_deref().map(|path| ("GIT_INDEX_FILE", path)).into_iter().collect();
    let args: Vec<&OsStr> = args.iter().map(OsStr::new).collect();
    run_with(top, &args, timeout, &AtomicBool::new(false), &envs, cap)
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
    write_tree(top, &work_tree_index(top)?)
}

/// [`snapshot_at`], also with the files of `before` that are on disk but ignored by now.
fn snapshot_since(top: &Path, before: &str) -> Result<String, String> {
    let index = work_tree_index(top)?;
    let tree = write_tree(top, &index)?;
    let gone = changed_as(top, before, &tree, "D")?;
    let ignored: Vec<&str> =
        gone.iter().map(String::as_str).filter(|path| on_disk(top, path)).collect();
    if ignored.is_empty() {
        return Ok(tree);
    }
    for chunk in ignored.chunks(CHUNK) {
        // unlike `add`, this takes ignored files too
        let mut args = vec!["update-index", "--add", "--replace", "--"];
        args.extend(chunk);
        ok(git_in(top, &args, Some(&index), SNAPSHOT)?)?;
    }
    write_tree(top, &index)
}

/// A throwaway index of the work tree as it is now.
fn work_tree_index(top: &Path) -> Result<TempIndex, String> {
    let real = ok(git_in(top, &["rev-parse", "--git-path", "index"], None, SNAPSHOT)?)?;
    let real = top.join(real.trim());
    // starting from the real index lets git skip hashing files whose stat didn't change
    let index = if real.is_file() {
        TempIndex::copy(&real).map_err(|e| format!("Couldn't copy the index: {e}"))?
    } else {
        TempIndex::new()
    };
    ok(git_in(top, &["add", "-A", "--ignore-errors"], Some(&index), SNAPSHOT)?)?;
    Ok(index)
}

fn write_tree(top: &Path, index: &TempIndex) -> Result<String, String> {
    let tree = ok(git_in(top, &["write-tree"], Some(index), SNAPSHOT)?)?;
    let tree = tree.trim();
    if tree.len() < 40 || !tree.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(format!("Git wrote an unexpected tree id: {tree}"));
    }
    Ok(tree.to_string())
}

/// Whether `path` is a file or link in the work tree, reached through real folders only.
fn on_disk(top: &Path, path: &str) -> bool {
    let mut at = top.to_path_buf();
    let mut parts = Path::new(path).components().peekable();
    while let Some(part) = parts.next() {
        at.push(part);
        let Ok(meta) = std::fs::symlink_metadata(&at) else { return false };
        match parts.peek() {
            Some(_) if !meta.is_dir() => return false,
            Some(_) => {}
            None => return !meta.is_dir(),
        }
    }
    false
}

/// The ones among `paths` that the `.gitignore` files in `tree` ignore.
fn ignored_in(top: &Path, tree: &str, paths: &[String]) -> Result<HashSet<String>, String> {
    if paths.is_empty() {
        return Ok(HashSet::new());
    }
    let index = TempIndex::new();
    ok(git_in(top, &["read-tree", tree], Some(&index), SNAPSHOT)?)?;
    let args = ["ls-files", "-z", "--", ":(glob)**/.gitignore"];
    let rules = names(&ok(git_in(top, &args, Some(&index), SNAPSHOT)?)?);
    if rules.is_empty() {
        return Ok(HashSet::new());
    }
    // check-ignore reads the rules from a work tree, so give it one with only them
    let folder = TempFolder::new().map_err(|e| format!("Couldn't make a temp folder: {e}"))?;
    let prefix = format!("--prefix={}/", folder.0.display());
    for chunk in rules.chunks(CHUNK) {
        let mut args = vec!["checkout-index", &prefix, "--"];
        args.extend(chunk.iter().map(String::as_str));
        ok(git_in(top, &args, Some(&index), SNAPSHOT)?)?;
    }
    let git_dir = ok(git_in(top, &["rev-parse", "--absolute-git-dir"], None, SNAPSHOT)?)?;
    let git_dir = format!("--git-dir={}", git_dir.trim());
    let work_tree = format!("--work-tree={}", folder.0.display());
    let args = [&git_dir, &work_tree, "check-ignore", "--no-index", "-z", "--stdin"];
    let out = run_stdin(&folder.0, &args, paths.join("\0").into_bytes())?;
    // it exits 1 when nothing is ignored
    if !out.ok && !out.stderr.is_empty() {
        return Err(git_error(&out));
    }
    Ok(names(&out.stdout).into_iter().collect())
}

fn names(out: &str) -> Vec<String> {
    out.split('\0').filter(|p| !p.is_empty()).map(str::to_owned).collect()
}

fn changed(top: &Path, from: &str, to: &str) -> Result<Vec<String>, String> {
    changed_as(top, from, to, "")
}

/// Paths that differ from one tree to another, only those with a status in `kinds` when given.
fn changed_as(top: &Path, from: &str, to: &str, kinds: &str) -> Result<Vec<String>, String> {
    let filter = format!("--diff-filter={kinds}");
    let mut args = vec!["diff", "--name-only", "-z", "--no-renames", "--no-ext-diff"];
    if !kinds.is_empty() {
        args.push(&filter);
    }
    args.extend([from, to]);
    let out = ok(git_capped(top, &args, None, SNAPSHOT, LS_FILES_CAP)?)?;
    // a cut list would leave out files the user changed, and undo would overwrite them
    if out.len() as u64 >= LS_FILES_CAP {
        return Err("Too many files changed to compare them.".into());
    }
    Ok(names(&out))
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
/// the turn added are deleted, but not ones that were ignored before it: they
/// may only show up now because the turn edited a `.gitignore`. The real index
/// is not touched. Blocking.
pub fn undo(cwd: &Path, before: &str, after: &str) -> Result<Undone, String> {
    let top = top(cwd)?;
    let now = snapshot_since(&top, before)?;
    let mut turn = changed(&top, before, after)?;
    if turn.iter().any(|p| p == ".gitignore" || p.ends_with("/.gitignore")) {
        let ignored = ignored_in(&top, before, &changed_as(&top, before, after, "A")?)?;
        turn.retain(|p| !ignored.contains(p));
    }
    // a file that only became ignored is still as it was
    let differs: HashSet<String> = changed(&top, before, &now)?.into_iter().collect();
    turn.retain(|p| differs.contains(p));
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
