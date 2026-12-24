//! The files that v1.15.0 left on disk are read and saved with the same
//! format (SPEC 41). `tests/fixtures/v1.15.0` holds what it wrote.

use serde_json::Value;

/// `saved` holds exactly what `text` does.
fn same(text: &str, saved: &str) {
    let parse = |text: &str| serde_json::from_str::<Value>(text).expect("json");
    assert_eq!(parse(text), parse(saved));
}

macro_rules! fixture {
    ($name:literal) => {
        include_str!(concat!("../tests/fixtures/v1.15.0/", $name))
    };
}

#[test]
fn the_session() {
    let text = fixture!("session.json");
    let file = crate::restore::model::parse(text).expect("session");
    assert!(!file.tabs.is_empty());
    same(text, &crate::restore::model::to_json(&file));
}

#[test]
fn the_history_and_the_statistics() {
    let text = fixture!("history.json");
    let history = crate::history::History::from_json(text, 100).expect("history");
    same(text, &history.to_json());
    let text = fixture!("stats.json");
    let stats = crate::history::stats::Stats::from_json(text).expect("stats");
    same(text, &stats.to_json());
    let text = fixture!("ai_usage.json");
    let usage = crate::history::ai_usage::AiStats::from_json(text).expect("usage");
    same(text, &usage.to_json());
}

#[test]
fn the_state_and_the_recent_files() {
    let text = fixture!("state.json");
    let state = crate::app_state::AppState::parse(text);
    assert!(state.welcome_seen);
    same(text, &serde_json::to_string(&state).expect("state"));
    let text = fixture!("quick-open.json");
    let file: crate::project::recent::QuickOpenFile = serde_json::from_str(text).expect("recent");
    same(text, &serde_json::to_string(&file).expect("recent"));
}

#[test]
fn the_configuration() {
    let text = fixture!("config.json");
    let dir = crate::persist::temp_dir("compat-config");
    let paths = crate::config::paths::Paths {
        config_dir: dir.clone(),
        data_dir: dir.join("data"),
    };
    std::fs::write(dir.join("config.json"), text).expect("write");
    let (settings, warnings) = crate::config::load(&paths).expect("config");
    let _ = std::fs::remove_dir_all(&dir);
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(settings.config.profiles.len(), 1);

    // A change writes that key and leaves the rest as it was.
    let patch = crate::config::patch::ConfigPatch::Set {
        path: crate::config::patch::parse_path("ui_scale"),
        value: Value::from(1.05),
    };
    let saved = crate::config::patch::apply_to_text(Some(text), &[patch]).expect("patch");
    same(text, &saved);
}
