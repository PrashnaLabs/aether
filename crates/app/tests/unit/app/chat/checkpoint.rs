use aether_core::Message;
use aether_git::checkpoint::Undone;

use super::*;

fn undone(restored: &[&str], skipped: &[&str]) -> Undone {
    Undone {
        restored: restored.iter().map(|s| s.to_string()).collect(),
        skipped: skipped.iter().map(|s| s.to_string()).collect(),
        before_undo: String::new(),
    }
}

#[test]
fn the_toast_counts_what_came_back_and_names_what_was_left() {
    assert_eq!(undone_text(&undone(&["a"], &[])), "Put back 1 file.");
    assert_eq!(
        undone_text(&undone(&["a", "b"], &["c", "d", "e", "f"])),
        "Put back 2 files. Left 4 files changed since: c, d, e and 1 more."
    );
    assert!(undone_text(&undone(&[], &["c"])).starts_with("Nothing to undo"));
}

#[test]
fn a_pruned_snapshot_is_explained() {
    assert!(undo_error("fatal: not a valid object name abc").contains("pruned"));
    assert_eq!(undo_error("locked"), "Couldn't undo this turn: locked");
}

#[test]
fn only_the_last_turn_rewinds_the_chat() {
    let messages = vec![
        Message::user("one"),
        Message::assistant(),
        Message::user("two"),
        Message::assistant(),
    ];
    assert_eq!(rewind_to(&messages, 3), Some(2));
    assert_eq!(rewind_to(&messages, 1), None);
    assert_eq!(rewind_to(&messages, 0), None);
    // a reply the CLI started on its own follows another reply
    let unprompted = vec![Message::user("one"), Message::assistant(), Message::assistant()];
    assert_eq!(rewind_to(&unprompted, 2), None);
}

mod flow {
    use std::path::{Path, PathBuf};

    use aether_core::{Provider, Role};
    use gpui_kit::TestAppContext;

    use crate::app::{Agent, ChatApp, Settings, chat_with};

    fn git(top: &Path, args: &[&str]) {
        let ok = std::process::Command::new("git").current_dir(top).args(args).status().unwrap();
        assert!(ok.success(), "git {args:?}");
    }

    fn repo() -> PathBuf {
        let top = std::env::temp_dir().join(format!("aether-app-ckpt-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&top);
        std::fs::create_dir_all(&top).unwrap();
        git(&top, &["init", "-q", "-b", "main"]);
        git(&top, &["config", "user.email", "a@b"]);
        git(&top, &["config", "user.name", "a"]);
        git(&top, &["config", "commit.gpgsign", "false"]);
        std::fs::write(top.join("a.txt"), "one\n").unwrap();
        git(&top, &["add", "."]);
        git(&top, &["commit", "-q", "-m", "one"]);
        top.canonicalize().unwrap()
    }

    #[gpui_kit::test]
    fn a_turns_snapshots_land_on_its_reply_and_undo_rewinds_the_chat(cx: &mut TestAppContext) {
        let top = repo();
        cx.update(gpui_kit::init);
        let folder = top.display().to_string();
        let window = cx.add_window(|window, cx| {
            let mut app = ChatApp::with_state(
                Agent::new().unwrap(),
                Settings::default(),
                None,
                None,
                false,
                window,
                cx,
            );
            let mut chat = chat_with("c", &["make it two", "done"]);
            (chat.provider, chat.cwd, chat.project) = (Provider::Claude, folder.clone(), folder);
            app.chats = vec![chat];
            app.active = 0;
            app
        });
        window.update(cx, |app, _, cx| app.snapshot_turn(0, 1, false, cx)).unwrap();
        cx.run_until_parked();
        std::fs::write(top.join("a.txt"), "two\n").unwrap();
        std::fs::write(top.join("b.txt"), "new\n").unwrap();
        window.update(cx, |app, _, cx| app.snapshot_turn(0, 1, true, cx)).unwrap();
        cx.run_until_parked();
        let checkpoint = window
            .update(cx, |app, _, _| app.chats[0].messages[1].checkpoint.clone())
            .unwrap()
            .expect("checkpoint");
        assert!(!checkpoint.before.is_empty() && !checkpoint.after.is_empty());
        assert_ne!(checkpoint.before, checkpoint.after);
        assert!(window.update(cx, |app, _, _| app.can_undo(1)).unwrap());

        let undone =
            aether_git::checkpoint::undo(&top, &checkpoint.before, &checkpoint.after).unwrap();
        window
            .update(cx, |app, window, cx| {
                app.draft_owner = Some(1);
                app.rewind_after_undo(1, 0, 1, &undone, window, cx)
            })
            .unwrap();
        cx.run_until_parked();

        assert_eq!(std::fs::read_to_string(top.join("a.txt")).unwrap(), "one\n");
        assert!(!top.join("b.txt").exists());
        let (messages, composer) = window
            .update(cx, |app, _, cx| {
                (app.chats[0].messages.clone(), app.composer.read(cx).value().to_string())
            })
            .unwrap();
        assert!(messages.iter().all(|m| m.role != Role::Assistant), "rewound");
        assert!(messages.is_empty(), "back to before the message");
        assert_eq!(composer, "make it two");
        let _ = std::fs::remove_dir_all(&top);
    }
}
