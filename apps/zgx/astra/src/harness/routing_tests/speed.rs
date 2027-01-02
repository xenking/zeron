use super::*;
use api::SpeedMode::*;

fn route_for(provider: &str, method: &str, account: Option<&str>, effort: &str) -> Value {
    json!({"model":"shared","provider":provider,"api_method":method,
        "available":true,"account":account,"detail":"Test account", "reasoning_efforts":["low",effort],
        "speed_options":[{"mode":"standard","availability":"available"},
            {"mode":"fast","availability":"unknown"},{"mode":"ultrafast","availability":"unknown"}]})
}

#[test]
fn a_bare_key_never_changes_the_subscription_efforts_or_the_other_way_round() {
    let oauth = route_for(
        "Anthropic",
        "claude-oauth@staff",
        Some("claude:staff"),
        "high",
    );
    let api = route_for("Anthropic", "claude-api", None, "medium");
    let mut view = View {
        model: Some("shared".into()),
        provider: Some("Claude".into()),
        account: Some("staff".into()),
        routes: serde_json::from_value(json!([oauth, api])).unwrap(),
        ..Default::default()
    };
    for _ in 0..2 {
        view.auth_method = Some("oauth".into());
        view.resolve_account();
        assert_eq!(view.serving_account.as_deref(), Some("claude:staff"));
        assert_eq!(view.session_efforts(), ["low", "high"]);
        view.auth_method = Some("api_key".into());
        view.resolve_account();
        assert!(view.serving_account.is_none());
        assert_eq!(view.session_efforts(), ["low", "medium"]);
        view.routes.reverse();
    }
    view.account = None;
    view.auth_method = None;
    view.resolve_account();
    assert_eq!(view.session_efforts(), ["low"]);
}

#[test]
fn unknown_speed_requires_an_advertised_native_tier_and_cannot_follow_an_account_change() {
    for (provider, method, auth, fast, ultra) in [
        ("Claude", "claude-oauth@staff", "oauth", true, false),
        ("Anthropic", "claude-api", "api_key", true, false),
        ("OpenAI", "openai-api-key", "api_key", true, true),
        ("openai", "openai-oauth@staff", "oauth", false, false),
        ("proxy", "openai-compatible", "api_key", false, false),
    ] {
        let mut v = View {
            provider: Some(provider.into()),
            auth_method: Some(auth.into()),
            model: Some("shared".into()),
            routes: serde_json::from_value(json!([route_for(provider, method, None, "high")]))
                .unwrap(),
            ..Default::default()
        };
        v.draft_choices();
        for _ in 0..2 {
            assert_eq!(v.speed_available(Fast), fast, "{method}");
            assert_eq!(v.speed_available(Ultrafast), ultra, "{method}");
            v.runtime_probes();
        }
        v.speed_options.clear();
        assert!(!v.speed_available(Fast));
        v.speed = Some(Fast);
        assert!(v.speed_available(Standard));
    }
    let mut v = View {
        model: Some("shared".into()),
        routes: serde_json::from_value(json!([
            route_for("Anthropic", "claude-oauth@a", Some("claude:a"), "high"),
            route_for("Anthropic", "claude-oauth@b", Some("claude:b"), "high")
        ]))
        .unwrap(),
        capabilities: vec![
            "route_pin_v1".into(),
            "route_pin_settings_v1".into(),
            "runtime_info".into(),
        ],
        ..Default::default()
    };
    v.draft_choices();
    assert!(!v.speed_available(Fast));
    v.draft_choice(route(Some("claude:a"))).unwrap();
    v.draft_choice(Command::Effort {
        effort: "high".into(),
    })
    .unwrap();
    v.draft_choice(Command::Speed { mode: Fast }).unwrap();
    v.draft_choice(route(Some("claude:b"))).unwrap();
    assert_eq!(v.speed, None);
    assert_eq!(v.effort.as_deref(), Some("high"));
}

#[test]
fn model_info_before_applied_detaches_old_speed_and_keeps_observations_separate() {
    let trace = exercise(|w| {
        w.command(Command::Models).unwrap();
        w.view.speed = Some(Ultrafast);
        w.view.running = true;
        assert!(w.command(Command::Speed { mode: Standard }).is_err());
        event(
            w,
            json!({"ev":"speed_mode_reported","session_id":"other","requested":"ultrafast","actual":"fast"}),
        );
        assert_eq!(w.view.reported_speed, None);
        event(
            w,
            json!({"ev":"speed_mode_reported","session_id":"root","requested":"ultrafast","actual":"standard"}),
        );
        assert_eq!(w.view.reported_speed, Some(Standard));
        assert_eq!(w.view.speed, Some(Ultrafast));
        event(
            w,
            json!({"ev":"model_info","session_id":"root","model":"shared","provider":"Claude","auth_method":"oauth","account_label":"staff","reasoning_effort":"high"}),
        );
        event(
            w,
            json!({"ev":"model_switch","session_id":"root","model":"shared","state":"applied"}),
        );
        assert_eq!(w.view.speed, None);
        assert_eq!(w.view.reported_speed, None);
        assert!(w.view.speed_options.is_empty());
        assert_eq!(w.view.effort.as_deref(), Some("high"));
        event(
            w,
            json!({"ev":"speed_mode_reported","session_id":"root","requested":"ultrafast","actual":"standard"}),
        );
        assert_eq!(w.view.reported_speed, None);
    });
    assert!(
        trace
            .iter()
            .all(|q| q["req"] != "set_speed_mode" && q["req"] != "send_message")
    );
}
