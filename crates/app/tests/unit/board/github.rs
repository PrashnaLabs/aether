use super::*;

#[test]
fn issues_already_on_the_board_are_skipped() {
    let json = r#"[
        {"number": 7, "title": "Crash on start", "body": "It crashes.", "url": "https://github.com/o/r/issues/7"},
        {"number": 9, "title": "Typo", "body": "", "url": "https://github.com/o/r/issues/9"}
    ]"#;
    let have = BoardCard {
        id: 1,
        title: "#9 Typo".into(),
        body: String::new(),
        col: Col::Todo,
        position: 0.,
        chats: Vec::new(),
        project: "/p".into(),
        updated_at: 0,
        by_agent: false,
        labels: vec!["gh:9".into()],
        blocked_by: Vec::new(),
        notes: Vec::new(),
        author: String::new(),
    };
    let cards = issue_cards(json, &[&have]).unwrap();
    assert_eq!(
        cards,
        [(
            "#7 Crash on start".to_string(),
            "It crashes.\n\nhttps://github.com/o/r/issues/7".to_string(),
            "gh:7".to_string()
        )]
    );
    assert!(issue_cards("not json", &[]).is_err());
}

#[test]
fn checks_are_counted_and_the_failing_run_found() {
    let json = r#"{"number": 12, "url": "https://github.com/o/r/pull/12", "state": "OPEN",
        "statusCheckRollup": [
            {"__typename": "CheckRun", "name": "lint", "status": "COMPLETED", "conclusion": "SUCCESS", "detailsUrl": ""},
            {"__typename": "CheckRun", "name": "test", "status": "COMPLETED", "conclusion": "FAILURE",
             "detailsUrl": "https://github.com/o/r/actions/runs/4242/job/99"},
            {"__typename": "CheckRun", "name": "build", "status": "IN_PROGRESS", "conclusion": "", "detailsUrl": ""},
            {"__typename": "StatusContext", "context": "deploy", "state": "ERROR", "targetUrl": "https://ci.example"}
        ]}"#;
    let pr = parse_pr(json).unwrap();
    assert_eq!((pr.number, pr.passed, pr.pending), (12, 1, 1));
    assert_eq!(pr.failed, ["test", "deploy"]);
    assert_eq!(pr.failed_run.as_deref(), Some("4242"));
    assert_eq!(pr.summary(), "#12 open · 2 failed, 1 running, 1 passed");
    let quiet = PrInfo { number: 3, state: "MERGED".into(), ..PrInfo::default() };
    assert_eq!(quiet.summary(), "#3 merged");
}

#[test]
fn the_fix_request_keeps_the_logs_end() {
    let pr = PrInfo { number: 5, failed: vec!["test".into()], ..PrInfo::default() };
    let log: String = (1..=200).map(|n| format!("l{n}\n")).collect();
    let prompt = ci_prompt(&pr, &log);
    assert!(prompt.starts_with("CI failed on pull request #5 (test)."));
    assert!(prompt.contains("\nl121\n") && prompt.contains("\nl200\n```"));
    assert!(!prompt.contains("\nl120\n"));
}

#[test]
fn open_review_comments_become_a_quoted_request() {
    let url = "https://github.com/o/r/pull/12";
    let args = comments_args(url).unwrap();
    assert!(args.contains(&"--raw-field=owner=o".to_string()));
    assert!(args.contains(&"--field=number=12".to_string()));
    assert!(comments_args("https://github.com/o/r").is_none());

    let json = r#"{"data": {"repository": {"pullRequest": {
        "reviews": {"nodes": [{"author": {"login": "ada"}, "body": "Nearly there"}, {"author": null, "body": ""}]},
        "comments": {"nodes": []},
        "reviewThreads": {"nodes": [
            {"isResolved": true, "path": "a.rs", "line": 1, "comments": {"nodes": [{"author": {"login": "ada"}, "body": "done"}]}},
            {"isResolved": false, "path": "b.rs", "line": 7, "comments": {"nodes": [{"author": {"login": "bob"}, "body": "Leaks\nhere"}]}}
        ]}}}}}"#;
    let prompt = comments_prompt(url, json).unwrap().unwrap();
    assert!(prompt.contains("> b.rs:7\n> bob: Leaks\n> here\n> \n> ada: Nearly there"), "{prompt}");
    assert!(!prompt.contains("a.rs"));
    let empty = r#"{"data": {"repository": {"pullRequest": {}}}}"#;
    assert_eq!(comments_prompt(url, empty), Ok(None));
}
