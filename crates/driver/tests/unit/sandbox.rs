use super::*;

fn text(args: Vec<OsString>) -> String {
    args.iter().map(|a| a.to_string_lossy()).collect::<Vec<_>>().join(" ")
}

#[test]
fn both_sandboxes_keep_writes_in_and_git_hooks_as_they_are() {
    let mut sandbox = Sandbox {
        offline: false,
        writable: vec!["/w".into(), "/w/.git".into()],
        kept: vec!["/w/.git/hooks".into()],
    };
    let (mac, linux) = (text(sandbox.seatbelt()), text(sandbox.bubblewrap()));
    assert!(mac.contains("-D W0=/w -D W1=/w/.git -D K0=/w/.git/hooks -p "), "{mac}");
    let at = |rule: &str| mac.find(rule).unwrap_or_else(|| panic!("{rule} in {mac}"));
    // order decides, so what stays closed comes last
    assert!(at("(deny file-write*)") < at("(allow file-write* (subpath (param \"W1\")))"));
    assert!(at("(param \"W1\")") < at("(deny file-write* (subpath (param \"K0\")))"));
    assert!(linux.contains("--ro-bind / / "), "{linux}");
    assert!(linux.ends_with(
        "--bind /w /w --bind /w/.git /w/.git --ro-bind-try /w/.git/hooks /w/.git/hooks"
    ));
    assert!(!mac.contains("network") && !linux.contains("--unshare-net"));
    sandbox.offline = true;
    assert!(text(sandbox.seatbelt()).contains("(deny network*)"));
    assert!(text(sandbox.bubblewrap()).contains("--unshare-net"));
}

#[test]
fn an_unknown_request_gets_the_strictest_sandbox() {
    let env = |v: &str| vec![(SANDBOX_ENV.to_string(), v.to_string())];
    assert_eq!(asked(&[]), CommandSandbox::Off);
    assert_eq!(asked(&env(CommandSandbox::Folder.key())), CommandSandbox::Folder);
    assert_eq!(asked(&env("something else")), CommandSandbox::Offline);
}
