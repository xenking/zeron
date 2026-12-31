//! Ask and work indicators through the native sidebar and tab strip.
use super::*;

fn badge(app: &mut TestApp, selector: &str, status: &str) {
    let target = format!(r#"{selector} >> "{status}""#);
    assert!(app.shown(&target), "Missing {target}\n{}", app.tree());
}

#[test]
fn background_requests_beat_work_in_swarm_and_split_tabs() {
    let (Shell { mut app, .. }, mut s) = header::populated(1440.);
    s["tabs"][0]["pane"] = json!("current");
    s["pane"] = json!("current");
    s["j"]["workers"] = json!([]);
    s["tabs"][0]["running"] = json!(true);
    s["tabs"][0]["session_status"] = json!("idle");
    s["tabs"][1]["running"] = json!(true);
    s["tabs"][1]["waiting"] = json!(1);
    s["tabs"][1]["decision_routed"] = json!(true);
    s["tabs"][1]["session_status"] = json!("running");
    s["tabs"].as_array_mut().unwrap().extend([
        json!({"id":103,"pane":"seat","session":"review","managed":true,"here":true,
            "online":true,"title":"Review API changes","name":"This Mac","running":true,
            "waiting":0,"session_status":"running"}),
        json!({"id":104,"pane":"other","session":"review","here":false,"online":true,
            "title":"Other machine","name":"Lab","running":true,"waiting":0}),
    ]);
    s["seat_by_session"] =
        json!({"review":{"seat":"review@lab","role":"advisor","status":"needs_input"}});
    s["j"]["catalog"] = json!([
        {"id":"current","title":"Project controls","working_dir":"/fixture/jcode-desktop"},
        {"id":"restore","title":"Restore drafts","working_dir":"/fixture/jcode"},
        {"id":"build","title":"Update sidebar","parent_id":"restore","swarm_status":"running"}
    ]);
    s["j"]["sidebar_sessions"] = json!([{"id":"build","waiting":true,"running":true}]);
    publish(&mut app, &s);
    let root = r#"#shell-sidebar >> role:button "Restore drafts""#;
    badge(&mut app, root, "Awaiting Input");
    badge(
        &mut app,
        r#"#shell-sidebar >> role:button "Project controls""#,
        "Working",
    );
    badge(&mut app, "#jcode-tab-102", "Awaiting Input");
    badge(&mut app, BUILD, "Awaiting Input");
    badge(&mut app, "#jcode-tab-103", "Awaiting Input");
    badge(&mut app, REVIEW, "Awaiting Input");
    assert!(app.find("#jcode-tab-104").is_none());
    let active = format!("#jcode-tab-{}", s["id"]);
    badge(&mut app, &active, "Working");
    capture(&mut app, "tabs-background-requests", 1440, HEIGHT as u32);
    app.click("#jcode-active");
    app.frames(48);
    badge(&mut app, BUILD, "Awaiting Input");
    badge(&mut app, root, "Working");
    app.click("#jcode-projects");
    app.frames(48);
    s["tabs"][1]["decision_routed"] = json!(false);
    publish(&mut app, &s);
    badge(&mut app, root, "Working");
    badge(&mut app, "#jcode-tab-102", "Working");
    s["tabs"][1]["decision_routed"] = json!(true);
    publish(&mut app, &s);

    let split = json!([{"kind":"row","key":"current","children":[
        {"kind":"leaf","id":"current"},{"kind":"leaf","id":"second"}
    ]}]);
    app.host
        .set_state(
            "jcode_split_trees",
            Value::from_json(&split.to_string()).unwrap(),
        )
        .unwrap();
    app.frames(48);
    badge(&mut app, &active, "Awaiting Input");
    let before = [REVIEW, BUILD].map(|row| app.bounds(row).y);
    s["id"] = json!(103);
    s["pane"] = json!("seat");
    s["managed"] = json!(true);
    s["j"]["session_id"] = json!("review");
    s["j"]["read_only"] = json!(true);
    s["j"]["sidebar_catalog"] = s["j"]["catalog"].take();
    s["j"]["catalog"] = json!([{"id":"review","title":"Review API changes"}]);
    publish(&mut app, &s);
    badge(&mut app, &active, "Awaiting Input");
    badge(&mut app, "#jcode-tab-103", "Awaiting Input");
    badge(&mut app, BUILD, "Awaiting Input");
    assert_eq!([REVIEW, BUILD].map(|row| app.bounds(row).y), before);
    capture(&mut app, "tabs-split-requests", 1440, HEIGHT as u32);
    s["j"]["sidebar_sessions"][0]["waiting"] = json!(false);
    s["tabs"][1]["waiting"] = json!(0);
    s["seat_by_session"]["review"]["status"] = json!("running");
    publish(&mut app, &s);
    for target in [BUILD, REVIEW, &active, "#jcode-tab-103"] {
        badge(&mut app, target, "Working");
    }
}

#[test]
fn idle_tabs_have_no_empty_close_slot_and_keep_hover_bounds() {
    let (Shell { mut app, .. }, mut s) = header::populated(1440.);
    let long = "Check a long title all the way to the last word when the tab is hovered";
    s["tabs"][0]["title"] = json!(long);
    s["j"]["workers"] = json!([]);
    s["j"]["catalog"] = json!([]);
    publish(&mut app, &s);
    capture(&mut app, "tabs-compact", 1440, HEIGHT as u32);
    let first = format!("#jcode-tab-{}", s["id"]);
    let left = app.bounds(&first);
    let right = app.bounds("#jcode-tab-102");
    assert!((185.0..=194.).contains(&left.width), "{left:?}");
    let gap = right.x - left.x - left.width;
    assert!((-0.5..=3.).contains(&gap), "{left:?}, {right:?}");
    app.hover(&first);
    app.frames(48);
    let close = app.bounds(&format!(r#"{first} >> role:button "Close tab""#));
    assert!(
        close.x >= left.x && close.x + close.width <= left.x + 26.,
        "{close:?}"
    );
    assert_eq!(app.bounds(&first), left);
    assert_eq!(app.bounds("#jcode-tab-102"), right);
    assert_eq!(app.error(), None);
}

#[test]
fn child_catalog_wait_stays_on_its_owner_and_tab_badges_clear_the_next_icon() {
    let (Shell { mut app, .. }, mut s) = header::populated(1440.);
    let parent = r#"#shell-sidebar >> role:button "Project controls""#;
    let child = r#"#shell-sidebar >> role:button "Review first turn""#;
    let tab = format!("#jcode-tab-{}", s["id"]);
    let pane = s["pane"].as_str().unwrap().to_owned();
    let indicator = format!("#session-tab-{pane}-state");
    prepare_text(&mut app, 1440, HEIGHT as u32);
    publish(&mut app, &s);
    badge(&mut app, child, "Awaiting Input");
    assert!(!app.shown(&format!(r#"{parent} >> "Awaiting Input""#)));
    assert!(!app.shown(&indicator));
    s["tabs"][0]["running"] = json!(true);
    s["tabs"][0]["session_status"] = json!("running");
    s["j"]["catalog"][0]["status"] = json!("Waiting");
    publish(&mut app, &s);
    badge(&mut app, &tab, "Awaiting Input");
    badge(&mut app, parent, "Awaiting Input");
    let selected = app.bounds(&tab);
    let mark = app.bounds(&indicator);
    let tile = app.bounds("#session-tab-second-tile-1");
    let gap = tile.x - mark.x - mark.width;
    assert!((9.0..=12.0).contains(&gap), "{mark:?} {tile:?}");
    let highlight = app.bounds("#session-tab-chosen");
    assert!(
        (highlight.width - selected.width).abs() < 1. && highlight.x + highlight.width < tile.x,
        "{highlight:?} {selected:?} {tile:?}"
    );
    capture(&mut app, "tabs-adjacent-badges", 1440, HEIGHT as u32);
}
