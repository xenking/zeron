//! Pointer and keyboard interaction in the original composer, including two
//! accounts for the same provider and simultaneous quota windows.
use super::*;
use crate::harness::decisions::tests::native::{publish, window};
use crate::ui_tests::capture;

fn sample(state: &mut Value) {
    let j = &mut state["j"];
    j["capabilities"] = json!([
        "routing_v1",
        "runtime_info",
        "route_pin_v1",
        "draft_model_catalog",
        "route_pin_settings_v1"
    ]);
    j["model"] = json!("gpt-5.4");
    j["provider"] = json!("OpenAI");
    j["account"] = json!("Personal");
    j["serving_account"] = json!("openai:Personal");
    j["models"] = json!([
        "claude-opus-5-6",
        "claude-sonnet-4-6",
        "gpt-5.4",
        "gpt-5.3-codex",
        "gemini-3.1-pro",
        "claude-haiku-4-5"
    ]);
    let mut routes = Vec::new();
    for (provider, account, ids) in [
        ("Anthropic", "claude:Studio", &[0usize, 1, 5][..]),
        ("OpenAI", "openai:Team", &[2usize, 3][..]),
        ("OpenAI", "openai:Personal", &[2usize, 3][..]),
        ("Anthropic", "claude:Research", &[1usize, 5][..]),
        ("Google", "google:Google", &[4usize][..]),
    ] {
        for i in ids {
            routes.push(json!({"model":j["models"][*i], "provider":provider,
                "account":account,"api_method":"native","available":true,
                "reasoning_efforts":["low","medium","high","xhigh"]}));
        }
    }
    j["routes"] = json!(routes);
    j["speed"] = json!("standard");
    j["speed_options"] = runtime()["speed_options"].clone();
    j["effort"] = json!("high");
    j["routing"] = json!({"mode":"auto","accounts":[
        {"id":"claude:Studio","windows":[{"window":"1w","unit":"percent","used":17}]},
        {"id":"openai:Team","windows":[
            {"window":"5h","unit":"percent","used":79,"resets_at":4103700000_i64},
            {"window":"1w","unit":"tokens","limit":50000,"used":49609,"resets_at":4103750000_i64}]},
        {"id":"openai:Personal","windows":[
            {"window":"5h","unit":"percent","used":8,"resets_at":4103700000_i64},
            {"window":"1w","unit":"percent","used":32,"resets_at":4103750000_i64}]},
        {"id":"claude:Research","windows":[{"window":"5h","unit":"percent","used":66}]},
        {"id":"google:Google","windows":[]}
    ]});
}

#[test]
fn sources_filter_first_and_bind_all_four_fields_only_on_selection() {
    window(|app, state, trace| {
        sample(state);
        publish(app, state);
        app.click("#composer-model");
        app.frames(36);
        assert_eq!(app.error(), None);
        capture(app, "picker-accounts", 1320, 846);
        let text = app.texts().join(" ");
        for expect in ["Team", "Personal", "68%", "83%", "<1%", "High"] {
            assert!(text.contains(expect), "Missing {expect} in {text}");
        }
        assert!(app.host.run_command("theme"));
        app.frames(32);
        capture(app, "picker-accounts-light", 1320, 846);
        app.fill("#model-sources", "Team");
        app.frames(8);
        assert!(app.find(r#"role:tab "Personal""#).is_none());
        app.click(r#"role:tab "Team""#);
        app.frames(10);
        assert!(!app.tree().contains("Opus 5.6"));
        assert!(
            !app.tree()
                .lines()
                .any(|l| l.contains("Effort ·") && !l.contains("hidden"))
        );
        let writes = || {
            trace
                .borrow()
                .iter()
                .filter(|v| {
                    matches!(
                        v["arg"]["kind"].as_str(),
                        Some("set_model" | "route" | "effort" | "speed")
                    )
                })
                .count()
        };
        assert_eq!(writes(), 0);
        app.click(r#"role:option "GPT-5.3 Codex""#);
        app.frames(12);
        assert_eq!(writes(), 1);
        let events = trace.borrow();
        let arg = &events.iter().find(|v| v["arg"]["kind"] == "route").unwrap()["arg"];
        assert_eq!(arg["model"], "gpt-5.3-codex");
        assert_eq!(arg["observed_model"], "gpt-5.4");
        assert_eq!(arg["account"], "openai:Team");
        assert_eq!(arg["provider"], "OpenAI");
        assert_eq!(arg["api_method"], "native");
    })
}

#[test]
fn route_popup_reads_every_window_and_only_offers_current_settings() {
    window(|app, state, trace| {
        sample(state);
        let viewport = app.ui.runtime.signal((802., 610.));
        app.host.window_size(viewport);
        app.ui.scene.borrow_mut().resize(802., 610.);
        publish(app, state);
        app.frames(36);
        app.click("#composer-model");
        app.frames(34);
        capture(app, "picker-narrow", 802, 610);
        app.click(r#"role:radio "Effort · Extra high""#);
        app.frames(8);
        app.click("#model-picker-fast");
        app.frames(8);
        assert!(trace.borrow().iter().any(|v| v["arg"]["effort"] == "xhigh"));
        assert!(trace.borrow().iter().any(|v| v["arg"]["mode"] == "fast"));
        app.click("#model-picker-account");
        app.frames(36);
        capture(app, "picker-limits", 802, 610);
        let text = app.texts().join(" ");
        for expected in [
            "21% left",
            "391 left / 50000",
            "68% left",
            "92% left",
            "Team",
            "Personal",
            "Auto account",
        ] {
            assert!(text.contains(expected), "Missing {expected} in {text}");
        }
        assert!(
            !app.tree()
                .lines()
                .any(|l| l.contains("#model-sources") && !l.contains("hidden")),
            "{}",
            app.tree()
        );
        assert!(
            !trace
                .borrow()
                .iter()
                .any(|v| v["arg"]["kind"] == "route" || v["op"] == "send")
        );
        app.keys("Escape");
        app.frames(32);
        state["j"]["route_pin"] = json!({"model":"gpt-5.4","provider":"OpenAI",
            "api_method":"native","account":"openai:Personal","scope":"server"});
        publish(app, state);
        app.frames(20);
        assert!(app.find("#composer-effort").is_none());
        app.click("#composer-model");
        app.frames(28);
        app.click(r#"role:option "GPT-5.3 Codex""#);
        app.frames(8);
        assert!(
            !app.tree()
                .lines()
                .any(|l| l.contains("#model-picker-fast") && !l.contains("hidden"))
        );
        assert!(
            !trace
                .borrow()
                .iter()
                .any(|v| v["arg"]["kind"] == "set_model")
        );
    })
}

#[test]
fn provider_balances_refresh_in_place_only_after_a_click() {
    window(|app, state, trace| {
        sample(state);
        state["j"]["account_usage_available"] = json!(true);
        state["j"]["routing"]["accounts"][1]["windows"] = json!([]);
        publish(app, state);
        app.click("#composer-routing");
        app.frames(36);
        let requests = || {
            trace
                .borrow()
                .iter()
                .filter(|v| v["arg"]["kind"] == "refresh_account_usage")
                .count()
        };
        assert_eq!(requests(), 0);
        app.click("#route-refresh-usage");
        app.frames(8);
        assert_eq!(requests(), 1);
        state["j"]["account_usage_loading"] = json!(true);
        publish(app, state);
        app.frames(8);
        assert!(app.texts().join(" ").contains("Refreshing"));
        app.click("#route-refresh-usage");
        app.frames(8);
        assert_eq!(requests(), 1);
        state["j"]["account_usage_loading"] = json!(false);
        state["j"]["account_windows"] = json!({
            "openai:Personal":[{"window":"5h","unit":"percent","used":37},
                {"window":"1w","unit":"percent","used":96,"resets_at":12}],
            "openai:Team":[{"window":"5h","unit":"percent","used":24}]
        });
        publish(app, state);
        app.frames(38);
        capture(app, "picker-refreshed", 1320, 846);
        assert_eq!(app.error(), None);
        let text = app.texts().join(" ");
        for label in ["63% left", "76% left"] {
            assert!(text.contains(label), "Missing {label} in {text}");
        }
        for old in ["92% left", "68% left", "4% left", "Quota unknown"] {
            assert!(!text.contains(old), "Stale {old} in {text}");
        }
        assert_eq!(requests(), 1);
        assert!(
            !trace
                .borrow()
                .iter()
                .any(|v| v["op"] == "send" || v["arg"]["kind"] == "route")
        );
    });
}

#[test]
fn route_descriptions_never_expose_contact_details_in_the_menu_or_ax_tree() {
    window(|app, state, _| {
        sample(state);
        let address = "person@example.invalid";
        let j = &mut state["j"];
        j["routes"][3]["api_method"] = json!(format!("openai-oauth@{address}"));
        j["routes"][3]["account"] = json!(format!("openai:{address}"));
        j["routes"][3]["detail"] = json!(format!("Active {address}"));
        publish(app, state);
        app.click("#composer-model");
        app.frames(28);
        assert!(app.texts().join(" ").contains("p•••n@e•••"));
        assert!(!app.tree().contains(address));
        app.click("#model-picker-account");
        app.frames(28);
        assert!(!app.texts().join(" ").contains(address));
        assert!(!app.tree().contains(address));
        assert_eq!(app.error(), None);
    });
}

#[test]
fn usage_inspector_shares_the_compact_limits_and_does_not_auto_refresh() {
    window(|app, state, trace| {
        sample(state);
        state["j"]["account_usage_available"] = json!(true);
        publish(app, state);
        assert!(app.host.run_command("models"));
        app.frames(24);
        app.click(r#"role:button "Quota""#);
        app.frames(35);
        capture(app, "picker-usage", 1320, 846);
        assert_eq!(app.error(), None);
        let text = app.texts().join(" ");
        for label in [
            "21% left",
            "391 left / 50000",
            "68% left",
            "83% left",
            "Team",
        ] {
            assert!(text.contains(label), "Missing {label} in {text}");
        }
        let requests = || {
            trace
                .borrow()
                .iter()
                .filter(|e| e["arg"]["kind"] == "refresh_account_usage")
                .count()
        };
        assert_eq!(requests(), 0);
        app.click("#usage-refresh");
        app.frames(8);
        assert_eq!(requests(), 1);
    });
}
