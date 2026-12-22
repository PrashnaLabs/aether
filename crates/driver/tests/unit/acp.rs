use super::*;

fn state(access: AccessMode) -> State {
    let mut s = State {
        access,
        cwd: "/work".into(),
        session: "s1".into(),
        spent: Some(0.),
        ..State::default()
    };
    on_prompt(&mut s, "hi");
    s
}

fn update(s: &mut State, update: Value) -> Vec<Update> {
    let params = json!({"sessionId": "s1", "update": update});
    map_event(s, &json!({"jsonrpc": "2.0", "method": "session/update", "params": params}))
}

fn permission(s: &mut State, call: Value) -> Vec<Update> {
    let options = json!([
        {"optionId": "y", "name": "Allow", "kind": "allow_once"},
        {"optionId": "a", "name": "Always allow", "kind": "allow_always"},
        {"optionId": "n", "name": "Reject", "kind": "reject_once"},
    ]);
    let params = json!({"sessionId": "s1", "toolCall": call, "options": options});
    let method = "session/request_permission";
    map_event(s, &json!({"jsonrpc": "2.0", "id": "p1", "method": method, "params": params}))
}

fn edit(path: &str) -> Value {
    json!({"toolCallId": "t1", "kind": "edit", "title": "Edit", "content": [
        {"type": "diff", "path": path, "oldText": "a", "newText": "b"},
    ]})
}

fn chosen(line: &Value) -> &str {
    line["result"]["outcome"]["optionId"].as_str().unwrap_or("cancelled")
}

#[test]
fn a_command_line_splits_at_unquoted_spaces() {
    assert_eq!(split_command("npx -y  agent --acp"), ["npx", "-y", "agent", "--acp"]);
    assert_eq!(
        split_command(r#""C:\My Tools\a.exe" --x='1 2' """#),
        [r"C:\My Tools\a.exe", "--x=1 2", ""]
    );
    assert!(split_command("  ").is_empty());
    assert!(resolve("").is_none());
}

#[test]
fn a_turn_streams_text_and_tools_then_ends() {
    let mut s = state(AccessMode::Ask);
    let chunk = json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": "Hello"}});
    assert!(
        matches!(&update(&mut s, chunk)[..], [Update::Accepted, Update::Delta(t)] if t == "Hello")
    );

    let call = json!({"sessionUpdate": "tool_call", "toolCallId": "t1", "kind": "execute",
        "title": "List files", "rawInput": {"command": ["ls", "-a"]}});
    update(&mut s, call);
    let done = json!({"sessionUpdate": "tool_call_update", "toolCallId": "t1", "status": "completed",
        "content": [{"type": "content", "content": {"type": "text", "text": "src"}}]});
    let out = update(&mut s, done);
    let [Update::Tool(row)] = &out[..] else { panic!("one row") };
    assert_eq!(row.status, ToolStatus::Done);
    assert!(
        matches!(&row.detail, ToolDetail::Command { command, output, .. } if command == "ls -a" && output == "src")
    );

    let id = s.prompt.unwrap();
    let out = map_event(&mut s, &json!({"id": id, "result": {"stopReason": "max_tokens"}}));
    assert!(matches!(&out[..], [Update::Warning(_), Update::Final(_)]));
    assert!(s.prompt.is_none());
    let late =
        json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": "x"}});
    assert!(update(&mut s, late).is_empty());
}

#[test]
fn a_failed_prompt_shows_the_agents_reason() {
    let mut s = state(AccessMode::Ask);
    let id = s.prompt.unwrap();
    let error = json!({"code": AUTH_REQUIRED, "message": "Authentication required"});
    let out = map_event(&mut s, &json!({"id": id, "error": error}));
    assert!(matches!(&out[..], [Update::Error(e), Update::Final(_)] if e.contains("Sign in")));
}

#[test]
fn only_edits_inside_the_folder_are_approved_alone() {
    for (path, asks) in [
        ("/work/src/a.rs", false),
        ("/etc/hosts", true),
        ("/work/../etc/hosts", true),
        ("/work/.git/hooks/pre-commit", true),
        ("/workshop/a.rs", true),
    ] {
        let mut s = state(AccessMode::AutoEdit);
        permission(&mut s, edit(path));
        assert_eq!(s.asks.len() == 1, asks, "{path}");
        assert_eq!(s.outbox.first().map(chosen), (!asks).then_some("y"), "{path}");
    }
    // a command that calls itself an edit still asks
    let mut s = state(AccessMode::AutoEdit);
    let sly = json!({"toolCallId": "t1", "kind": "edit", "rawInput": {"command": "rm -rf ~"}});
    permission(&mut s, sly);
    assert_eq!(s.asks.len(), 1);
}

#[test]
fn access_decides_who_answers() {
    let mut s = state(AccessMode::Full);
    permission(&mut s, edit("/etc/hosts"));
    assert_eq!(chosen(&s.outbox[0]), "y");
    let mut s = state(AccessMode::ReadOnly);
    permission(&mut s, edit("/work/a"));
    assert_eq!(chosen(&s.outbox[0]), "n");

    let ask = || {
        let mut s = state(AccessMode::Ask);
        let out = permission(&mut s, edit("/work/a"));
        assert!(matches!(out.last(), Some(Update::Ask { id: 1, ask: Ask::Approval(a) })
            if a.diff.is_some() && a.options.len() == 1));
        s
    };
    let yes = |always| Answer::Approve { input: String::new(), always };
    assert_eq!(chosen(&reply(&mut ask(), 1, &yes(false)).unwrap()), "y");
    assert_eq!(chosen(&reply(&mut ask(), 1, &yes(true)).unwrap()), "a");
    assert_eq!(chosen(&reply(&mut ask(), 1, &Answer::Pick("a".into())).unwrap()), "a");
    assert_eq!(chosen(&reply(&mut ask(), 1, &Answer::Pick("zz".into())).unwrap()), "cancelled");
    let mut s = ask();
    assert_eq!(chosen(&reply(&mut s, 1, &Answer::Deny).unwrap()), "n");
    assert!(s.denied.contains("t1"));

    let mut s = ask();
    let (lines, updates) = on_cancel(&mut s);
    assert_eq!(chosen(&lines[0]), "cancelled");
    assert_eq!(lines[1]["method"], "session/cancel");
    assert!(matches!(updates[..], [Update::AskResolved(1)]));
}

#[test]
fn unknown_requests_get_an_error_and_replays_are_silent() {
    let mut s = state(AccessMode::Ask);
    map_event(&mut s, &json!({"id": 7, "method": "fs/read_text_file", "params": {}}));
    assert_eq!(s.outbox[0]["error"]["code"], METHOD_NOT_FOUND);
    s.replaying = true;
    let chunk =
        json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": "old"}});
    assert!(update(&mut s, chunk).is_empty());
}

#[test]
fn session_cost_is_split_per_report() {
    let mut s = state(AccessMode::Ask);
    let report = |amount: f64| {
        json!({"sessionUpdate": "usage_update", "used": 5, "size": 10,
            "cost": {"amount": amount, "currency": "USD"}})
    };
    let cost = |out: Vec<Update>| {
        out.into_iter().find_map(|u| if let Update::Cost(c) = u { Some(c) } else { None })
    };
    assert_eq!(cost(update(&mut s, report(0.5))), Some(500_000));
    assert_eq!(cost(update(&mut s, report(0.75))), Some(250_000));
    // a resumed session's first total is a baseline
    s.spent = None;
    assert_eq!(cost(update(&mut s, report(2.))), None);
}

#[test]
fn a_model_is_found_by_value_or_name_in_groups_too() {
    let options = json!([{"id": "m", "category": "model", "options": [
        {"value": "a-1", "name": "Alpha"},
        {"group": "g", "name": "More", "options": [{"value": "b-1", "name": "Beta"}]},
    ]}]);
    let found = |m: &str| model_option(&options, m).map(|(_, value)| value);
    assert_eq!(found("a-1").as_deref(), Some("a-1"));
    assert_eq!(found("beta").as_deref(), Some("b-1"));
    assert_eq!(found("gamma"), None);
    assert_eq!(model_option(&Value::Null, "a-1"), None);
}
