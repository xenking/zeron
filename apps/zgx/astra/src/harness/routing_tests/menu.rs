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
    j["session_efforts"] = json!(["low", "medium", "high", "xhigh"]);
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
fn picker_keeps_the_standard_zeron_tab_behavior_outside_jcode() {
    use zgx_script::{ScriptHost, Value as Lua, testing::TestApp};

    let mut app = TestApp::new(|rt| {
        ScriptHost::new(
            rt,
            std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../ui/picker_sources_fixture.luau"),
        )
    });
    app.ui.scene.borrow_mut().resize(900., 700.);
    app.frames(8);
    app.host
        .set_state("test_picker_open", Lua::Num(1.))
        .unwrap();
    app.frames(30);
    let visible = |tree: &str| {
        tree.lines()
            .any(|line| line.contains("option \"GPT-5.5") && !line.contains("hidden"))
    };
    assert!(visible(&app.tree()), "{}", app.tree());
    app.keys("Tab");
    app.frames(28);
    assert!(!visible(&app.tree()), "{}", app.tree());
    assert_eq!(app.error(), None);
}

#[test]
fn model_popup_returns_to_the_replaced_draft_before_send() {
    window(|app, state, trace| {
        sample(state);
        state["draft"]["text"] = json!("Pending note");
        publish(app, state);
        app.click("#composer-model");
        app.frames(28);
        app.fill(r#"role:textbox "Search""#, "Sonnet 4.6");
        app.frames(10);
        app.click(r#"role:option "Sonnet 4.6""#);
        app.frames(14);
        state["j"]["model"] = json!("claude-sonnet-4-6");
        publish(app, state);
        assert_eq!(app.text("#draft"), "Pending note");
        app.keys("Escape");
        app.frames(28);
        assert!(
            !app.tree()
                .lines()
                .any(|line| line.contains("#model-sources") && !line.contains("hidden"))
        );
        app.fill("#draft", "Send the replacement");
        app.frames(16);
        assert_eq!(app.text("#draft"), "Send the replacement");
        assert!(!trace.borrow().iter().any(|e| e["op"] == "send"));
        app.click("#send");
        app.frames(18);
        let events = trace.borrow();
        let sent: Vec<_> = events.iter().filter(|e| e["op"] == "send").collect();
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0]["arg"]["text"], "Send the replacement");
    });
}

#[test]
fn model_sources_edits_stay_in_the_focused_filter() {
    window(|app, state, trace| {
        sample(state);
        publish(app, state);
        let models = r#"role:textbox "Search""#;
        app.fill("#draft", "Keep this private");
        app.click("#composer-model");
        app.frames(28);
        app.fill(models, "Codex");
        app.click("#model-sources");
        app.frames(8);
        let target = app.ui.focused_editor().unwrap();
        app.ui.paste_into(&target, Some("OpenAI Team"));
        app.frames(8);
        assert_eq!(app.text("#model-sources"), "OpenAI Team");
        app.keys("alt+Backspace");
        app.frames(8);
        assert_eq!(app.text("#model-sources").trim(), "OpenAI");
        app.keys("cmd+Backspace");
        app.frames(8);
        assert!(target.value().get().is_empty());
        assert_eq!(app.text(models), "Codex");
        app.fill("#model-sources", "Personal");
        app.click(models);
        app.keys("cmd+a");
        app.keys("Backspace");
        app.frames(8);
        assert!(app.ui.focused_editor().unwrap().value().get().is_empty());
        assert_eq!(app.text("#model-sources"), "Personal");
        assert_eq!(app.text("#draft"), "Keep this private");
        assert!(
            !trace
                .borrow()
                .iter()
                .any(|event| event["arg"]["kind"] == "route")
        );
    });
}

#[test]
fn picker_sources_keyboard_filters_without_committing_a_route() {
    window(|app, state, trace| {
        sample(state);
        publish(app, state);
        app.click("#composer-model");
        app.frames(28);
        app.keys("Tab");
        app.frames(6);
        let focused = |tree: &str| {
            tree.lines()
                .any(|l| l.contains("#model-sources") && l.contains("focused"))
        };
        assert!(focused(&app.tree()), "{}", app.tree());
        app.fill("#model-sources", "OpenAI");
        app.frames(6);
        // The first hit is the provider, followed by Team and Personal.
        app.keys("ArrowDown");
        app.frames(6);
        app.keys("ArrowDown");
        app.frames(6);
        assert!(app.find(r#"role:option "Opus 5.6""#).is_some());
        app.keys("Enter");
        app.frames(8);
        assert!(!focused(&app.tree()), "{}", app.tree());
        assert!(app.find(r#"role:option "Opus 5.6""#).is_none());
        assert!(app.find(r#"role:option "GPT-5.3 Codex""#).is_some());
        app.fill(r#"role:textbox "Search""#, "Codex");
        app.frames(6);
        app.keys("Tab");
        app.frames(6);
        assert_eq!(app.text("#model-sources"), "OpenAI");
        app.keys("ArrowUp");
        app.frames(6);
        capture(app, "picker-keyboard", 1320, 846);
        app.keys("Tab");
        app.frames(6);
        assert!(!focused(&app.tree()));
        assert_eq!(app.text(r#"role:textbox "Search""#), "Codex");
        assert!(
            !trace
                .borrow()
                .iter()
                .any(|e| matches!(e["arg"]["kind"].as_str(), Some("route" | "set_model")))
        );
        app.keys("Enter");
        app.frames(8);
        let events = trace.borrow();
        let route = events.iter().find(|r| r["arg"]["kind"] == "route").unwrap();
        assert_eq!(route["arg"]["account"], "openai:Personal");
        assert_eq!(route["arg"]["model"], "gpt-5.3-codex");
    });
}

#[test]
fn picker_does_not_share_a_source_star_with_another_account() {
    window(|app, state, trace| {
        sample(state);
        crate::desktop::model_preference_keys("host", state["j"]["routes"].as_array_mut().unwrap());
        publish(app, state);
        app.click("#composer-model");
        app.frames(26);
        let star = r#"role:option "GPT-5.3 Codex" >> role:button "Star""#;
        let unstar = r#"role:option "GPT-5.3 Codex" >> role:button "Unstar""#;
        app.click(r#"role:tab "Team""#);
        app.frames(8);
        app.click(star);
        app.frames(8);
        assert!(app.find(unstar).is_some());
        app.click(r#"role:tab "Personal""#);
        app.frames(8);
        assert!(app.find(star).is_some());
        assert!(app.find(unstar).is_none());
        app.click(r#"role:tab "Favorites""#);
        app.frames(8);
        assert!(app.find(unstar).is_some());
        assert!(
            !trace
                .borrow()
                .iter()
                .any(|e| matches!(e["arg"]["kind"].as_str(), Some("route" | "set_model")))
        );
    });
}

#[test]
fn picker_restores_a_stale_account_only_by_explicit_replacement() {
    window(|app, state, trace| {
        sample(state);
        let j = &mut state["j"];
        j["session_id"] = Value::Null;
        j["pending_model"] = json!("gpt-5.4");
        j["pending_account"] = json!("openai:Team");
        j["pending_provider"] = json!("OpenAI");
        j["pending_api_method"] = json!("retired");
        state["draft"]["text"] = json!("Keep draft");
        publish(app, state);
        app.frames(36);
        assert!(app.texts().join(" ").contains("Saved account unavailable"));
        assert!(app.find("#model-sources").is_some(), "{}", app.tree());
        app.click(r#"role:option "GPT-5.4""#);
        app.frames(8);
        app.keys("Escape");
        app.frames(24);
        app.click("#send");
        app.frames(8);
        assert_eq!(app.text("#draft"), "Keep draft");
        app.click("#composer-model");
        app.frames(26);
        assert!(
            !trace
                .borrow()
                .iter()
                .any(|e| matches!(e["arg"]["kind"].as_str(), Some("route" | "set_model")))
        );
        app.click(r#"role:tab "Personal""#);
        app.frames(6);
        app.click(r#"role:option "GPT-5.4""#);
        app.frames(8);
        state["j"]["pending_account"] = json!("openai:Personal");
        state["j"]["pending_api_method"] = json!("native");
        publish(app, state);
        app.keys("Escape");
        app.frames(24);
        assert!(!app.texts().join(" ").contains("Saved account unavailable"));
        assert_eq!(app.text("#draft"), "Keep draft");
        let events = trace.borrow();
        let route = events.iter().find(|r| r["arg"]["kind"] == "route").unwrap();
        assert_eq!(route["arg"]["account"], "openai:Personal");
        assert_eq!(route["arg"]["api_method"], "native");
        assert!(!events.iter().any(|r| r["op"] == "send"));
    });
}

#[test]
fn command_and_chip_share_stars_and_hidden_routes_per_host() {
    window(|app, state, trace| {
        sample(state);
        let keys = |state: &mut Value, scope| {
            crate::desktop::model_preference_keys(
                scope,
                state["j"]["routes"].as_array_mut().unwrap(),
            );
        };
        keys(state, "first");
        let routes = &state["j"]["routes"];
        let key = routes[0]["preference_key"].clone();
        assert_eq!(key.as_str().unwrap().len(), 64);
        assert_ne!(routes[3]["preference_key"], routes[5]["preference_key"]);
        publish(app, state);
        assert!(app.host.run_command("models"));
        app.frames(18);
        app.fill(r#"role:textbox "Search""#, "claude-opus");
        app.frames(6);
        app.click(r#"role:button "Star""#);
        app.frames(6);
        app.fill(r#"role:textbox "Search""#, "gemini");
        app.frames(6);
        app.click(r#"role:button "Hide""#);
        app.frames(6);
        app.keys("Escape");
        app.frames(26);
        state["j"]["routes"].as_array_mut().unwrap().reverse();
        keys(state, "first");
        assert_eq!(state["j"]["routes"][9]["preference_key"], key);
        publish(app, state);
        app.click("#composer-model");
        app.frames(26);
        assert!(app.find(r#"role:option "Gemini 3.1 Pro""#).is_none());
        app.click(r#"role:tab "Favorites""#);
        app.frames(12);
        assert!(app.find(r#"role:option "Opus 5.6""#).is_some());
        assert!(app.find(r#"role:option "GPT-5.4""#).is_none());
        app.keys("Escape");
        app.frames(26);
        keys(state, "second");
        publish(app, state);
        app.click("#composer-model");
        app.frames(26);
        assert!(app.find(r#"role:option "Gemini 3.1 Pro""#).is_some());
        app.click(r#"role:tab "Favorites""#);
        app.frames(12);
        assert!(app.find(r#"role:option "Opus 5.6""#).is_none());
        app.keys("Escape");
        app.frames(26);
        keys(state, "first");
        publish(app, state);
        app.click("#composer-model");
        app.frames(26);
        app.click(r#"role:tab "Favorites""#);
        app.frames(12);
        app.click(r#"role:button "Unstar""#);
        app.frames(12);
        assert!(app.find(r#"role:option "Opus 5.6""#).is_none());
        app.keys("Escape");
        app.frames(26);
        assert!(app.host.run_command("models"));
        app.frames(18);
        app.fill(r#"role:textbox "Search""#, "claude-opus");
        app.frames(6);
        assert!(app.find(r#"role:button "Star""#).is_some());
        assert!(
            !trace
                .borrow()
                .iter()
                .any(|e| matches!(e["arg"]["kind"].as_str(), Some("route" | "set_model")))
        );
    });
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

fn astra(state: &mut Value) {
    sample(state);
    let j = &mut state["j"];
    for route in j["routes"].as_array_mut().unwrap() {
        if route["model"] == "gpt-5.4" {
            route["model"] = json!("gpt-6.3-astra");
            route["reasoning_efforts"] =
                json!(["low", "medium", "high", "xhigh", "max", "persistent"]);
        }
    }
    j["models"][2] = json!("gpt-6.3-astra");
    j["session_efforts"] = json!(["low", "medium", "high", "xhigh", "max", "persistent"]);
    j["model"] = json!("gpt-6.3-astra");
    j["speed_options"][2] = json!({"mode":"ultrafast","availability":"available"});
    j["speed"] = json!("ultrafast");
    j["effort"] = json!("persistent");
    j["running"] = json!(false);
    j["persistent_budget"] = json!({"minutes":720,"default_minutes":1440,"min_minutes":1,"max_minutes":1440,"supported":true});
}

#[test]
fn picker_inline_controls_are_centered_and_click_independently() {
    for (width, height, shot) in [
        (1320, 846, "picker-inline"),
        (760, 610, "picker-inline-narrow"),
        (664, 610, "picker-inline-compact"),
    ] {
        window(|app, state, trace| {
            astra(state);
            state["j"]["effort"] = json!("medium");
            state["j"]["speed"] = json!("standard");
            crate::desktop::model_preference_keys(
                "host",
                state["j"]["routes"].as_array_mut().unwrap(),
            );
            app.host
                .window_size(app.ui.runtime.signal((width as f32, height as f32)));
            app.ui
                .scene
                .borrow_mut()
                .resize(width as f32, height as f32);
            publish(app, state);
            app.frames(24);
            app.click("#composer-model");
            app.frames(28);
            capture(app, shot, width, height);

            let row = app.bounds(r#"role:option "GPT-6.3 Astra""#);
            let next = app.bounds(r#"role:option "GPT-5.3 Codex""#);
            let menu = app.bounds("#model-picker-account");
            let min_width = (width as f32 - 68.).min(630.);
            assert!(
                menu.width > min_width && menu.x >= 8. && menu.x + menu.width <= width as f32 - 8.,
                "{width} {menu:?}"
            );
            assert!(next.y - row.y <= row.height + 3., "{row:?} / {next:?}");
            let star = r#"role:option "GPT-6.3 Astra" >> role:button "Star""#;
            assert!(!app.shown("#model-picker-standard"));
            assert!(!app.texts().iter().any(|s| s == "1×"));
            let mut end = row.x + 130.;
            for target in [
                r#"role:radio "Effort · Low""#,
                r#"role:radio "Effort · Medium""#,
                r#"role:radio "Effort · High""#,
                r#"role:radio "Effort · Extra high""#,
                r#"role:radio "Effort · Max""#,
                r#"role:radio "Effort · Persistent""#,
                "#model-picker-fast",
                "#model-picker-ultrafast",
                star,
            ] {
                let hit = app.bounds(target);
                assert!(
                    hit.width >= 24. && hit.height >= 24. && hit.x >= end - 0.5,
                    "{target} {hit:?} after {end}"
                );
                assert!(
                    (hit.y + hit.height / 2. - row.y - row.height / 2.).abs() <= 1.,
                    "{target} {hit:?} vs {row:?}"
                );
                end = hit.x + hit.width;
            }
            assert!(end <= row.x + row.width);
            let medium = app.bounds(r#"role:radio "Effort · Medium""#);
            assert_eq!(medium.width > 40., width == 1320, "{medium:?}");
            app.click(r#"role:radio "Effort · High""#);
            app.frames(8);
            app.click("#model-picker-fast");
            app.frames(8);
            app.click(star);
            app.frames(8);
            assert!(app.shown(r#"role:option "GPT-6.3 Astra" >> role:button "Unstar""#));
            let events = trace.borrow();
            let writes = events
                .iter()
                .map(|event| &event["arg"])
                .filter(|arg| {
                    matches!(
                        arg["kind"].as_str(),
                        Some("effort" | "speed" | "route" | "set_model")
                    )
                })
                .collect::<Vec<_>>();
            assert_eq!(writes.len(), 2, "{writes:?}");
            assert_eq!(writes[0]["effort"], "high");
            assert_eq!(writes[1]["mode"], "fast");
        });
    }
}

#[test]
fn picker_inline_controls_follow_external_selection_with_the_filter_open() {
    window(|app, state, trace| {
        sample(state);
        publish(app, state);
        app.click("#composer-model");
        app.frames(28);
        app.click(r#"role:tab "OpenAI""#);
        let search = r#"role:textbox "Search""#;
        app.fill(search, "GPT-5");
        app.frames(12);

        // Keep both options visible and in the same order while the host
        // updates its selection, without a click or a menu remount.
        let check = |app: &mut zgx_script::testing::TestApp, model: &str| {
            assert_eq!(app.text(search), "GPT-5");
            for (id, label) in [("gpt-5.4", "GPT-5.4"), ("gpt-5.3-codex", "GPT-5.3 Codex")] {
                let row = format!(r#"role:option "{label}""#);
                let selected = id == model;
                assert!(app.shown(&row), "{}", app.tree());
                let node = app.find(&row).unwrap();
                assert_eq!(
                    app.ui.semantics.borrow().get(node).unwrap().selected,
                    Some(selected),
                    "{row}"
                );
                for control in [
                    r#"role:radio "Effort · High""#,
                    r#"role:checkbox "Speed · Fast""#,
                ] {
                    let target = format!("{row} >> {control}");
                    assert_eq!(app.shown(&target), selected, "{target}");
                }
            }
        };
        check(app, "gpt-5.4");
        state["j"]["model"] = json!("gpt-5.3-codex");
        publish(app, state);
        app.frames(12);
        check(app, "gpt-5.3-codex");
        capture(app, "picker-inline-switched", 1320, 846);
        app.click(r#"role:option "GPT-5.3 Codex" >> role:radio "Effort · Medium""#);
        app.frames(8);
        state["j"]["model"] = json!("gpt-5.4");
        publish(app, state);
        app.frames(12);
        check(app, "gpt-5.4");
        let events = trace.borrow();
        let writes = events
            .iter()
            .map(|event| &event["arg"])
            .filter(|arg| {
                matches!(
                    arg["kind"].as_str(),
                    Some("effort" | "speed" | "route" | "set_model")
                )
            })
            .collect::<Vec<_>>();
        assert_eq!(writes.len(), 1, "{writes:?}");
        assert_eq!(writes[0]["effort"], "medium");
    });
}

#[test]
fn model_toolbar_does_not_downgrade_ultrafast_or_mix_speed_with_effort() {
    window(|app, state, trace| {
        astra(state);
        publish(app, state);
        app.frames(36);
        capture(app, "model-ultrafast", 1320, 846);
        assert!(app.find("#composer-host").is_none());
        assert!(app.find(r##"#composer-effort >> ~"Persistent""##).is_none());
        let effort = app.bounds("#composer-effort");
        let speed = app.bounds("#composer-speed");
        let model = app.bounds("#composer-model");
        assert!(effort.x + effort.width <= speed.x + 1. && speed.x + speed.width <= model.x + 1.);
        app.click("#composer-model");
        app.frames(28);
        capture(app, "model-astra", 1320, 846);
        assert!(app.find("#model-picker-ultrafast").is_some());
        assert!(app.find(r#"role:radio "Effort · Persistent""#).is_some());
        app.keys("Escape");
        app.frames(24);
        app.click("#composer-speed");
        app.frames(24);
        capture(app, "model-speeds", 1320, 846);
        assert!(!app.tree().contains("option \"Persistent\""));
        assert!(app.find(r#"role:option "Super Fast""#).is_some());
        let writes = || {
            trace
                .borrow()
                .iter()
                .filter_map(|e| {
                    let a = &e["arg"];
                    matches!(
                        a["kind"].as_str(),
                        Some("effort" | "speed" | "route" | "set_model")
                    )
                    .then_some(a.clone())
                })
                .collect::<Vec<_>>()
        };
        assert!(writes().is_empty(), "{:?}", writes());
        app.click(r#"role:option "Fast""#);
        app.frames(22);
        assert_eq!(writes().len(), 1);
        assert_eq!(writes()[0]["mode"], "fast");
        state["j"]["speed"] = json!("fast");
        publish(app, state);
        app.frames(22);
        app.click("#composer-model");
        app.frames(25);
        app.click("#model-picker-ultrafast");
        app.frames(12);
        assert_eq!(writes().len(), 2);
        assert_eq!(writes()[1]["mode"], "ultrafast");
        state["j"]["speed_options"][2]["availability"] = json!("unavailable");
        publish(app, state);
        app.frames(26);
        assert!(app.find("#model-picker-ultrafast").is_none());
        assert_eq!(writes().len(), 2);
        app.click("#model-picker-fast");
        app.frames(12);
        assert_eq!(writes()[2]["mode"], "standard");
        state["j"]["speed"] = json!("standard");
        publish(app, state);
        app.keys("Escape");
        app.frames(28);
        assert!(app.find("#composer-speed").is_none());
        assert!(app.find("#composer-effort").is_some());
        assert_eq!(writes().len(), 3);
        assert!(writes().iter().all(|r| r["kind"] == "speed"));
        capture(app, "model-standard", 1320, 846);
    });
}

#[test]
fn paid_tier_has_an_explicit_reset_when_the_provider_withdraws_its_offer() {
    window(|app, state, trace| {
        astra(state);
        state["j"]["speed_options"] = json!([]);
        state["j"]["reported_speed"] = json!("standard");
        publish(app, state);
        app.frames(22);
        assert!(app.shown("#composer-speed"));
        assert!(app.tree().contains("Super Fast · Last reply Standard"));
        app.click("#composer-speed");
        app.frames(22);
        assert!(app.shown(r#"role:option "Standard""#));
        assert!(!app.shown(r#"role:option "Fast""#));
        app.click(r#"role:option "Standard""#);
        app.frames(22);
        state["j"]["speed"] = json!("standard");
        state["j"]["speed_options"] = json!([
            {"mode":"standard","availability":"available"},
            {"mode":"fast","availability":"unknown"},
            {"mode":"ultrafast","availability":"unknown"}
        ]);
        state["j"]["speed_probes"] = json!(["fast"]);
        publish(app, state);
        app.frames(22);
        assert!(!app.shown("#composer-speed"));
        app.click("#composer-model");
        app.frames(22);
        assert!(app.shown("#model-picker-fast"));
        assert!(!app.shown("#model-picker-ultrafast"));
        state["j"]["running"] = json!(true);
        publish(app, state);
        app.frames(22);
        assert!(!app.shown("#model-picker-fast"));
        let trace = trace.borrow();
        let commands: Vec<_> = trace
            .iter()
            .filter(|v| v["arg"]["kind"] == "speed")
            .collect();
        assert_eq!(commands.len(), 1);
        assert_eq!(commands[0]["arg"]["mode"], "standard");
    })
}

#[test]
fn provider_heading_includes_account_models_and_uses_the_serving_effort_ladder() {
    window(|app, state, trace| {
        sample(state);
        state["j"]["routes"].as_array_mut().unwrap().push(json!({
            "model":"gpt-5.4","provider":"OpenAI","api_method":"openai-api-key",
            "available":true,"reasoning_efforts":["low"]
        }));
        state["j"]["running"] = json!(false);
        publish(app, state);
        app.click("#composer-model");
        app.frames(26);
        app.fill("#model-sources", "OpenAI");
        app.frames(16);
        app.click(r#"role:tab "OpenAI""#);
        app.frames(26);
        capture(app, "source-openai", 1320, 846);
        assert!(app.shown(r#"role:radio "Effort · High""#), "{}", app.tree());
        assert!(app.shown("#model-picker-fast"));
        assert!(app.shown(r#"role:option "GPT-5.3 Codex""#));
        assert!(!app.shown(r#"role:option "Opus 5.6""#));
        let model = r#"role:option "GPT-5.4""#;
        assert!(app.shown(model));
        app.click(model);
        app.frames(20);
        assert!(trace.borrow().iter().all(|v| !matches!(
            v["arg"]["kind"].as_str(),
            Some("set_model" | "route" | "speed" | "effort")
        )));
        app.click(r#"role:option "GPT-5.3 Codex""#);
        app.frames(12);
        let events = trace.borrow();
        let request = events
            .iter()
            .find(|v| v["arg"]["kind"] == "set_model")
            .unwrap();
        assert_eq!(request["arg"]["model"], "gpt-5.3-codex");
        assert!(events.iter().all(|v| v["arg"]["kind"] != "route"));
    })
}

#[test]
fn provider_alias_unions_available_accounts_and_keeps_exact_picks() {
    window(|app, state, trace| {
        sample(state);
        let routes = state["j"]["routes"].as_array_mut().unwrap();
        for route in routes.iter_mut() {
            if route["account"] == "claude:Studio" {
                route["provider"] = json!("Claude");
            }
        }
        // An anonymous entry arrives first, then working named credentials.
        routes.insert(
            0,
            json!({
                "provider":"Anthropic","model":"claude-opus-5-6",
                "api_method":"anthropic-api-key","available":false,"detail":"Missing key"
            }),
        );
        crate::desktop::model_preference_keys("host", routes);
        publish(app, state);
        app.click("#composer-model");
        app.frames(28);
        app.fill("#model-sources", "claude");
        app.frames(8);
        assert!(!app.shown(r#"role:tab "OpenAI""#));
        assert!(!app.shown(r#"role:tab "Claude""#));
        app.click(r#"role:tab "Anthropic""#);
        app.frames(18);
        capture(app, "source-anthropic", 1320, 846);
        let opus = r#"role:option "Opus 5.6""#;
        assert!(app.shown(opus), "{}", app.tree());
        assert!(app.shown(r#"role:option "Sonnet 4.6""#));
        assert!(!app.shown(r#"role:option "GPT-5.4""#));
        assert!(!app.shown(r#"role:radio "Effort · High""#));
        app.click(r#"role:option "Opus 5.6" >> role:button "Star""#);
        app.frames(8);
        app.click(r#"role:tab "Research""#);
        app.frames(8);
        assert!(!app.shown(opus));
        app.click(r#"role:tab "Studio""#);
        app.frames(8);
        assert!(app.shown(r#"role:option "Opus 5.6" >> role:button "Unstar""#));
        assert!(
            trace
                .borrow()
                .iter()
                .all(|v| !matches!(v["arg"]["kind"].as_str(), Some("route" | "set_model")))
        );
        app.click(opus);
        app.frames(12);
        let events = trace.borrow();
        let request = events.iter().find(|v| v["arg"]["kind"] == "route").unwrap();
        let arg = &request["arg"];
        assert_eq!(arg["model"], "claude-opus-5-6");
        assert_eq!(arg["account"], "claude:Studio");
        assert_eq!(arg["provider"], "Claude");
        assert_eq!(arg["api_method"], "native");
        assert!(events.iter().all(|v| v["arg"]["kind"] != "set_model"));
    });
}

#[test]
fn provider_filter_cannot_route_an_ambiguous_model_to_a_different_provider() {
    window(|app, state, trace| {
        sample(state);
        state["j"]["routes"].as_array_mut().unwrap().push(json!({
            "model":"gpt-5.3-codex","provider":"Proxy","api_method":"proxy","available":true
        }));
        publish(app, state);
        app.click("#composer-model");
        app.frames(26);
        app.fill("#model-sources", "openai");
        app.frames(8);
        app.click(r#"role:tab "OpenAI""#);
        app.frames(8);
        app.click(r#"role:option "GPT-5.3 Codex""#);
        app.frames(8);
        assert!(
            trace
                .borrow()
                .iter()
                .all(|v| !matches!(v["arg"]["kind"].as_str(), Some("route" | "set_model")))
        );
        app.click(r#"role:tab "Team""#);
        app.frames(8);
        app.click(r#"role:option "GPT-5.3 Codex""#);
        app.frames(8);
        assert!(
            trace
                .borrow()
                .iter()
                .any(|v| v["arg"]["kind"] == "route" && v["arg"]["account"] == "openai:Team")
        );
    });
}

#[test]
fn persistent_time_is_edited_inline_without_picking_a_model_or_sending() {
    window(|app, state, trace| {
        astra(state);
        state["draft"]["text"] = json!("Keep this prompt");
        publish(app, state);
        app.frames(28);
        app.click("#composer-model");
        app.frames(28);
        let durations = || {
            trace
                .borrow()
                .iter()
                .filter_map(|e| e["arg"]["minutes"].as_u64())
                .collect::<Vec<_>>()
        };
        assert_eq!(app.error(), None);
        app.click("#model-time-60");
        app.frames(16);
        assert_eq!(durations(), [60]);
        state["j"]["persistent_budget"]["minutes"] = json!(60);
        publish(app, state);
        app.frames(20);
        for denied in ["0", "1441", "1.5", "ten"] {
            app.fill("#model-minutes", denied);
            app.keys("Enter");
            app.frames(12);
            assert_eq!(durations(), [60]);
        }
        app.fill("#model-minutes", "90");
        app.frames(16);
        capture(app, "model-custom-time", 1320, 846);
        app.keys("Enter");
        app.frames(12);
        assert_eq!(durations(), [60, 90]);
        state["j"]["persistent_budget"]["minutes"] = json!(90);
        publish(app, state);
        app.keys("Escape");
        app.frames(30);
        app.click("#composer-effort");
        app.hover("#draft");
        app.frames(34);
        capture(app, "model-efforts", 1320, 846);
        assert_eq!(app.text("#effort-minutes"), "90");
        app.click("#effort-time-240");
        app.frames(12);
        assert_eq!(durations(), [60, 90, 240]);
        state["j"]["running"] = json!(true);
        publish(app, state);
        app.frames(20);
        assert!(app.find("#effort-minutes").is_none());
        state["j"]["running"] = json!(false);
        state["j"]["persistent_budget"] = Value::Null;
        publish(app, state);
        app.frames(22);
        assert!(app.find("#effort-minutes").is_none());
        assert_eq!(app.text("#draft"), "Keep this prompt");
        assert!(!trace.borrow().iter().any(|e| e["op"] == "send"
            || matches!(
                e["arg"]["kind"].as_str(),
                Some("effort" | "speed" | "route" | "set_model")
            )));
    });
}

#[test]
fn picker_repeated_speed_clicks_turn_off_only_the_current_offer() {
    window(|app, state, trace| {
        astra(state);
        state["j"]["effort"] = json!("medium");
        state["j"]["speed"] = json!("standard");
        publish(app, state);
        app.click("#composer-model");
        app.frames(26);
        for mode in ["fast", "ultrafast"] {
            let action = format!("#model-picker-{mode}");
            app.click(&action);
            app.frames(8);
            state["j"]["speed"] = json!(mode);
            publish(app, state);
            let node = app.find(&action).unwrap();
            assert_eq!(
                app.ui.semantics.borrow().get(node).unwrap().checked,
                Some(true)
            );
            capture(app, &format!("picker-{mode}-on"), 1320, 846);
            app.click(&action);
            app.frames(8);
            state["j"]["speed"] = json!("standard");
            publish(app, state);
        }
        state["j"]["provider"] = json!("Anthropic");
        state["j"]["serving_account"] = json!("claude:Studio");
        state["j"]["model"] = json!("claude-opus-5-6");
        state["j"]["session_efforts"] = json!(["low", "medium", "high"]);
        state["j"]["speed_options"] = json!([{"mode":"fast","availability":"available"}]);
        publish(app, state);
        assert!(app.shown("#model-picker-fast"));
        assert!(!app.shown("#model-picker-ultrafast"));
        capture(app, "picker-fast-only", 1320, 846);
        state["j"]["speed_options"] = json!([{"mode":"standard","availability":"available"}]);
        publish(app, state);
        assert!(!app.shown("#model-picker-fast"));
        assert!(!app.shown("#model-picker-ultrafast"));
        assert!(!app.shown("#model-picker-standard"));
        let events = trace.borrow();
        let speed: Vec<_> = events
            .iter()
            .filter(|e| e["arg"]["kind"] == "speed")
            .map(|e| e["arg"]["mode"].as_str().unwrap())
            .collect();
        assert_eq!(speed, ["fast", "standard", "ultrafast", "standard"]);
        assert!(
            !events
                .iter()
                .any(|e| matches!(e["arg"]["kind"].as_str(), Some("route" | "set_model")))
        );
    });
}

#[test]
fn picker_routing_keeps_bounds_filter_and_distinguishes_serving_from_pinned() {
    window(|app, state, trace| {
        sample(state);
        state["j"]["account_usage_available"] = json!(true);
        state["j"]["route_pin"] = json!({"model":"gpt-5.4","provider":"OpenAI",
            "api_method":"native","account":"openai:Team","scope":"session"});
        publish(app, state);
        app.click("#composer-model");
        app.frames(26);
        let models = r#"role:textbox "Search""#;
        app.fill(models, "GPT-5");
        app.frames(12);
        let before = app.bounds("#model-picker-page");
        app.click("#model-picker-account");
        app.frames(26);
        capture(app, "picker-routing-pinned", 1320, 846);
        let during = app.bounds("#routing-page");
        assert!(
            (before.x - during.x).abs() <= 1.
                && (before.y - during.y).abs() <= 1.
                && (before.width - during.width).abs() <= 1.
                && (before.height - during.height).abs() <= 1.,
            "{before:?} -> {during:?}"
        );
        let text = app.texts().join(" ");
        assert!(
            text.contains("In use") && text.contains("Pinned") && text.contains("Switch to auto"),
            "{text}"
        );
        app.click("#routing-back");
        app.frames(16);
        assert_eq!(app.text(models), "GPT-5");
        assert!(!app.shown("#routing-back"));
        let after = app.bounds("#model-picker-page");
        assert!((after.x - before.x).abs() <= 1. && (after.y - before.y).abs() <= 1.);
        app.keys("Tab");
        app.frames(6);
        app.keys("shift+Tab");
        app.frames(18);
        assert!(app.shown("#routing-back"), "{}", app.tree());
        let search = r#"role:textbox "Search accounts or providers""#;
        app.fill(search, "Team");
        app.frames(8);
        assert!(app.texts().iter().any(|v| v == "Pinned"));
        assert!(!app.texts().iter().any(|v| v == "In use"));
        // Already pinned. An accidental Enter must not send the same request again.
        app.keys("Enter");
        app.frames(8);
        assert!(app.shown("#routing-page"));
        app.keys("Escape");
        app.frames(18);
        assert_eq!(app.text(models), "GPT-5");
        assert!(!trace.borrow().iter().any(|e| matches!(
            e["arg"]["kind"].as_str(),
            Some("route" | "set_model" | "refresh_account_usage")
        )));
    });
}

#[test]
fn picker_routing_updates_policy_and_footer_without_moving_or_losing_search() {
    window(|app, state, trace| {
        sample(state);
        publish(app, state);
        app.click("#composer-model");
        app.frames(26);
        app.click("#model-picker-account");
        app.frames(14);
        let before = app.bounds("#routing-page");
        let automatic = r#"role:option "Auto account""#;
        let status = app.find(automatic).unwrap();
        assert!(app.ui.semantics.borrow().get(status).unwrap().disabled);
        app.click(automatic);
        app.frames(8);
        assert!(app.shown("#routing-page"));
        assert!(app.texts().iter().any(|v| v == "Enabled"));
        state["j"]["route_pin"] = json!({"model":"gpt-5.4","provider":"OpenAI",
            "api_method":"native","account":"openai:Personal","scope":"server"});
        publish(app, state);
        assert!(app.texts().iter().any(|v| v == "Server pin"));
        assert!(!app.texts().iter().any(|v| v == "Switch to auto"));
        app.click(automatic);
        let search = r#"role:textbox "Search accounts or providers""#;
        app.fill(search, "Team");
        for enabled in [true, false] {
            state["j"]["account_usage_available"] = json!(enabled);
            publish(app, state);
            app.frames(12);
            assert_eq!(app.shown("#route-refresh-usage"), enabled);
            assert_eq!(app.text(search), "Team");
            let after = app.bounds("#routing-page");
            assert!(
                (before.y - after.y).abs() <= 1. && (before.height - after.height).abs() <= 1.,
                "{before:?} -> {after:?}"
            );
        }
        state["j"]["route_pin"] = Value::Null;
        state["j"]["routes"] = json!([]);
        state["j"]["routing"] = Value::Null;
        publish(app, state);
        app.frames(14);
        assert!(!app.shown("#routing-page"));
        assert!(!app.shown("#model-picker-account"));
        assert!(app.shown("#model-picker-page"));
        assert!(!trace.borrow().iter().any(|e| e["arg"]["kind"] == "route"));
    });
}

#[test]
fn model_settings_never_follow_a_pointer_press_to_another_session() {
    use zgx::input::{InputEvent, PointerButton};
    for target in [
        "#model-picker-fast",
        "#model-time-60",
        r#"role:option "GPT-5.3 Codex""#,
    ] {
        window(|app, state, trace| {
            astra(state);
            publish(app, state);
            app.click("#composer-model");
            app.frames(26);
            let (x, y) = zgx_script::driver::middle(app.bounds(target));
            let button = PointerButton::Primary;
            app.ui.dispatch(InputEvent::PointerDown { x, y, button });
            app.frames(2);
            state["j"]["session_id"] = json!("another-session");
            publish(app, state);
            app.ui.dispatch(InputEvent::PointerUp { x, y, button });
            app.frames(16);
            assert!(!app.shown("#model-picker-page"));
            assert!(
                !trace.borrow().iter().any(|e| matches!(
                    e["arg"]["kind"].as_str(),
                    Some("set_model" | "effort" | "persistent_budget" | "speed" | "route")
                )),
                "{target}"
            );
        });
    }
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
        assert!(app.shown("#model-picker-page"));
        app.keys("Escape");
        app.frames(24);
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
                .any(|v| matches!(v["arg"]["kind"].as_str(), Some("set_model" | "route")))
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
        // The incompatible Research account has 34% left. Match complete
        // meter labels so that it cannot hide or mimic the expired 4% value.
        let labels = app.texts();
        for label in ["63% left", "76% left", "34% left"] {
            assert!(
                labels.iter().any(|s| s == label),
                "Missing {label} in {labels:?}"
            );
        }
        for old in ["92% left", "68% left", "4% left", "Quota unknown"] {
            assert!(
                !labels.iter().any(|s| s == old),
                "Stale {old} in {labels:?}"
            );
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
fn routing_page_shares_the_compact_limits_and_does_not_auto_refresh() {
    window(|app, state, trace| {
        sample(state);
        state["j"]["account_usage_available"] = json!(true);
        publish(app, state);
        assert!(app.host.run_command("models"));
        app.frames(24);
        app.click("#model-picker-account");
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
        app.click("#route-refresh-usage");
        app.frames(8);
        assert_eq!(requests(), 1);
    });
}

#[test]
fn accounts_show_incompatible_active_limits_and_route_only_exact_matches() {
    window(|app, state, trace| {
        sample(state);
        let viewport = app.ui.runtime.signal((1320., 846.));
        app.host.window_size(viewport.clone());
        let j = &mut state["j"];
        j["serving_account"] = json!("claude:Studio");
        j["account_usage_available"] = json!(true);
        j["routing"]["accounts"][0]["on_limit"] = json!("switch");
        j["account_windows"] = json!({"claude:Studio":[
            {"window":"5h","unit":"percent","used":64,"resets_at":4103700000_i64}]});
        j["account_reports"] = json!([
            {"account":"claude:Studio","plan":"Max 20x","banked":2,"usable":1,
             "credits":{"state":"known","unit":"usd","balance":42.5,"limit":100,"used":57.5}},
            {"provider":"OpenCode Go (API key)","windows":[{"window":"month","unit":"percent","used":17.5}],
             "credits":{"state":"known","unit":"credits","balance":635}},
        ]);
        publish(app, state);
        app.frames(20);
        app.click("#composer-routing");
        app.frames(34);
        let search = r#"role:textbox "Search accounts or providers""#;
        for (width, height, shot) in [
            (1320., 846., "accounts-wide"),
            (802., 610., "accounts-narrow"),
        ] {
            viewport.set((width, height));
            app.ui.scene.borrow_mut().resize(width, height);
            app.frames(40);
            let bounds = app.bounds(search);
            assert!(
                bounds.x >= 0. && bounds.x + bounds.width <= width + 1.,
                "{bounds:?}"
            );
            assert_eq!(app.error(), None);
            capture(app, shot, width as u32, height as u32);
            let text = app.texts().join(" ");
            for required in [
                "Studio",
                "In use",
                "Not offered for gpt-5.4",
                "36% left",
                "83% left",
                "$42.5 left / $100",
                "57.5 used",
                "2 saved resets",
                "Switch at limit",
                "reset Jan",
            ] {
                assert!(text.contains(required), "Missing {required} in {text}");
            }
        }
        app.fill(search, "Studio");
        app.frames(24);
        app.keys("Enter");
        app.frames(8);
        assert!(!trace.borrow().iter().any(|v| v["arg"]["kind"] == "route"));
        app.fill(search, "OpenCode");
        app.frames(24);
        capture(app, "accounts-provider", 802, 610);
        let text = app.texts().join(" ");
        assert!(
            text.contains("635 left") && text.contains("82% left") && !text.contains("83% left"),
            "{text}"
        );
        app.keys("Enter");
        app.frames(8);
        app.fill(search, "Team");
        app.frames(24);
        app.keys("ArrowDown");
        app.keys("Enter");
        app.frames(10);
        let trace = trace.borrow();
        let routes: Vec<_> = trace
            .iter()
            .filter(|v| v["arg"]["kind"] == "route")
            .collect();
        assert_eq!(routes.len(), 1, "{trace:?}");
        assert_eq!(routes[0]["arg"]["account"], "openai:Team");
        assert_eq!(routes[0]["arg"]["provider"], "OpenAI");
        assert_eq!(routes[0]["arg"]["api_method"], "native");
        assert!(
            !trace
                .iter()
                .any(|v| v["op"] == "send" || v["arg"]["kind"] == "refresh_account_usage")
        );
    });
}
