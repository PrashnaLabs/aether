use std::path::{Path, PathBuf};

use super::*;
use crate::{QUICK, run_args};

fn git(top: &Path, args: &[&str]) -> String {
    let out = run_args(top, args, QUICK).unwrap();
    assert!(out.ok, "git {args:?}: {}", out.stderr);
    out.stdout
}

fn repo(name: &str) -> PathBuf {
    let top = std::env::temp_dir().join(format!("aether-ckpt-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&top);
    std::fs::create_dir_all(top.join("src")).unwrap();
    git(&top, &["init", "-q", "-b", "main"]);
    for (key, value) in [
        ("user.name", "a"),
        ("user.email", "a@b"),
        ("core.hooksPath", "/dev/null"),
        ("commit.gpgsign", "false"),
        ("core.autocrlf", "false"),
    ] {
        git(&top, &["config", key, value]);
    }
    for (path, text) in [("a.txt", "a1\n"), ("c.txt", "c1\n"), ("src/e.rs", "e1\n")] {
        std::fs::write(top.join(path), text).unwrap();
    }
    std::fs::write(top.join(".gitignore"), "target/\n").unwrap();
    git(&top, &["add", "."]);
    git(&top, &["commit", "-q", "-m", "one"]);
    top.canonicalize().unwrap()
}

fn read(top: &Path, path: &str) -> Option<String> {
    std::fs::read_to_string(top.join(path)).ok()
}

#[test]
fn a_snapshot_leaves_the_index_alone_and_sees_untracked_files() {
    let top = repo("snap");
    std::fs::write(top.join("new.txt"), "n\n").unwrap();
    std::fs::create_dir_all(top.join("target")).unwrap();
    std::fs::write(top.join("target/out"), "ignored\n").unwrap();
    let status = git(&top, &["status", "--porcelain"]);
    let tree = snapshot(&top.join("src")).unwrap();
    assert_eq!(git(&top, &["status", "--porcelain"]), status);
    let listed = git(&top, &["ls-tree", "-r", "--name-only", &tree]);
    assert!(listed.lines().any(|l| l == "new.txt"), "{listed}");
    assert!(!listed.contains("target/"), "{listed}");
    // the same files give the same tree
    assert_eq!(snapshot(&top).unwrap(), tree);
    let _ = std::fs::remove_dir_all(&top);
}

#[test]
fn undo_puts_back_the_turns_files_and_skips_ones_changed_since() {
    let top = repo("undo");
    let before = snapshot(&top).unwrap();
    // the turn: edits a and e, adds b, deletes c
    std::fs::write(top.join("a.txt"), "a2\n").unwrap();
    std::fs::write(top.join("src/e.rs"), "e2\n").unwrap();
    std::fs::write(top.join("src/b.rs"), "b\n").unwrap();
    std::fs::remove_file(top.join("c.txt")).unwrap();
    let after = snapshot(&top).unwrap();
    let mut paths = turn_paths(&top, &before, &after).unwrap();
    paths.sort();
    assert_eq!(paths, ["a.txt", "c.txt", "src/b.rs", "src/e.rs"]);
    // after the turn the user edits e again and touches an unrelated file
    std::fs::write(top.join("src/e.rs"), "e3\n").unwrap();
    std::fs::write(top.join("other.txt"), "mine\n").unwrap();
    let status = git(&top, &["diff", "--cached", "--name-only"]);

    let undone = undo(&top, &before, &after).unwrap();

    assert_eq!(undone.skipped, ["src/e.rs"]);
    let mut restored = undone.restored.clone();
    restored.sort();
    assert_eq!(restored, ["a.txt", "c.txt", "src/b.rs"]);
    assert_eq!(read(&top, "a.txt").as_deref(), Some("a1\n"));
    assert_eq!(read(&top, "c.txt").as_deref(), Some("c1\n"));
    assert_eq!(read(&top, "src/b.rs"), None);
    assert_eq!(read(&top, "src/e.rs").as_deref(), Some("e3\n"));
    assert_eq!(read(&top, "other.txt").as_deref(), Some("mine\n"));
    assert_eq!(git(&top, &["diff", "--cached", "--name-only"]), status);
    // the tree just before the undo can bring the turn back
    let back = undo(&top, &after, &undone.before_undo);
    assert!(back.is_ok());
    let _ = std::fs::remove_dir_all(&top);
}

#[test]
fn the_turns_patch_reads_from_before_to_after() {
    let top = repo("diff");
    let before = snapshot(&top).unwrap();
    std::fs::write(top.join("a.txt"), "a2\n").unwrap();
    let after = snapshot(&top).unwrap();
    let patch = tree_diff(&top, &before, &after).unwrap();
    assert!(patch.contains("--- a/a.txt") && patch.contains("+a2"), "{patch}");
    let _ = std::fs::remove_dir_all(&top);
}

#[test]
fn outside_a_repo_there_is_no_snapshot() {
    let dir = std::env::temp_dir().join(format!("aether-ckpt-none-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    assert!(snapshot(&dir).is_err());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn undo_keeps_files_that_a_gitignore_edit_brought_into_view() {
    let top = repo("unignored");
    std::fs::create_dir_all(top.join("app/data")).unwrap();
    std::fs::write(top.join(".gitignore"), "target/\n.env\n").unwrap();
    std::fs::write(top.join("app/.gitignore"), "data/\n").unwrap();
    std::fs::write(top.join(".env"), "KEY=secret\n").unwrap();
    std::fs::write(top.join("app/data/täble \"1\".db"), "rows\n").unwrap();
    let before = snapshot(&top).unwrap();
    // the turn: tidies both ignore files and adds a file of its own
    std::fs::write(top.join(".gitignore"), "target/\n").unwrap();
    std::fs::remove_file(top.join("app/.gitignore")).unwrap();
    std::fs::write(top.join("new.txt"), "n\n").unwrap();
    let after = snapshot(&top).unwrap();

    let undone = undo(&top, &before, &after).unwrap();

    assert_eq!(read(&top, ".env").as_deref(), Some("KEY=secret\n"));
    assert_eq!(read(&top, "app/data/täble \"1\".db").as_deref(), Some("rows\n"));
    assert_eq!(read(&top, "new.txt"), None);
    assert_eq!(read(&top, ".gitignore").as_deref(), Some("target/\n.env\n"));
    assert_eq!(read(&top, "app/.gitignore").as_deref(), Some("data/\n"));
    let mut restored = undone.restored;
    restored.sort();
    assert_eq!(restored, [".gitignore", "app/.gitignore", "new.txt"]);
    assert!(undone.skipped.is_empty(), "{:?}", undone.skipped);
    let _ = std::fs::remove_dir_all(&top);
}

#[test]
fn undo_keeps_edits_to_files_the_turn_only_started_ignoring() {
    let top = repo("ignored");
    std::fs::write(top.join("local.cfg"), "old\n").unwrap();
    std::fs::write(top.join("same.cfg"), "same\n").unwrap();
    let before = snapshot(&top).unwrap();
    std::fs::write(top.join(".gitignore"), "target/\n*.cfg\n").unwrap();
    let after = snapshot(&top).unwrap();
    // after the turn the user fills in one of them
    std::fs::write(top.join("local.cfg"), "old\nmine\n").unwrap();

    let undone = undo(&top, &before, &after).unwrap();

    assert_eq!(read(&top, "local.cfg").as_deref(), Some("old\nmine\n"));
    assert_eq!(read(&top, "same.cfg").as_deref(), Some("same\n"));
    assert_eq!(undone.restored, [".gitignore"]);
    assert_eq!(undone.skipped, ["local.cfg"]);
    let _ = std::fs::remove_dir_all(&top);
}

#[test]
fn a_same_size_edit_right_after_the_index_was_written_is_seen() {
    let top = repo("racy");
    // one second for the commit, the edit and git's record of both
    let at = std::time::SystemTime::now() - Duration::from_secs(60);
    let set = |path: PathBuf| {
        std::fs::File::options().append(true).open(path).unwrap().set_modified(at).unwrap()
    };
    set(top.join("a.txt"));
    git(&top, &["add", "a.txt"]);
    set(top.join(".git/index"));
    let before = snapshot(&top).unwrap();
    std::fs::write(top.join("a.txt"), "a2\n").unwrap();
    set(top.join("a.txt"));
    // ctime can't be set, so leave it out as git does on file systems without one
    git(&top, &["config", "core.trustctime", "false"]);
    assert_ne!(snapshot(&top).unwrap(), before);
    let _ = std::fs::remove_dir_all(&top);
}
