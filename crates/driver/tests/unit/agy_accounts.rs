use super::*;

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("aether-agy-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn login(email: &str, access: &str) -> String {
    format!(r#"{{"token":{{"access_token":"{access}"}},"id_token_email":"{email}"}}"#)
}

fn put(home: &Path, token: &str) {
    write_private(&token_file(home), token.as_bytes()).unwrap();
}

fn read(home: &Path) -> String {
    fs::read_to_string(token_file(home)).unwrap()
}

#[test]
fn switching_saves_the_outgoing_login_beside_the_new_one() {
    let (home, root) = (scratch("home"), scratch("root"));
    put(&home, &login("a@x.com", "a1"));
    put(&root.join("b@x.com"), &login("b@x.com", "b1"));
    assert_eq!(activate(&home, &root.join("b@x.com")).unwrap(), "b@x.com");
    assert_eq!(read(&home), login("b@x.com", "b1"));
    // a's login was never listed, yet it's kept under its own email
    assert_eq!(read(&root.join("a@x.com")), login("a@x.com", "a1"));
    assert_eq!(token_email(&home).as_deref(), Some("b@x.com"));
}

#[test]
fn agys_refreshed_copy_of_the_same_account_wins() {
    let (home, root) = (scratch("same-home"), scratch("same-root"));
    put(&home, &login("a@x.com", "fresh"));
    put(&root.join("a@x.com"), &login("a@x.com", "stale"));
    activate(&home, &root.join("a@x.com")).unwrap();
    assert_eq!(read(&home), login("a@x.com", "fresh"));
    assert_eq!(read(&root.join("a@x.com")), login("a@x.com", "fresh"));
}

#[test]
fn a_missing_or_broken_login_is_replaced_without_saving_it() {
    let (home, root) = (scratch("bad-home"), scratch("bad-root"));
    put(&root.join("b@x.com"), &login("b@x.com", "b1"));
    activate(&home, &root.join("b@x.com")).unwrap();
    assert_eq!(read(&home), login("b@x.com", "b1"));
    put(&home, "not json");
    activate(&home, &root.join("b@x.com")).unwrap();
    assert_eq!(fs::read_dir(&root).unwrap().count(), 1);
    // an account folder without a login is an error, and agy's file is left alone
    assert!(activate(&home, &root.join("c@x.com")).is_err());
    assert_eq!(read(&home), login("b@x.com", "b1"));
}

#[cfg(unix)]
#[test]
fn logins_are_written_owner_only() {
    use std::os::unix::fs::PermissionsExt;
    let home = scratch("mode");
    put(&home, &login("a@x.com", "a1"));
    let mode = fs::metadata(token_file(&home)).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
}

#[test]
fn emails_that_cant_name_a_folder_are_refused() {
    let email = |e: &str| email_of(login(e, "t").as_bytes());
    assert_eq!(email("a@x.com").as_deref(), Some("a@x.com"));
    for bad in ["", "no-at", "../a@x.com", "a/b@x.com", ".a@x.com", "a@x..com"] {
        assert_eq!(email(bad), None, "{bad}");
    }
}

#[test]
fn quota_errors_are_told_from_capacity_ones() {
    assert!(out_of_quota("quota exceeded"));
    assert!(out_of_quota("RESOURCE_EXHAUSTED: Weekly limit reached"));
    assert!(!out_of_quota("model capacity exhausted (RESOURCE_EXHAUSTED), retrying"));
    assert!(!out_of_quota("agy exited"));
}

#[test]
fn the_sign_in_link_is_picked_from_logins_output() {
    assert_eq!(
        login_url("  https://accounts.google.com/o?x=1"),
        Some("https://accounts.google.com/o?x=1")
    );
    assert_eq!(login_url("Waiting for sign-in to complete..."), None);
}

#[test]
fn a_fresh_sign_in_is_read_from_agys_newer_login_file() {
    let (fresh, root) = (scratch("fresh"), scratch("fresh-root"));
    let unified = fresh.join(".gemini/antigravity-cli").join(LOGIN_FILES[1]);
    write_private(&unified, login("b@x.com", "b1").as_bytes()).unwrap();
    assert_eq!(token_email(&fresh).as_deref(), Some("b@x.com"));
    assert_eq!(save_current(&fresh, &root).unwrap().as_deref(), Some("b@x.com"));
    assert_eq!(read(&root.join("b@x.com")), login("b@x.com", "b1"));
    // agy reads the older name first
    put(&fresh, &login("a@x.com", "a1"));
    assert_eq!(token_email(&fresh).as_deref(), Some("a@x.com"));
}

#[test]
fn switching_overwrites_every_login_file_agy_may_read() {
    let (home, root) = (scratch("both-home"), scratch("both-root"));
    put(&home, &login("a@x.com", "a1"));
    let unified = home.join(".gemini/antigravity-cli").join(LOGIN_FILES[1]);
    write_private(&unified, login("a@x.com", "a1").as_bytes()).unwrap();
    let only_unified = root.join("b@x.com/.gemini/antigravity-cli").join(LOGIN_FILES[1]);
    write_private(&only_unified, login("b@x.com", "b1").as_bytes()).unwrap();
    activate(&home, &root.join("b@x.com")).unwrap();
    assert_eq!(read(&home), login("b@x.com", "b1"));
    assert_eq!(fs::read_to_string(&unified).unwrap(), login("b@x.com", "b1"));
}
