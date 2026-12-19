use super::*;

#[test]
fn labels_are_trimmed_lowercase_and_unique() {
    assert_eq!(parse_label_text(" Bug, UI ,,bug,  "), ["bug", "ui"]);
    assert!(parse_label_text(" , ").is_empty());
}

#[test]
fn ids_keep_only_allowed_in_typed_order() {
    assert_eq!(parse_id_text("#3, 5 3 x 9", &[5, 3]), [3, 5]);
    assert!(parse_id_text("", &[1]).is_empty());
}
