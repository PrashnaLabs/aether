use super::*;

#[test]
fn a_worktree_goes_by_its_chat_and_the_limit() {
    let now = 100 * DAY_MS;
    let week = Some(now - 7 * DAY_MS);
    let (recent, old) = (now - DAY_MS, now - 8 * DAY_MS);
    // by itself: only what went unused for the whole limit, archived or not
    assert_eq!(used_before(None, 7, false, now), week);
    assert_eq!(used_before(Some((recent, false)), 7, false, now), None);
    assert_eq!(used_before(Some((recent, true)), 7, false, now), None);
    assert_eq!(used_before(Some((old, false)), 7, false, now), week);
    // by hand: also anything no open chat is in
    assert_eq!(used_before(None, 7, true, now), Some(now));
    assert_eq!(used_before(Some((recent, true)), 7, true, now), Some(now));
    assert_eq!(used_before(Some((recent, false)), 7, true, now), None);
}

#[test]
fn the_result_says_what_went_and_what_stayed() {
    assert_eq!(cleaned_text(1, 2048, 0), "Removed 1 unused worktree and freed about 2.0 KB.");
    assert_eq!(
        cleaned_text(0, 0, 2),
        "Removed 0 unused worktrees. Kept 2 that changed or that git refused to remove."
    );
}

#[gpui_kit::test]
fn only_a_worktree_nothing_needs_is_offered(cx: &mut gpui_kit::TestAppContext) {
    use crate::app::{Agent, Settings, chat_with};
    use aether_core::Provider;
    cx.update(gpui_kit::init);
    let (root, cx) = cx.add_window_view(|window, cx| {
        let view = cx.new(|cx| {
            let mut app = ChatApp::with_state(
                Agent::new().unwrap(),
                Settings::default(),
                None,
                None,
                false,
                window,
                cx,
            );
            let mut open = chat_with("open", &["q", "a"]);
            (open.id, open.provider) = (1, Provider::Claude);
            (open.project, open.cwd) = ("/tmp/proj".into(), "/tmp/proj".into());
            let mut old = chat_with("old", &["q", "a"]);
            (old.id, old.provider) = (2, Provider::Claude);
            (old.project, old.worktree_path) = ("/tmp/proj".into(), "/tmp/wt/old".into());
            old.cwd = old.worktree_path.clone();
            (app.chats, app.active) = (vec![open, old], 0);
            app
        });
        gpui_kit::base::Root::new(view, window, cx)
    });
    let app = cx.update(|_, cx| root.read(cx).view().clone().downcast::<ChatApp>().unwrap());
    let tree = Listed {
        path: "/tmp/wt/old".into(),
        repo: "/tmp/proj".into(),
        managed: true,
        ..Listed::default()
    };
    cx.update(|_, cx| {
        app.update(cx, |app, cx| {
            let offered = |app: &ChatApp, tree: &Listed, cx: &gpui_kit::App| {
                app.unused_target(tree, false, cx).map(|(target, _)| target.chat)
            };
            assert_eq!(offered(app, &tree, cx), Some(Some(2)));
            for kept in [
                Listed { managed: false, ..tree.clone() },
                Listed { missing: true, ..tree.clone() },
                Listed { locked: Some(String::new()), ..tree.clone() },
                Listed { main: true, ..tree.clone() },
            ] {
                assert_eq!(offered(app, &kept, cx), None, "{kept:?}");
            }
            app.chats[1].pinned = true;
            assert_eq!(offered(app, &tree, cx), None, "pinned");
            app.chats[1].pinned = false;
            app.chats[1].draft = "next".into();
            assert_eq!(offered(app, &tree, cx), None, "has a draft");
            app.chats[1].draft.clear();
            app.chats[0].new_worktree_existing = Some("/tmp/wt/old".into());
            assert_eq!(offered(app, &tree, cx), None, "picked for a new chat");
            app.chats[0].new_worktree_existing = None;
            app.active = 1;
            assert_eq!(offered(app, &tree, cx), None, "the chat on screen");
        })
    });
}
