use std::sync::atomic::AtomicBool;
use std::time::Duration;

use aether_core::{CheckRun, ProjectScript};

use super::*;

fn script(name: &str, command: &str) -> ProjectScript {
    ProjectScript { name: name.into(), command: command.into(), ..Default::default() }
}

fn run(name: &str, passed: bool, code: Option<i32>, output: &str) -> CheckRun {
    CheckRun {
        name: name.into(),
        command: format!("make {name}"),
        passed,
        exit_code: code,
        output: output.into(),
        ms: 1500,
    }
}

#[test]
fn the_tail_keeps_the_end_on_a_char_boundary() {
    let mut kept = Vec::new();
    keep_tail(&mut kept, "abcé".as_bytes(), 3);
    assert_eq!(kept, "cé".as_bytes());
    // cutting inside é skips its continuation byte
    keep_tail(&mut kept, b"", 1);
    assert_eq!(kept, b"");
    keep_tail(&mut kept, "abé".as_bytes(), 2);
    assert_eq!(kept, "é".as_bytes());
    keep_tail(&mut kept, b"xyz", 3);
    assert_eq!(kept, b"xyz");
}

#[cfg(unix)]
#[test]
fn a_check_reports_its_exit_and_both_streams() {
    let cwd = std::env::temp_dir();
    let never = AtomicBool::new(false);
    let ok = run_check(&script("ok", "echo out; echo err >&2"), &cwd, &never, CHECK_TIMEOUT);
    assert!(ok.passed, "{ok:?}");
    assert_eq!(ok.exit_code, Some(0));
    assert!(ok.output.contains("out") && ok.output.contains("err"), "{}", ok.output);
    let bad = run_check(&script("bad", "echo broken; exit 3"), &cwd, &never, CHECK_TIMEOUT);
    assert!(!bad.passed);
    assert_eq!(bad.exit_code, Some(3));
    assert_eq!(bad.output, "broken");
}

#[cfg(unix)]
#[test]
fn a_check_past_its_time_is_stopped() {
    let never = AtomicBool::new(false);
    let slow = script("slow", "sleep 30");
    let run = run_check(&slow, &std::env::temp_dir(), &never, Duration::from_millis(200));
    assert!(!run.passed);
    assert_eq!(run.exit_code, None);
    assert!(run.output.contains("time limit"), "{}", run.output);
    assert!(run.ms < 10_000);
}

#[cfg(unix)]
#[test]
fn a_stopped_check_says_why() {
    let stop = AtomicBool::new(true);
    let run = run_check(&script("x", "sleep 30"), &std::env::temp_dir(), &stop, CHECK_TIMEOUT);
    assert!(!run.passed);
    assert!(run.output.contains("new turn"), "{}", run.output);
}

#[test]
fn labels_name_the_first_failure() {
    assert_eq!(checks_label(&[run("test", true, Some(0), "")]), "Check passed");
    assert_eq!(
        checks_label(&[run("lint", true, Some(0), ""), run("test", true, Some(0), "")]),
        "Checks passed"
    );
    let mixed = [run("lint", true, Some(0), ""), run("test", false, Some(1), "")];
    assert_eq!(checks_label(&mixed), "Check failed: test");
    assert_eq!(checks_detail(&mixed), "lint: passed in 1s\ntest: failed, exit 1 in 1s");
}

#[test]
fn the_fix_request_quotes_the_end_of_the_output() {
    let output: String = (1..=100).map(|n| format!("line {n}\n")).collect();
    let prompt = failure_prompt(&run("test", false, Some(101), output.trim_end()));
    assert!(prompt.starts_with("The check `test` (`make test`) failed with exit code 101"));
    assert!(prompt.contains("line 100\n```"));
    assert!(!prompt.contains("line 40\n"), "only the last lines");
    assert!(prompt.contains("line 41\n"));
}

#[cfg(unix)]
mod flow {
    use aether_core::{ProjectScript, Provider};
    use gpui_kit::TestAppContext;

    use crate::app::{Agent, ChatApp, Settings, chat_with};

    #[gpui_kit::test]
    fn a_finished_turn_runs_the_projects_checks_once(cx: &mut TestAppContext) {
        let dir = std::env::temp_dir().join(format!("aether-checks-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let folder = dir.display().to_string();
        let mut settings = Settings::default();
        let check = |name: &str, command: &str, after_turn| ProjectScript {
            name: name.into(),
            command: command.into(),
            after_turn,
            ..Default::default()
        };
        settings.project_scripts.insert(
            folder.clone(),
            vec![
                check("dev", "exit 9", false),
                check("lint", "true", true),
                check("test", "echo boom; exit 1", true),
            ],
        );
        cx.update(gpui_kit::init);
        let window = cx.add_window(|window, cx| {
            let mut app =
                ChatApp::with_state(Agent::new().unwrap(), settings, None, None, false, window, cx);
            let mut chat = chat_with("c", &["fix it", "done"]);
            (chat.provider, chat.cwd, chat.project) = (Provider::Claude, folder.clone(), folder);
            chat.messages[1].finish();
            app.chats = vec![chat];
            app
        });
        window.update(cx, |app, _, cx| app.start_checks(0, 1, cx)).unwrap();
        assert!(window.update(cx, |app, _, _| app.checks_running(1, 0, 1)).unwrap());
        cx.run_until_parked();
        let checks =
            window.update(cx, |app, _, _| app.chats[0].messages[1].checks.clone()).unwrap();
        let names: Vec<_> = checks.iter().map(|c| (c.name.as_str(), c.passed)).collect();
        assert_eq!(names, [("lint", true), ("test", false)]);
        assert_eq!(checks[1].output, "boom");
        assert!(!window.update(cx, |app, _, _| app.checks_running(1, 0, 1)).unwrap());
        // a reply already checked isn't checked again
        window.update(cx, |app, _, cx| app.start_checks(0, 1, cx)).unwrap();
        assert!(!window.update(cx, |app, _, _| app.checks_running(1, 0, 1)).unwrap());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
