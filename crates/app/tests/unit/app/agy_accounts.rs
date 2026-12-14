use super::*;

#[test]
fn the_next_account_is_the_first_in_order_that_isnt_spent_or_resting() {
    let order: Vec<String> = ["a", "b", "c"].map(String::from).into();
    assert_eq!(next_account(&order, "a", |_| false), Some("b"));
    // a resting account is passed over; one that recovered comes back first
    assert_eq!(next_account(&order, "b", |n| n == "a"), Some("c"));
    assert_eq!(next_account(&order, "b", |_| false), Some("a"));
    assert_eq!(next_account(&order, "c", |n| n != "c"), None);
    assert_eq!(next_account(&order[..1], "a", |_| false), None);
}

#[test]
fn quota_reads_as_what_each_window_has_left() {
    use aether_agent::usage::PlanLimit;
    let usage = PlanUsage {
        limits: vec![
            PlanLimit::new("Weekly (Gemini)", 18.0, "resets soon"),
            PlanLimit::new("Session (Claude/GPT)", 75.4, "resets soon"),
        ],
        ..PlanUsage::default()
    };
    assert_eq!(quota_summary(&usage), "Weekly (Gemini) 18% · Session (Claude/GPT) 75%");
}
