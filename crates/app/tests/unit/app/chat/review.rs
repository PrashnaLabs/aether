use aether_ui::LineQuote;

use super::*;
use crate::app::chat_with;

fn quote(path: &str, line: Option<u32>, text: &str) -> LineQuote {
    LineQuote { path: path.into(), line, text: text.into() }
}

#[test]
fn a_quoted_line_says_where_it_is() {
    assert_eq!(
        diff_quote_text(&quote("src/a.rs", Some(42), "    let x = 1;")),
        "src/a.rs:42: let x = 1;"
    );
    assert_eq!(diff_quote_text(&quote("notes.md", None, "hello ")), "notes.md: hello");
}

#[test]
fn quotes_stack_under_each_other() {
    assert_eq!(join_quote(None, "a:1: x"), "a:1: x");
    assert_eq!(join_quote(Some("a:1: x\n"), "a:2: y"), "a:1: x\na:2: y");
    assert_eq!(join_quote(Some("  "), "a:2: y"), "a:2: y");
}

#[test]
fn the_queue_lists_unseen_changes_oldest_first() {
    let mut one = chat_with("one", &["q", "a", "q", "b"]);
    let mut two = chat_with("two", &["q", "c"]);
    let mut gone = chat_with("archived", &["q", "d"]);
    one.messages[1].reviewed = Some(true);
    (one.messages[3].reviewed, one.messages[3].ended_at_ms) = (Some(false), Some(300));
    (two.messages[1].reviewed, two.messages[1].ended_at_ms) = (Some(false), Some(100));
    gone.messages[1].reviewed = Some(false);
    gone.archived = true;
    let chats = vec![one, two, gone];
    assert_eq!(review_queue(&chats), [(1, 1), (0, 3)]);
}
