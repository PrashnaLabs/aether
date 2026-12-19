use super::*;

#[test]
fn settings_page_single_column_preserves_structure() {
    let page = SettingsPage::new("Agents").fill().child(div());
    assert!(page.sidebar.is_none());
    assert!(page.fill);
    assert_eq!(page.children.len(), 1);
}

#[test]
fn settings_page_supports_sidebar_slot() {
    let page = SettingsPage::new("Appearance")
        .sidebar(div().id("test-sidebar"))
        .subtitle("Manage preferences")
        .action(div())
        .child(div());
    assert!(page.sidebar.is_some());
    assert_eq!(page.subtitle.as_deref(), Some("Manage preferences"));
    assert_eq!(page.actions.len(), 1);
    assert_eq!(page.children.len(), 1);
}
