use super::*;

fn key(name: &str) -> LoadedKey {
    LoadedKey { name: name.into(), secret: format!("sk-{name}"), keychain: Some(name.into()) }
}

fn names(order: Vec<&LoadedKey>) -> Vec<&str> {
    order.into_iter().map(|k| k.name.as_str()).collect()
}

#[test]
fn working_keys_go_first_in_the_users_order() {
    let keys = [key("a"), key("b"), key("c")];
    let now = 10 * 60 * 60_000;
    let failed = |n: &str| (n == "a").then_some((KeyFailure::OutOfCredit, now - 1));
    // a is out of credit: b leads, a stays last in case it was topped up meanwhile
    assert_eq!(names(send_order(&keys, failed, now)), ["b", "c", "a"]);
    assert_eq!(names(send_order(&keys, |_| None, now)), ["a", "b", "c"]);
}

#[test]
fn a_resting_key_comes_back_when_its_wait_is_over() {
    let keys = [key("a"), key("b")];
    let at = 0;
    let limited = |_: &str| Some((KeyFailure::RateLimited, at));
    let only_a = |n: &str| (n == "a").then_some((KeyFailure::RateLimited, at));
    assert_eq!(names(send_order(&keys, only_a, at + 59_000)), ["b", "a"]);
    assert_eq!(names(send_order(&keys, only_a, at + 60_000)), ["a", "b"]);
    // every key resting: still all of them, in order
    assert_eq!(names(send_order(&keys, limited, at + 1)), ["a", "b"]);
    assert!(due_again(KeyFailure::OutOfCredit, at, at + 15 * 60_000));
    assert!(!due_again(KeyFailure::OutOfCredit, at, at + 14 * 60_000));
    assert!(!due_again(KeyFailure::Rejected, at, i64::MAX));
}

#[test]
fn rejected_keys_are_left_out_unless_nothing_else_is_left() {
    let keys = [key("a"), key("b")];
    let a_rejected = |n: &str| (n == "a").then_some((KeyFailure::Rejected, 0));
    assert_eq!(names(send_order(&keys, a_rejected, 1)), ["b"]);
    let all_rejected = |_: &str| Some((KeyFailure::Rejected, 0));
    assert_eq!(names(send_order(&keys, all_rejected, 1)), ["a", "b"]);
}

#[test]
fn key_hint_shows_only_the_last_four_characters() {
    assert_eq!(key_hint("sk-or-v1-0123456789abcdef"), "ends in cdef");
    // too short to hint at without giving most of it away
    assert_eq!(key_hint("sk-abcd"), "");
}

#[test]
fn names_must_differ_ignoring_case() {
    let keys = [key("Personal")];
    assert!(name_problem(&keys, "personal").is_some());
    assert!(name_problem(&keys, "Work").is_none());
}

#[test]
fn moving_a_key_swaps_it_with_its_neighbour_of_the_same_provider() {
    let saved =
        |provider, name: &str| ApiKey { provider, name: name.into(), keychain: name.into() };
    let mut keys = vec![
        saved(Provider::OpenRouter, "a"),
        saved(Provider::DeepSeek, "x"),
        saved(Provider::OpenRouter, "b"),
    ];
    assert!(move_saved(&mut keys, Provider::OpenRouter, "b", true));
    let order: Vec<&str> = keys.iter().map(|k| k.name.as_str()).collect();
    assert_eq!(order, ["b", "x", "a"]);
    assert!(!move_saved(&mut keys, Provider::OpenRouter, "b", true), "already first");
    assert!(!move_saved(&mut keys, Provider::DeepSeek, "x", false), "no other DeepSeek key");
}
