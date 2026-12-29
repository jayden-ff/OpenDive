#![cfg(windows)]
use opendive_core::{AppConfig, ProviderKind, Uuid};
use std::{fs, process::Command};

#[test]
fn unavailable_model_stops_model_work_but_not_local_actions() {
    let root = std::env::temp_dir().join(format!("opendive-model-{}", Uuid::new_v4()));
    let dir = root.join("OpenDive");
    fs::create_dir_all(&dir).unwrap();
    let mut config = AppConfig::default();
    config.provider = ProviderKind::OpenAiByok;
    config.model = "offline-test".into();
    // Without a key OpenAI itself is never contacted. An own server may need no key.
    for (key, server, expected) in [
        ("", "", "Settings"),
        ("fixture", "http://127.0.0.1:1/v1", "Network"),
    ] {
        config.byok.openai_base_url = server.into();
        config.byok.openai_api_key = key.into();
        fs::write(
            dir.join("config.json"),
            serde_json::to_vec(&config).unwrap(),
        )
        .unwrap();
        let run = |request: &str| {
            Command::new(env!("CARGO_BIN_EXE_opendive"))
                .env("APPDATA", &root)
                .env("NO_PROXY", "127.0.0.1")
                .args(["run", request, "--provider", "openai", "--no-cursor"])
                .output()
                .unwrap()
        };
        // A key press needs no model, so a missing one must not hold it back.
        let local = run("Press escape");
        assert!(
            local.status.success(),
            "a local action needs no model: {}{}",
            String::from_utf8_lossy(&local.stdout),
            String::from_utf8_lossy(&local.stderr)
        );
        let output = run("Summarize what is on the screen");
        let trace = String::from_utf8_lossy(&output.stdout);
        assert!(!output.status.success());
        assert!(
            trace.contains(expected),
            "expected {expected}, got {trace}{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(!trace.contains("(ToolCall)"));
    }
    fs::remove_dir_all(root).unwrap();
}
