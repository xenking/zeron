//! The real strip and header, including native hover cards and split hit boxes.
use super::*;

fn caption_x(app: &mut TestApp, selector: &str, title: &str) -> f32 {
    let mut stack = vec![app.find(selector).unwrap()];
    let scene = app.ui.scene.borrow();
    while let Some(id) = stack.pop() {
        stack.extend(scene.children(id).iter().copied());
        if let zgx::scene::NodeKind::Text { text, .. } = scene.kind(id)
            && text.as_ref() == title
        {
            return scene.transformed_bounds(id).x;
        }
    }
    panic!("Missing full title under {selector}");
}

#[test]
fn tab_icons_scrolling_and_full_title_follow_the_current_pane() {
    let (Shell { mut app, actions }, mut state) = header::populated(1440.);
    let title = "Check whether restored project tabs still show the correct worker icon after reconnecting to a remote machine";
    let short = jcode_session_types::prompt_title(title).unwrap();
    let tab = format!("#jcode-tab-{}", state["id"]);
    let header = "#chat-header-title";
    state["tabs"][0]["title"] = json!(short);
    state["tabs"][0]["full_title"] = json!(title);
    state["j"]["catalog"][0]["title"] = json!(short);
    state["tabs"][1]["session"] = json!("session_fox_1234_ab");
    state["tabs"][1]["title"] = json!("Follow up");
    state["tabs"].as_array_mut().unwrap().extend([
        json!({"id":103,"pane":"third","session":"managed","online":true,"here":true,
            "managed":true,"role":{"role":"research.analyst","seat":"research-analyst@lab"},
            "title":"Agent chat","name":"This Mac","running":false,"waiting":0}),
        json!({"id":104,"pane":"fourth","session":"release","online":true,"here":true,
            "agent_label":"press.editor","title":"Release notes","name":"This Mac","running":false,"waiting":0}),
        json!({"id":105,"pane":"fifth","session":"package","online":true,"here":true,
            "agent_label":"qa.verify","title":"Verify package","name":"This Mac","running":false,"waiting":0}),
    ]);
    publish(&mut app, &state);
    assert!(app.find(r#"#jcode-tab-102 >> ~"🦊""#).is_some());
    assert!(app.find(r#"#jcode-tab-103 >> ~"Researcher""#).is_some());
    for (field, shot) in [(tab.as_str(), "tabs-hover"), (header, "header-hover")] {
        let initial = caption_x(&mut app, field, title);
        let outer = app.bounds(field);
        let count = |a: &mut TestApp| a.texts().iter().filter(|s| s.as_str() == title).count();
        let before = count(&mut app);
        app.hover(field);
        assert!(
            app.wait_until(|a| count(a) > before),
            "Missing tooltip on {field}"
        );
        app.frames(60);
        assert!(
            caption_x(&mut app, field, title) < initial - 2.,
            "No scroll on {field}"
        );
        assert_eq!(app.bounds(field), outer);
        if std::env::var_os("ASTRA_TEST_RENDER").is_some() {
            let since = std::time::Instant::now();
            assert!(app.wait_until(|_| since.elapsed().as_millis() >= 180));
        }
        capture(&mut app, shot, 1440, HEIGHT as u32);
        app.hover("#draft");
        app.frames(30);
        assert!((caption_x(&mut app, field, title) - initial).abs() < 1.);
    }
    state["tabs"][0]["title"] = json!("Manual rename…");
    state["tabs"][0]["full_title"] = Json::Null;
    state["j"]["catalog"][0]["title"] = json!("Manual rename…");
    publish(&mut app, &state);
    for field in [tab.as_str(), header] {
        caption_x(&mut app, field, "Manual rename…");
    }
    assert!(!app.texts().iter().any(|s| s == title));
    assert!(
        !actions
            .borrow()
            .iter()
            .any(|e| matches!(e["op"].as_str(), Some("tab" | "open" | "rename")))
    );
}
