use super::*;

// writes to the real keychain: `cargo test -p aether-agent keychain -- --ignored`
#[test]
#[ignore]
fn a_secret_round_trips_exactly_and_deletes() {
    let (service, account) = ("aether-test", "round-trip");
    let secret = "sk-or-v1-a b'c\"d$x\\";
    set(service, account, secret).unwrap();
    assert_eq!(get(service, account).as_deref(), Some(secret));
    set(service, account, "replaced").unwrap();
    assert_eq!(get(service, account).as_deref(), Some("replaced"));
    delete(service, account).unwrap();
    assert_eq!(get(service, account), None);
    delete(service, account).unwrap();
}
