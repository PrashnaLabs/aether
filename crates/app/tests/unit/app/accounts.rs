use super::*;

#[test]
fn a_new_account_needs_a_safe_unused_name_and_its_target() {
    let listed = new_account(&[], Provider::Claude, " Work ", "").unwrap();
    assert_eq!(listed.name, "Work");
    assert!(PathBuf::from(&listed.dir).ends_with("accounts/claude/Work"));
    let listed = [listed];
    assert!(new_account(&listed, Provider::Claude, "work", "").is_err(), "same folder on macOS");
    assert!(new_account(&listed, Provider::Codex, "work", "").is_ok());
    for name in ["", "..", ".hidden", "a/b", "a\\b", "C:x", "a\nb"] {
        assert!(new_account(&[], Provider::Codex, name, "").is_err(), "{name:?}");
        assert_eq!(account_folder(Provider::Codex, name), None, "{name:?}");
    }
    assert!(new_account(&[], Provider::Acp, "Goose", " ").is_err());
    assert_eq!(new_account(&[], Provider::Acp, "Goose", "goose acp ").unwrap().dir, "goose acp");
    assert!(new_account(&[], Provider::LocalAgent, "Box", "not a url").is_err());
    assert!(new_account(&[], Provider::LocalAgent, "Box", "box:8080").is_ok());
}

#[test]
fn signing_in_uses_that_accounts_folder_not_the_active_one() {
    let mut s = Settings::default();
    for (provider, name, dir) in [
        (Provider::Claude, "one", "/w/one"),
        (Provider::Claude, "two", "/w/it's two"),
        (Provider::OpenCode, "oc", "/w/oc"),
        (Provider::Pi, "pi", "/w/pi"),
        (Provider::Acp, "goose", "goose acp"),
    ] {
        s.accounts.push(Account { provider, name: name.into(), dir: dir.into() });
    }
    s.default_accounts.insert("claude".into(), "one".into());
    assert_eq!(
        sign_in_command(&s, Provider::Claude, "two").unwrap(),
        r"env CLAUDE_CONFIG_DIR='/w/it'\''s two' 'claude' auth login"
    );
    assert_eq!(
        sign_in_command(&s, Provider::OpenCode, "oc").unwrap(),
        "env XDG_DATA_HOME='/w/oc' 'opencode' auth login --standalone"
    );
    assert_eq!(
        sign_in_command(&s, Provider::Pi, "pi").unwrap(),
        "env PI_CODING_AGENT_DIR='/w/pi' 'pi'"
    );
    assert_eq!(sign_in_command(&s, Provider::Claude, "gone"), None);
    assert_eq!(sign_in_command(&s, Provider::Acp, "goose"), None);
}
