use super::*;

#[test]
fn browser_shortcuts_only_accept_tab_cycle_messages() {
    assert_eq!(parse_ipc_message("aether:previous-tab"), Some(IpcMessage::CycleTab(true)));
    assert_eq!(parse_ipc_message("aether:next-tab"), Some(IpcMessage::CycleTab(false)));
    assert_eq!(parse_ipc_message("aether:quit"), None);
    assert_eq!(parse_ipc_message(""), None);
}

fn url(raw: &str) -> Option<String> {
    match resolve_address(raw)? {
        AddressTarget::Url(url) => Some(url),
        AddressTarget::Search(_) => None,
    }
}

#[test]
fn devtools_are_gated_to_debug_builds() {
    // Test builds are debug builds: devtools on here, off in release.
    assert_eq!(devtools_enabled(), cfg!(debug_assertions));
    assert!(devtools_enabled());
}

#[test]
fn schemes_pass_through() {
    assert_eq!(url("https://example.com/a"), Some("https://example.com/a".into()));
    assert_eq!(url("http://example.com/a"), Some("http://example.com/a".into()));
    assert_eq!(url("about:blank"), Some("about:blank".into()));
}

#[test]
fn dangerous_schemes_become_searches() {
    for raw in [
        "file:///tmp/x.html",
        "data:text/html,<script>alert(1)</script>",
        "mailto:a@b.c",
        "javascript:alert(1)",
        "ftp://example.com/x",
        "vscode://file/tmp",
    ] {
        assert!(matches!(resolve_address(raw), Some(AddressTarget::Search(_))), "{raw}");
    }
}

#[test]
fn only_web_pages_are_navigable() {
    assert!(navigable("https://example.com"));
    assert!(navigable("http://example.com"));
    assert!(navigable("about:blank"));
    assert!(!navigable("file:///tmp/x.html"));
    assert!(!navigable("data:text/html,hi"));
    assert!(!navigable("javascript:alert(1)"));
    assert!(!navigable("mailto:a@b.c"));
}

#[test]
fn hosts_get_a_guessed_scheme() {
    assert_eq!(url("example.com"), Some("https://example.com".into()));
    assert_eq!(url("localhost:3000"), Some("http://localhost:3000".into()));
    assert_eq!(url("127.0.0.1:8080/x"), Some("http://127.0.0.1:8080/x".into()));
}

#[test]
fn everything_else_is_a_search() {
    assert_eq!(resolve_address("rust gpui"), Some(AddressTarget::Search("rust gpui".into())));
    assert_eq!(resolve_address("hello"), Some(AddressTarget::Search("hello".into())));
    assert_eq!(resolve_address("   "), None);
}

#[test]
fn search_urls_are_encoded() {
    assert_eq!(search_url("a b&c"), "https://www.google.com/search?q=a+b%26c");
}

#[test]
fn https_is_hidden_in_the_address_bar() {
    assert_eq!(display_url("https://example.com"), "example.com");
    assert_eq!(display_url("http://example.com"), "http://example.com");
}

#[test]
fn ipc_messages_decode_shortcuts_and_location_changes() {
    assert_eq!(parse_ipc_message("aether:previous-tab"), Some(IpcMessage::CycleTab(true)));
    assert_eq!(parse_ipc_message("aether:next-tab"), Some(IpcMessage::CycleTab(false)));
    assert_eq!(parse_ipc_message("aether:location-changed"), Some(IpcMessage::LocationChanged));
    assert_eq!(parse_ipc_message("aether:other"), None);
}

#[test]
fn a_picked_element_is_read_clipped_and_fenced() {
    let raw = r##"aether:picked:{"selector": "#a", "text": "Hi", "html": "<b>```` x</b>"}"##;
    let Some(IpcMessage::Picked(picked)) = parse_ipc_message(raw) else { panic!("not a pick") };
    let text = picked_text("https://example.com/", &picked);
    assert!(text.starts_with("The element I picked on https://example.com/:"), "{text}");
    // the page's own backticks can't close the fence
    assert_eq!(text.matches("`````").count(), 2, "{text}");
    assert!(text.contains("selector: #a\ntext: Hi\n\n<b>"), "{text}");

    let long = Picked { html: "x".repeat(PICK_CAP), ..Picked::default() };
    assert!(picked_text("https://example.com/", &long).len() < 4000);
    assert_eq!(parse_ipc_message("aether:pick-canceled"), Some(IpcMessage::PickCanceled));
    assert_eq!(parse_ipc_message("aether:picked:nope"), None);
    let huge = format!("aether:picked:{{\"html\": \"{}\"}}", "x".repeat(PICK_CAP));
    assert_eq!(parse_ipc_message(&huge), None);
}

#[test]
fn same_url_normalizes_root_slash_and_origin_case() {
    assert!(same_url("https://example.com", "https://example.com/"));
    assert!(same_url("HTTPS://Example.COM", "https://example.com/"));
    assert!(same_url("https://example.com?q=1", "https://example.com/?q=1"));
    assert!(same_url("https://example.com#top", "https://example.com/#top"));
    assert!(!same_url("https://example.com/a", "https://example.com/a/"));
    assert!(!same_url("https://example.com/a", "https://example.com/b"));
}

#[gpui_kit::test]
fn browser_open_url_clears_error_and_ignores_stale_events(cx: &mut gpui_kit::TestAppContext) {
    cx.update(gpui_kit::init);
    let window = cx.add_window(Browser::new);
    window
        .update(cx, |b, _, cx| {
            // Simulate a prior failed Host::create; a new navigation must clear error.
            b.error = Some("boom".into());
            b.go("example.com", cx);
            assert_eq!(b.error, None);
            assert_eq!(b.url, "https://example.com");
            assert!(b.loading);

            // Normalized root URL from native webview must complete the load.
            b.queue.borrow_mut().push_back(Native::Started("https://example.com/".into()));
            b.queue.borrow_mut().push_back(Native::Finished("https://example.com/".into()));
            b.drain(cx);
            assert!(!b.loading);
            assert_eq!(b.url, "https://example.com/");

            // Redirected URL from open_url must also complete instead of spinning forever.
            b.go("short.example/go", cx);
            assert!(b.loading);
            b.queue.borrow_mut().push_back(Native::Started("https://target.example/home".into()));
            b.queue.borrow_mut().push_back(Native::Finished("https://target.example/home".into()));
            b.drain(cx);
            assert!(!b.loading);
            assert_eq!(b.url, "https://target.example/home");

            // Simulate an already-created host via superseded tracking:
            // navigating A -> B discards queued events and ignores late events for A.
            b.superseded.push("https://target.example/home".into());
            b.go("https://next.example/page", cx);
            b.queue.borrow_mut().push_back(Native::Title("Old Title".into()));
            b.queue.borrow_mut().push_back(Native::Finished("https://target.example/home".into()));
            b.drain(cx);
            assert!(b.loading);
            assert_eq!(b.url, "https://next.example/page");
            assert_eq!(b.title, "");

            // Once the new page commits and finishes, loading clears and title updates.
            b.queue.borrow_mut().push_back(Native::Started("https://next.example/page".into()));
            b.queue.borrow_mut().push_back(Native::Title("Next Page".into()));
            b.queue.borrow_mut().push_back(Native::Finished("https://next.example/page".into()));
            b.drain(cx);
            assert!(!b.loading);
            assert_eq!(b.title, "Next Page");
        })
        .unwrap();
}

#[gpui_kit::test]
fn browser_new_window_and_unload_keep_state_clean(cx: &mut gpui_kit::TestAppContext) {
    cx.update(gpui_kit::init);
    let window = cx.add_window(Browser::new);
    window
        .update(cx, |b, window, cx| {
            b.go("https://example.com/page", cx);
            b.queue.borrow_mut().push_back(Native::Finished("https://example.com/page".into()));
            b.drain(cx);

            // Popups (including about:blank and javascript:) must never hijack self.url
            // or set an open_error banner on the current page.
            b.queue.borrow_mut().push_back(Native::NewWindow("about:blank".into()));
            b.queue.borrow_mut().push_back(Native::NewWindow("javascript:alert(1)".into()));
            b.drain(cx);
            assert_eq!(b.url, "https://example.com/page");
            assert_eq!(b.open_error, None);

            // Stop suppresses a late Started for the stopped URL (even with trailing /).
            b.go("example.com", cx);
            b.loading = false;
            b.stopped = true;
            b.queue.borrow_mut().push_back(Native::Started("https://example.com/".into()));
            b.drain(cx);
            assert!(!b.loading);
            assert_eq!(b.url, "https://example.com/");

            // A subsequent link navigation inside the webview re-enables loading.
            b.queue.borrow_mut().push_back(Native::Started("https://example.com/next".into()));
            b.drain(cx);
            assert!(b.loading);
            assert_eq!(b.url, "https://example.com/next");

            // Unload resets all state, including focus_page and sync_address.
            b.focus_page = true;
            b.unload(cx);
            assert!(b.url.is_empty());
            assert!(!b.loading);
            assert!(!b.focus_page);
            assert_eq!(b.pending, None);
            b.show_url(window, cx);
            assert_eq!(b.address.read(cx).value(), "");
        })
        .unwrap();
}

#[gpui_kit::test]
fn browser_link_click_updates_focused_address_bar_without_clobbering_typing(
    cx: &mut gpui_kit::TestAppContext,
) {
    cx.update(gpui_kit::init);
    let window = cx.add_window(Browser::new);
    window
        .update(cx, |b, window, cx| {
            // Simulates open_browser_tab() focusing the address bar right before go().
            b.focus_address(window, cx);
            b.go("https://example.com/from-chat", cx);
            b.show_url(window, cx);
            assert_eq!(b.address.read(cx).value(), "example.com/from-chat");

            // While the user is typing in the focused address bar, a background Started
            // event must not overwrite their input.
            b.address.update(cx, |input, cx| input.set_value("typing...", window, cx));
            b.queue.borrow_mut().push_back(Native::Started("https://example.com/other".into()));
            b.drain(cx);
            b.show_url(window, cx);
            assert_eq!(b.address.read(cx).value(), "typing...");
        })
        .unwrap();
}
