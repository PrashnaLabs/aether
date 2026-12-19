use super::*;

#[test]
fn preview_keeps_four_lines_and_marks_the_cut() {
    assert_eq!(preview("a\nb", 4), "a\nb");
    assert_eq!(preview("a\nb\nc\nd", 4), "a\nb\nc\nd");
    assert_eq!(preview("a\nb\nc\nd\ne", 4), "a\nb\nc\nd…");
    assert_eq!(preview("  a\n\n", 4), "a");
}

fn card(col: Col, chat: Option<i64>) -> BoardCard {
    BoardCard {
        id: 7,
        title: "Fix parser".into(),
        body: String::new(),
        col,
        position: 1.0,
        chats: chat.into_iter().collect(),
        project: "p".into(),
        updated_at: 0,
        by_agent: false,
        labels: vec![],
        blocked_by: vec![],
        notes: vec![],
        author: String::new(),
    }
}

#[test]
fn parse_keys() {
    assert_eq!(Col::parse(" Doing "), Some(Col::Doing));
    assert_eq!(Col::parse("blocked"), None);
    for c in Col::ALL {
        assert_eq!(Col::parse(c.key()), Some(c));
    }
}

#[test]
fn auto_move_rules() {
    use Col::*;
    assert_eq!(auto_move(Backlog, Turn::Started), Some(Doing));
    assert_eq!(auto_move(Todo, Turn::Started), Some(Doing));
    assert_eq!(auto_move(Review, Turn::Started), None);
    assert_eq!(auto_move(Doing, Turn::Finished { failed: false }), Some(Review));
    assert_eq!(auto_move(Doing, Turn::Finished { failed: true }), None);
    assert_eq!(auto_move(Done, Turn::Started), None);
}

#[test]
fn next_id_skips_legacy_timestamps() {
    assert_eq!(next_id(&[], 0), 1);
    let mut a = card(Col::Todo, None);
    a.id = 1_794_014_642_857;
    assert_eq!(next_id(std::slice::from_ref(&a), 0), 1);
    let mut b = a.clone();
    b.id = 4;
    assert_eq!(next_id(&[a, b.clone()], 0), 5);
    assert_eq!(next_id(std::slice::from_ref(&b), 9), 10, "deleted ids above 4 stay used");
}

#[test]
fn tidy_rehomes_and_renumbers_oldest_first() {
    let mut cards = [card(Col::Todo, None), card(Col::Todo, None), card(Col::Todo, None)];
    (cards[0].id, cards[0].project) = (1_794_000_000_002, "/wt/feat".into());
    cards[1].id = 1_794_000_000_001;
    cards[2].id = 1;
    let homes = HashMap::from([("/wt/feat".to_string(), "/proj".to_string())]);
    assert_eq!(tidy(&mut cards, &homes, 0), Some(vec![1_794_000_000_001, 1_794_000_000_002]));
    assert_eq!(tidy(&mut cards.clone(), &homes, 0), None);
    assert_eq!(
        cards.map(|c| (c.id, c.project)),
        [(3, "/proj".into()), (2, "p".into()), (1, "p".into())]
    );
}

#[test]
fn shown_matches_words_and_author() {
    let mut c = card(Col::Todo, None);
    c.body = "Handles the Parser edge case".into();
    assert!(shown(&c, "", None));
    assert!(shown(&c, "fix EDGE", None));
    assert!(!shown(&c, "fix lexer", None));
    assert!(shown(&c, "", Some(false)));
    assert!(!shown(&c, "", Some(true)));
    c.by_agent = true;
    assert!(shown(&c, "parser", Some(true)));
}

#[test]
fn positions() {
    assert_eq!(position_between(None, None), 1.0);
    assert_eq!(position_between(Some(3.0), None), 4.0);
    assert_eq!(position_between(None, Some(2.0)), 1.0);
    assert_eq!(position_between(Some(1.0), Some(2.0)), 1.5);
    let mut next = 2.0;
    for _ in 0..40 {
        let p = position_between(Some(1.0), Some(next));
        assert!(1.0 < p && p < next);
        next = p;
    }
}

#[test]
fn list_line_format() {
    assert_eq!(list_line(&card(Col::Doing, Some(42))), "#7 [doing] Fix parser (agent 42)");
    assert_eq!(list_line(&card(Col::Doing, None)), "#7 [doing] Fix parser");
}

#[test]
fn lead_move_rules() {
    let mut c = card(Col::Todo, None);
    assert_eq!(lead_move(&mut c, "review"), Ok("Moved #7 todo -> review: Fix parser".into()));
    assert_eq!(c.col, Col::Review);
    let mut c = card(Col::Todo, None);
    assert_eq!(lead_move(&mut c, "done"), Err("only a human can move a card to done".into()));
    assert_eq!(c.col, Col::Todo);
    assert_eq!(
        lead_move(&mut c, "nope"),
        Err(r#"unknown column "nope"; use backlog, todo, doing or review"#.into())
    );
    assert_eq!(c.col, Col::Todo);
}

#[test]
fn slot_positions() {
    let mut a = card(Col::Todo, None);
    a.id = 1;
    a.position = 1.0;
    let mut b = a.clone();
    b.id = 2;
    b.position = 3.0;
    let mut m = a.clone();
    m.id = 3;
    m.position = 9.0;
    let cards = [a, b, m];
    assert_eq!(slot(&cards, 3, Col::Todo, Some(2)), 2.0);
    assert_eq!(slot(&cards, 3, Col::Todo, Some(1)), 0.0);
    assert_eq!(slot(&cards, 3, Col::Todo, None), 4.0);
    assert_eq!(slot(&cards, 3, Col::Todo, Some(99)), 4.0);
    assert_eq!(slot(&cards, 3, Col::Review, None), 1.0);
}

#[test]
fn open_lines_order() {
    assert_eq!(card_lines(&[], false, "p"), "No matching cards.");
    let mut a = card(Col::Doing, None);
    a.id = 1;
    let mut b = card(Col::Todo, Some(5));
    b.id = 2;
    let mut d = card(Col::Done, None);
    d.id = 3;
    assert_eq!(
        card_lines(&[a, b, d.clone()], false, "p"),
        "#2 [todo] Fix parser (agent 5)\n#1 [doing] Fix parser\n#3 [done] Fix parser"
    );
    d.project = "/w/other".into();
    assert_eq!(card_lines(&[d], false, "p"), "#3 [done] Fix parser [project other]");
    let mut e = card(Col::Todo, None);
    e.body = "step one\nstep two\n".into();
    assert_eq!(card_lines(&[e], true, "p"), "#7 [todo] Fix parser\n    step one\n    step two");
}

#[test]
fn lead_update_rules() {
    use serde_json::json;
    let mut c = card(Col::Todo, None);
    assert_eq!(
        lead_update(&mut c, &json!({"body": "Use a Pratt parser"}), "lead 1", 5),
        Ok("Updated #7 todo (description): Fix parser".into())
    );
    assert_eq!(c.body, "Use a Pratt parser");
    lead_update(&mut c, &json!({"append": "Blocked on lexer"}), "lead 1", 5).unwrap();
    assert_eq!(c.body, "Use a Pratt parser\n\nBlocked on lexer");
    assert_eq!(
        lead_update(
            &mut c,
            &json!({"title": "Rewrite parser", "col": "doing", "body": ""}),
            "lead 1",
            5
        ),
        Ok("Updated #7 doing (title, description, column): Rewrite parser".into())
    );
    assert_eq!(c.body, "");
    let before = c.clone();
    assert_eq!(
        lead_update(&mut c, &json!({"title": "X", "col": "done"}), "lead 1", 5),
        Err("only a human can move a card to done".into())
    );
    assert_eq!(
        lead_update(&mut c, &json!({"title": " "}), "lead 1", 5),
        Err("title can't be empty".into())
    );
    assert_eq!(
        lead_update(&mut c, &json!({}), "lead 1", 5),
        Err(
            "nothing to change; pass title, body, append, note, col, before, chat, labels or blocked_by"
                .into()
        )
    );
    assert_eq!((c.title.as_str(), c.col, c.body.as_str()), (before.title.as_str(), before.col, ""));
    assert_eq!(
        lead_update(&mut c, &json!({"chat": 42, "before": 3}), "lead 1", 5),
        Ok("Updated #7 doing (position, chat): Rewrite parser".into())
    );
    assert_eq!(c.chats, [42]);
    lead_update(&mut c, &json!({"chat": 43}), "lead 1", 5).unwrap();
    lead_update(&mut c, &json!({"chat": 42}), "lead 1", 5).unwrap();
    assert_eq!(c.chats, [42, 43], "linking keeps every chat once");
    assert_eq!(
        lead_update(
            &mut c,
            &json!({"labels": [" UI", "ui", "bug"], "blocked_by": ["#3", 4], "note": "found it"}),
            "agent 9",
            77
        ),
        Ok("Updated #7 doing (labels: ui, bug, blockers, note): Rewrite parser".into())
    );
    assert_eq!(c.labels, ["ui", "bug"]);
    assert_eq!(
        lead_update(&mut c.clone(), &json!({"labels": []}), "lead 1", 5),
        Ok("Updated #7 doing (labels: none): Rewrite parser".into())
    );
    assert_eq!(c.blocked_by, [3, 4]);
    assert_eq!(c.notes, [Note { at: 77, by: "agent 9".into(), text: "found it".into() }]);
    assert_eq!(
        lead_update(&mut c, &json!({"blocked_by": [7]}), "lead 1", 5),
        Err("a card can't block itself".into())
    );
    assert_eq!(
        lead_update(&mut c, &json!({"labels": "ui"}), "lead 1", 5),
        Err(r#""labels" must be a list of strings"#.into())
    );
    assert_eq!(c.labels, ["ui", "bug"]);
}

#[test]
fn saved_cards_keep_links_labels_blockers_and_notes() {
    let mut c = card(Col::Doing, Some(5));
    assert_eq!(SavedCard::from(&c).meta, "", "plain cards store no meta");
    assert_eq!(BoardCard::from(SavedCard::from(&c)), c);
    c.chats.push(6);
    c.labels = vec!["ui".into()];
    c.blocked_by = vec![3];
    c.notes = vec![Note { at: 1, by: "user".into(), text: "hi".into() }];
    c.author = "lead 10".into();
    let saved = SavedCard::from(&c);
    assert_eq!(saved.chat, Some(5));
    assert_eq!(BoardCard::from(saved), c);
    assert_eq!(list_line(&c), "#7 [doing] Fix parser (agents 5, 6) {ui} blocked by #3 · 1 note(s)");
}
