use super::*;

#[test]
fn codex_cache_seeds_missing_windows() {
    let path = env::temp_dir().join(format!(
        "aether-model-windows-{}.json",
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
    ));
    let mut settings = Settings::default();
    settings.model_windows.insert("learned".into(), 123);
    seed_model_windows(&mut settings, &path);
    fs::write(&path, r#"{"models":[{"slug":"learned","context_window":999},{"slug":"fresh","context_window":272000}]}"#).unwrap();
    seed_model_windows(&mut settings, &path);
    assert_eq!(settings.model_windows.get("learned"), Some(&123));
    assert_eq!(settings.model_windows.get("fresh"), Some(&272_000));
    fs::write(&path, "invalid").unwrap();
    seed_model_windows(&mut settings, &path);
    assert_eq!(settings.model_windows.len(), 2);
    fs::remove_file(path).unwrap();
}
