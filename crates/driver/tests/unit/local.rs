use std::io::Write;
use std::net::TcpListener;

use futures::StreamExt;

use super::*;

fn folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("aether-local-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    aether_core::canonicalize(&dir).unwrap()
}

#[test]
fn a_streamed_answer_comes_together() {
    let mut r = Reply::default();
    let out = r.feed(r#"data: {"choices":[{"delta":{"content":"Hi"}}]}"#);
    assert!(matches!(&out[..], [Update::Delta(t)] if t == "Hi"));
    r.feed(r#"data: {"choices":[{"delta":{"tool_calls":[{"index":0,"id":"a","function":{"name":"search","arguments":"{\"pat"}}]}}]}"#);
    r.feed(r#"data: {"choices":[{"delta":{"tool_calls":[{"index":0,"function":{"arguments":"tern\":\"x\"}"}}]}}]}"#);
    // a whole second call that also claims index 0
    r.feed(r#"data: {"choices":[{"delta":{"tool_calls":[{"index":0,"id":"b","function":{"name":"list_files","arguments":{}}}]}}]}"#);
    assert_eq!(r.calls.len(), 2);
    assert_eq!(r.calls[0].args, r#"{"pattern":"x"}"#);
    assert_eq!((r.calls[1].name.as_str(), r.calls[1].args.as_str()), ("list_files", "{}"));
    assert!(r.feed("data: [DONE]").is_empty());
    r.feed(r#"data: {"error":{"message":"out of memory"}}"#);
    assert!(r.error.unwrap().contains("out of memory"));
}

#[test]
fn access_modes_gate_each_action() {
    use Action::*;
    let v = verdict;
    for mode in [AccessMode::Ask, AccessMode::AutoEdit, AccessMode::ReadOnly] {
        assert_eq!(v(mode, Read { inside: true }), Verdict::Allow);
        assert_ne!(v(mode, Read { inside: false }), Verdict::Allow);
        assert_ne!(v(mode, Edit { inside: false }), Verdict::Allow);
        assert_ne!(v(mode, Run), Verdict::Allow);
    }
    assert_eq!(v(AccessMode::Ask, Edit { inside: true }), Verdict::Ask);
    assert_eq!(v(AccessMode::AutoEdit, Edit { inside: true }), Verdict::Allow);
    assert_eq!(v(AccessMode::ReadOnly, Run), Verdict::Deny);
    assert_eq!(v(AccessMode::Full, Run), Verdict::Allow);
    assert_eq!(tools(AccessMode::ReadOnly).len(), 3);
}

#[test]
fn an_edit_needs_one_exact_match() {
    assert_eq!(replace_once("a b c", "b", "x").unwrap(), "a x c");
    assert!(replace_once("a b b", "b", "x").unwrap_err().contains("2 times"));
    assert!(replace_once("a", "z", "x").is_err());
    assert!(replace_once("a", "", "x").is_err());
}

#[test]
fn old_tool_output_goes_first_and_recent_messages_stay() {
    let tool = || json!({"role": "tool", "content": "x".repeat(500)});
    let mut m = vec![json!({"role": "system", "content": "s"}), tool(), tool(), tool(), tool()];
    trim(&mut m, 10_000);
    assert_eq!(m[1]["content"].as_str().unwrap().len(), 500);
    m.push(tool());
    trim(&mut m, 100);
    assert_eq!(m[1]["content"], DROPPED);
    assert_eq!(m[2]["content"].as_str().unwrap().len(), 500, "one of the last four");
    assert_eq!(m[0]["content"], "s");
}

#[test]
fn files_are_searched_and_read_in_parts() {
    let dir = folder("files");
    std::fs::create_dir_all(dir.join("node_modules")).unwrap();
    std::fs::write(dir.join("a.txt"), "one\nTwo\nthree").unwrap();
    std::fs::write(dir.join("node_modules/b.txt"), "two").unwrap();
    let mut found = Vec::new();
    search(&dir, &dir, "two", &AtomicBool::new(false), &mut found);
    assert_eq!(found, ["a.txt:2: Two"]);
    let part = read_lines(&dir.join("a.txt"), 2, 1).unwrap();
    assert!(part.starts_with("Two\n[lines 2 to 2 of 3"), "{part}");
    assert_eq!(list(&dir).unwrap(), "a.txt\nnode_modules/");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[cfg(unix)]
#[test]
fn commands_report_output_failure_and_time() {
    let (dir, go) = (folder("run"), AtomicBool::new(false));
    let long = Duration::from_secs(20);
    assert_eq!(run("echo hi; echo err >&2", &dir, None, &go, long).unwrap(), "hi\nerr");
    assert!(
        run("echo no; exit 3", &dir, None, &go, long).unwrap_err().starts_with("Exit code 3\nno")
    );
    assert!(
        run("sleep 30", &dir, None, &go, Duration::from_millis(200))
            .unwrap_err()
            .contains("too long")
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

#[cfg(target_os = "macos")]
#[test]
fn a_sandboxed_command_writes_in_the_folder_only() {
    let sandbox_env = [(aether_core::SANDBOX_ENV.to_string(), "offline".to_string())];
    let (dir, go) = (folder("sandbox"), AtomicBool::new(false));
    let git = aether_core::command("git").args(["init", "-q"]).current_dir(&dir).status().unwrap();
    assert!(git.success());
    let sandbox = Sandbox::new(&sandbox_env, &dir).unwrap();
    let go = |command: &str| run(command, &dir, Some(&sandbox), &go, Duration::from_secs(20));
    assert_eq!(go("echo hi > a.txt; cat a.txt").unwrap(), "hi");
    let outside = aether_core::home_dir().join(format!(".aether-sandbox-{}", std::process::id()));
    assert!(go(&format!("touch '{}'", outside.display())).is_err());
    assert!(!outside.exists());
    go("git add a.txt").unwrap();
    assert!(go("echo x > .git/hooks/pre-commit").is_err());
    assert!(go("mv .git other").is_err());
    std::fs::remove_dir_all(&dir).unwrap();
}

/// Answers each request with the next of `replies`, as a model server would.
fn server(replies: Vec<Vec<Value>>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}/v1", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for reply in replies {
            let (mut socket, _) = listener.accept().unwrap();
            let (mut got, mut buf) = (Vec::new(), [0u8; 4096]);
            loop {
                let n = socket.read(&mut buf).unwrap();
                got.extend_from_slice(&buf[..n]);
                let text = String::from_utf8_lossy(&got).to_lowercase();
                let Some((head, body)) = text.split_once("\r\n\r\n") else { continue };
                let length = head.lines().find_map(|l| l.strip_prefix("content-length: "));
                if n == 0 || body.len() >= length.and_then(|l| l.parse().ok()).unwrap_or(0) {
                    break;
                }
            }
            let events: String = reply
                .iter()
                .map(|delta| format!("data: {}\n\n", json!({"choices": [{"delta": delta}]})))
                .collect();
            let head = "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close";
            write!(socket, "{head}\r\ncontent-length: {}\r\n\r\n{events}", events.len()).unwrap();
        }
    });
    base
}

fn driver(
    base: String,
    cwd: &Path,
    access: AccessMode,
    tx: UnboundedSender<Update>,
) -> LocalDriver {
    let settings = aether_core::Settings::default();
    let opts = DriverStartOptions {
        binary: base,
        model: "test".into(),
        access,
        ..DriverStartOptions::for_provider(&settings, aether_core::Provider::LocalAgent, cwd)
    };
    LocalDriver::spawn(opts, tx)
}

fn write_call() -> Vec<Value> {
    let args = json!({"path": "src/new.txt", "content": "made here"}).to_string();
    vec![json!({"tool_calls": [{"index": 0, "id": "c1",
        "function": {"name": "write_file", "arguments": args}}]})]
}

/// Everything up to the turn's end, answering each ask with `answer`.
fn turn(driver: &mut LocalDriver, rx: &mut Updates, answer: Answer) -> Vec<Update> {
    driver.prompt("make it".into(), vec![]);
    let mut seen = Vec::new();
    while let Some(update) = futures::executor::block_on(rx.next()) {
        if let Update::Ask { id, .. } = &update {
            driver.answer(*id, answer.clone());
        }
        let last = matches!(update, Update::Final(_));
        seen.push(update);
        if last {
            break;
        }
    }
    seen
}

type Updates = futures::channel::mpsc::UnboundedReceiver<Update>;

#[test]
fn a_turn_writes_a_file_then_answers() {
    let dir = folder("turn");
    let base = server(vec![write_call(), vec![json!({"content": "All done"})]]);
    let (tx, mut rx) = futures::channel::mpsc::unbounded();
    let mut driver = driver(base, &dir, AccessMode::AutoEdit, tx);
    let seen = turn(&mut driver, &mut rx, Answer::Deny);
    assert!(!seen.iter().any(|u| matches!(u, Update::Ask { .. } | Update::Error(_))), "{seen:?}");
    assert!(seen.iter().any(|u| matches!(u, Update::Delta(t) if t == "All done")));
    assert_eq!(std::fs::read_to_string(dir.join("src/new.txt")).unwrap(), "made here");
    let roles: Vec<Value> =
        driver.state.guard().messages.iter().map(|m| m["role"].clone()).collect();
    assert_eq!(roles, ["system", "user", "assistant", "tool", "assistant"]);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_declined_write_changes_nothing() {
    let dir = folder("deny");
    let base = server(vec![write_call(), vec![json!({"content": "Fine"})]]);
    let (tx, mut rx) = futures::channel::mpsc::unbounded();
    let mut driver = driver(base, &dir, AccessMode::Ask, tx);
    let seen = turn(&mut driver, &mut rx, Answer::DenyWith("not now".into()));
    assert!(seen.iter().any(|u| matches!(u, Update::Ask { .. })));
    assert!(seen.iter().any(|u| matches!(u, Update::Tool(row)
        if row.status == aether_core::ToolStatus::Denied)));
    assert!(!dir.join("src").exists());
    assert!(driver.state.guard().messages[3]["content"].as_str().unwrap().contains("not now"));
    std::fs::remove_dir_all(&dir).unwrap();
}
