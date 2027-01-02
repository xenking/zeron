//! Regression tests for the Luau shell shared with the native Jcode host.
use std::path::PathBuf;

fn ui_dir() -> PathBuf {
    std::env::var_os("ZERON_ZGX_TEST_UI")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../ui"))
}

mod archived_list;
mod chat_drop;
mod chat_paste;
mod chat_window;
mod composer_tray;
mod design_lint;
mod dictation;
mod full_screen_titlebar;
mod hover_cards;
mod leftovers;
mod mention_ellipsis_a11y;
mod onboarding_continue_ink;
mod pointer_cursor;
mod reload;
mod scroll_torture;
mod sidebar_row_ink;
mod streaming_cost;
mod streaming_veil_replay;
mod submenu_corridor;
mod syntax;
mod thought_streaming;
mod ui_errors;
mod v0327_luau_stability;
