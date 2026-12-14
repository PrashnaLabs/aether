use aether_core::Provider;
use aether_driver::ProviderProbe;

use super::*;

#[test]
fn each_cli_reads_its_state() {
    assert_eq!(setup_state(Provider::Codex, None), None);
    let missing = ProviderProbe::default();
    assert_eq!(setup_state(Provider::Codex, Some(&missing)).unwrap(), "Not installed");
    assert!(
        setup_state(Provider::Antigravity, Some(&missing)).unwrap().contains("antigravity.google")
    );
    let signed_out = ProviderProbe {
        installed: true,
        degraded: Some("Not signed in. Run codex login".into()),
        ..Default::default()
    };
    assert_eq!(
        setup_state(Provider::Codex, Some(&signed_out)).unwrap(),
        "Not signed in. Run codex login"
    );
    let ready =
        ProviderProbe { installed: true, version: Some("1.2.0".into()), ..Default::default() };
    assert_eq!(setup_state(Provider::Codex, Some(&ready)).unwrap(), "Ready · 1.2.0");
}

#[test]
fn npm_clis_have_install_commands() {
    for p in [Provider::Claude, Provider::Codex, Provider::OpenCode, Provider::Pi] {
        assert!(install_command(p).unwrap().starts_with("npm install -g "));
    }
    assert_eq!(install_command(Provider::Antigravity), None);
}

mod shown {
    use aether_driver::ProviderProbe;
    use gpui_kit::TestAppContext;

    use crate::app::{Agent, CLIS, ChatApp, Settings};

    #[gpui_kit::test]
    fn the_card_waits_for_every_check_and_stays_dismissed(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let window = cx.add_window(|window, cx| {
            ChatApp::with_state(
                Agent::new().unwrap(),
                Settings::default(),
                None,
                None,
                false,
                window,
                cx,
            )
        });
        window
            .update(cx, |app, _, _| {
                app.probes.clear();
                assert!(!app.setup_shown(), "not while checking");
                for p in CLIS {
                    app.probes.insert(p, ProviderProbe::default());
                }
                assert!(app.setup_shown(), "nothing is installed");
                let ready = ProviderProbe { installed: true, ..Default::default() };
                app.probes.insert(CLIS[1], ready);
                assert!(!app.setup_shown(), "one agent is ready");
                app.probes.insert(CLIS[1], ProviderProbe::default());
                app.settings.setup_seen = true;
                assert!(!app.setup_shown(), "dismissed");
                app.setup_open = true;
                assert!(app.setup_shown(), "asked for");
            })
            .unwrap();
    }
}
