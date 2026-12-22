use super::*;

#[test]
fn drafts_lose_the_fence_and_split_into_title_and_body() {
    assert_eq!(unfenced("```text\nfix: a\n\nbody\n```"), "fix: a\n\nbody");
    assert_eq!(unfenced("  fix: a  "), "fix: a");
    // a fence inside the text stays
    assert_eq!(unfenced("fix: a\n\n```\nx\n```"), "fix: a\n\n```\nx\n```");

    let pair = |t: &str, b: &str| (t.to_string(), b.to_string());
    assert_eq!(split_pr("# Add login\n\n- form\n- tests"), pair("Add login", "- form\n- tests"));
    assert_eq!(split_pr("Title: Add login"), pair("Add login", ""));
}

#[test]
fn long_diffs_are_cut_on_a_char_boundary() {
    let prompt = commit_prompt(&"é".repeat(DIFF_CAP));
    assert!(prompt.ends_with("[the rest was cut]"));
    assert!(prompt.len() < DIFF_CAP + 2000);
    assert!(!commit_prompt("small").contains("was cut"));
}
