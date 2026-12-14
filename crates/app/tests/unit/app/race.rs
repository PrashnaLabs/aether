use aether_core::Provider::{self, *};

use super::*;
use crate::app::chat_with;

#[test]
fn race_takes_the_task_after_the_command() {
    assert_eq!(race_task("/race add dark mode "), Some("add dark mode"));
    assert_eq!(race_task("/race"), Some(""));
    assert_eq!(race_task("/racecar"), None);
    assert_eq!(race_task("fix /race"), None);
}

#[test]
fn racers_start_with_the_chats_agent() {
    assert_eq!(racers(Codex, |_| true), [Codex, Claude, Pi]);
    assert_eq!(racers(Claude, |p| p != Pi), [Claude, Codex, OpenCode]);
    assert_eq!(racers(Claude, |p: Provider| p == Codex), [Codex]);
}

#[test]
fn titles_stay_short() {
    assert_eq!(race_title("fix the login bug\nmore detail"), "fix the login bug");
    let long = "a".repeat(60);
    assert_eq!(race_title(&long), format!("{}…", "a".repeat(48)));
}

#[test]
fn a_racer_without_edits_says_so() {
    let chat = chat_with("c", &["go", "done"]);
    assert_eq!(racer_summary(&chat, &Default::default()), "No changes");
}

mod keep {
    use gpui_kit::TestAppContext;

    use super::super::{KEPT, RACE};
    use crate::app::{Agent, ChatApp, Settings, chat_with};
    use crate::board::model::Col;

    #[gpui_kit::test]
    fn keeping_a_racer_marks_it_and_stops_the_rest(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let window = cx.add_window(|window, cx| {
            ChatApp::with_state(
                Agent::new().unwrap(),
                Settings::default(),
                None,
                None,
                false,
                window,
                cx,
            )
        });
        window
            .update(cx, |app, _, cx| {
                app.chats = ["a", "b", "c"].map(|t| chat_with(t, &["go"])).into();
                for (n, chat) in app.chats.iter_mut().enumerate() {
                    chat.id = n as i64 + 1;
                }
                let card = app.board_add(
                    "Race: x".into(),
                    "x".into(),
                    Col::Doing,
                    "/p".into(),
                    None,
                    false,
                );
                for id in [1, 2, 3] {
                    app.board_link(card, id);
                }
                app.cards.iter_mut().find(|c| c.id == card).unwrap().labels.push(RACE.into());
                app.keep_racer(card, 2, cx);
                let card = app.cards.iter().find(|c| c.id == card).unwrap();
                assert_eq!(card.chats, [1, 3, 2]);
                assert!(card.labels.iter().any(|l| l == KEPT));
                assert_eq!(card.notes.last().map(|n| n.text.as_str()), Some("Kept “b”."));
            })
            .unwrap();
    }
}
