//! Drive the real shell with independent project and active workspace scopes.
use super::*;

fn publish(app: &mut TestApp, state: &Json) {
    app.host
        .shared("astra", Value::Nil)
        .set(Value::from_json(&state.to_string()).unwrap());
    app.frames(26);
    assert_eq!(app.error(), None);
}

pub(super) fn populated(width: f32) -> (Shell, Json) {
    let mut window = shell(width);
    let app = &mut window.app;
    let mut s: Json =
        serde_json::from_str(&app.host.shared("astra", Value::Nil).get().to_json()).unwrap();
    s["name"] = json!("This Mac");
    s["new_draft"] = json!(false);
    s["draft"]["text"] = json!("");
    let a = "/fixture/jcode-desktop";
    let b = "/fixture/jcode";
    let pane = s["pane"].clone();
    let id = s["id"].clone();
    s["tabs"] = json!([
        {"id":id,"session":"current","pane":pane,"online":true,"here":true,"title":"Project controls","name":"This Mac","cwd":a,"running":false,"waiting":0},
        {"id":102,"session":"restore","pane":"second","online":true,"here":true,"title":"Restore drafts","name":"This Mac","cwd":b,"running":false,"waiting":0}
    ]);
    let j = &mut s["j"];
    j["working_dir"] = json!(a);
    j["model"] = json!("claude-opus-4-6");
    j["provider"] = json!("anthropic");
    j["routes"] = json!([{"model":"claude-opus-4-6","provider":"anthropic","api_method":"direct","available":true,"detail":"Direct","reasoning_efforts":["low","medium","high","max"]}]);
    j["effort"] = json!("high");
    j["session_efforts"] = j["routes"][0]["reasoning_efforts"].clone();
    j["speed"] = json!("standard");
    j["speed_options"] = json!([{"mode":"standard","availability":"available"},{"mode":"fast","availability":"available"}]);
    j["models"] = json!(["claude-opus-4-6", "gpt-5.4"]);
    j["prompt_tokens"] = json!(38_000);
    j["catalog"] = json!([
        {"id":"current","title":"Project controls","working_dir":a,"status":"Idle"},
        {"id":"meter","title":"Context meter","working_dir":a,"agent_label":"Developer","parent_id":"current","status":"Running"},
        {"id":"review","title":"Review first turn","working_dir":a,"agent_label":"Reviewer","parent_id":"current","status":"Waiting"},
        {"id":"restore","title":"Restore drafts","working_dir":b,"status":"Idle"},
        {"id":"test","title":"Queue behavior","working_dir":b,"agent_label":"QA","parent_id":"restore","status":"Idle"},
        {"id":"fleet","title":"Fleet navigation","working_dir":"/fixture/openrig","status":"Idle"}
    ]);
    j["workers"] = json!([
        {"session_id":"meter","agent_label":"Developer","parent_session_id":"current","status":"running","working_dir":a},
        {"session_id":"review","agent_label":"Reviewer","parent_session_id":"current","status":"waiting","working_dir":a}
    ]);
    let edit = "Saved\n\nFile diff:\n```diff\n--- ui/screens/chat/composer.luau\n+++ ui/screens/chat/composer.luau\n@@ -1 +1 @@\n-old\n+new\n```";
    j["rows"] = json!([
        {"id":"header-question","role":"user","text":"Покажи в чате обе папки и ветки. Хочу видеть общий diff и быстро открывать файлы каждого проекта."},
        {"id":"header-answer","role":"assistant","text":"Обе папки доступны в этом чате. Рабочая копия агента — `jcode-desktop`. Вторую папку добавил в контекст."},
        {"id":"read","role":"tool","text":"Read 2 folders","detail":{"name":"read","complete":true,"input":{"path":"/fixture/jcode-desktop/"}}},
        {"id":"header-edit","role":"tool","text":edit,"detail":{"name":"edit","complete":true,"input":{"file_path":"ui/screens/chat/composer.luau"}}},
        {"id":"test","role":"tool","text":"2 checks passed","detail":{"name":"test","complete":true}},
        {"id":"three","role":"assistant","text":"У каждой папки своя ветка. Нажми на счётчик изменений, чтобы посмотреть общий diff или выбрать один репозиторий."}
    ]);
    s["seat_by_session"] = json!({"fleet":{"seat":"operator@kernel","role":"operator"}});
    let w = &mut s["workspace"];
    w["can_browse"] = json!(true);
    w["session"] = json!("current");
    w["local_owner"] = json!(true);
    w["cwd"] = json!(a);
    w["branch"] = json!("feat/delta-ux");
    w["head"] = json!("6cde43fa39");
    s["folders"] = json!({"can_add":true,"can_switch":true,"can_remove":true,"git":true,"added":5942,"removed":1667,
        "roots":[{"path":a,"name":"jcode-desktop","primary":true,"available":true,"can_browse":true,
        "git":true,"head":"6cde43fa3968","branch":"feat/delta-ux","added":4608,"removed":1209,
        "subject":"Refine the composer controls","author":"Desktop","time":"Today"},
        {"path":b,"name":"jcode","primary":false,"available":true,"can_browse":true,"git":true,
        "head":"7e0ba3213643","branch":"master","added":1334,"removed":458,"subject":"Restore drafts"}]});
    // Use the workspace's real receipt reader on these synthetic in-memory rows.
    let mut workspace = crate::workspace::Workspace::default();
    workspace.bind("fixture", "current", a, true, None, &[]);
    let token = s["token"].clone();
    app.host.function("jcode.turn_diff", move |value| {
        let request: Json = serde_json::from_str(&value.to_json()).unwrap();
        if request["token"] != token || request["id"] != "header-edit" {
            return Value::Nil;
        }
        let receipt = format!("edit\n{edit}");
        let comparison = workspace
            .recorded_diff(
                "header-edit",
                [
                    ("header-question", "user", ""),
                    ("header-edit", "tool", receipt.as_str()),
                    ("three", "assistant", ""),
                ],
            )
            .unwrap();
        Value::record([("diff", Value::from(comparison.diff.as_str()))])
    });
    publish(app, &s);
    window.actions.borrow_mut().clear();
    (window, s)
}

#[test]
fn project_menu_arrow_keys_activate_the_visible_folder_action() {
    let (Shell { mut app, actions }, _) = populated(1440.);
    app.click("#context-folder");
    app.frames(20);
    assert!(app.tree().contains("Remove from context"));
    app.keys("ArrowUp");
    app.keys("Enter");
    app.frames(20);
    let log = actions.borrow();
    let removed: Vec<_> = log
        .iter()
        .filter(|v| v["op"] == "folders" && v["arg"]["action"] == "remove")
        .collect();
    assert_eq!(removed.len(), 1, "{log:?}");
    assert_eq!(removed[0]["arg"]["value"], "/fixture/jcode");
}

#[test]
fn title_two_branches_and_controls_stay_with_the_composer() {
    for width in [1440., 1050., 832.] {
        let (Shell { mut app, actions }, _) = populated(width);
        capture(
            &mut app,
            &format!("header-{}", width as u32),
            width as u32,
            HEIGHT as u32,
        );
        let title = app.bounds("#chat-header-title");
        let chip = app.bounds("#jcode-project");
        let diff = app.bounds("#jcode-changes");
        let add = app.bounds("#add-context");
        assert!(
            title.y + title.height <= chip.y + 1. || title.x + title.width <= chip.x + 1.,
            "{title:?} {chip:?}"
        );
        assert!(
            chip.x + chip.width <= diff.x + 1.
                && diff.x + diff.width <= add.x + 1.
                && add.x + add.width <= width + 1.,
            "{chip:?} {diff:?} {add:?}"
        );
        assert!(app.texts().iter().any(|v| v == "+5,942"));
        assert!(app.texts().iter().any(|v| v == "−1,667"));
        let second = if width == 1440. {
            "#context-folder"
        } else {
            "#context-folders"
        };
        app.click(second);
        app.frames(15);
        assert_eq!(app.error(), None);
        let contents = app.texts().join("\n");
        assert!(
            contents.contains("master · 7e0ba32136") && contents.contains("Remove from context"),
            "{contents}"
        );
        capture(
            &mut app,
            &format!("folder-{}", width as u32),
            width as u32,
            HEIGHT as u32,
        );
        app.keys("Escape");
        app.frames(15);
        app.click("#add-context");
        app.frames(10);
        assert!(
            actions
                .borrow()
                .iter()
                .any(|v| v["op"] == "folders" && v["arg"]["action"] == "add")
        );
        app.click("#jcode-changes");
        app.frames(14);
        let contents = app.texts().join("\n");
        assert!(
            contents.contains("+4,608") && contents.contains("+1,334"),
            "{contents}"
        );
        capture(
            &mut app,
            &format!("changes-{}", width as u32),
            width as u32,
            HEIGHT as u32,
        );
        assert!(
            !actions
                .borrow()
                .iter()
                .any(|v| v["op"] == "send" || v["op"] == "new")
        );
    }
}

#[test]
fn remote_draft_uses_a_host_path_and_stale_dialog_cannot_retarget() {
    let (Shell { mut app, actions }, mut state) = populated(1320.);
    state["new_draft"] = json!(true);
    state["j"]["session_id"] = Json::Null;
    state["tabs"][0]["session"] = Json::Null;
    state["j"]["rows"] = json!([]);
    state["folders"] = json!({"roots":[],"remote_switch":true});
    publish(&mut app, &state);
    assert!(app.find("#chat-header-title").is_none());
    assert!(app.find("#add-context").is_none());
    app.click("#jcode-project");
    app.frames(16);
    app.fill("#remote-folder-path", "relative");
    app.keys("Enter");
    app.frames(8);
    assert!(app.find("#remote-folder-path").is_some());
    app.fill("#remote-folder-path", "/work/project one");
    app.keys("Enter");
    app.frames(24);
    let switches = || {
        actions
            .borrow()
            .iter()
            .filter(|a| a["op"] == "folders" && a["arg"]["action"] == "switch")
            .cloned()
            .collect::<Vec<_>>()
    };
    assert_eq!(switches().len(), 1);
    assert_eq!(switches()[0]["arg"]["value"], "/work/project one");
    app.click("#jcode-project");
    app.frames(16);
    app.fill("#remote-folder-path", "/no/retarget");
    state["token"] = json!("new-machine");
    publish(&mut app, &state);
    assert!(app.find("#remote-folder-path").is_none());
    assert_eq!(switches().len(), 1);
}

#[test]
fn context_files_only_open_for_the_requested_tab_session_and_root() {
    for change in ["confirmed", "rejected", "switched", "reconnected"] {
        let (Shell { mut app, actions }, mut s) = populated(1440.);
        app.click("#context-folder");
        app.frames(20);
        app.click(r#""Open files""#);
        app.frames(12);
        assert!(
            actions.borrow().iter().any(|e| e["op"] == "folders"
                && e["arg"]["action"] == "select"
                && e["arg"]["value"] == "/fixture/jcode"),
            "{:?}",
            actions.borrow()
        );
        let panel = app.host.shared("astra.panel", Value::Nil);
        assert_ne!(panel.get().to_json(), r#""Files""#);
        // Selecting an extra root replaces the working checkout with a read-only context.
        let mut context = crate::workspace::Workspace::default();
        context.bind_context("This Mac", "current", "/fixture/jcode", None);
        s["workspace"] = json!(context.view);
        match change {
            "rejected" => s["workspace"]["cwd"] = json!("/fixture/jcode-desktop"),
            "switched" => s["token"] = json!("different-tab"),
            "reconnected" => s["workspace"]["session"] = json!("different-session"),
            _ => {}
        }
        publish(&mut app, &s);
        assert_eq!(
            panel.get().to_json() == r#""Files""#,
            change == "confirmed",
            "{change}"
        );
    }
}

#[test]
fn title_menu_shares_real_session_actions_and_dismisses_on_focus_change() {
    let (Shell { mut app, actions }, mut state) = populated(1440.);
    app.hover("#chat-header-title");
    app.frames(28);
    assert!(!app.shown(".pane-grip"));
    app.click("#chat-header-title");
    app.frames(40);
    let tree = app.tree();
    assert!(
        tree.contains("Rename") && tree.contains("Move to collection") && tree.contains("Copy"),
        "{tree}"
    );
    assert!(!tree.contains("Mark as unread") && !tree.contains("Move to project"));
    capture(&mut app, "chat-actions", 1440, HEIGHT as u32);
    state["token"] = json!("next-pane");
    app.host
        .shared("astra", Value::Nil)
        .set(Value::from_json(&state.to_string()).unwrap());
    app.frames(32);
    assert!(!app.tree().contains("Move to collection"));
    assert!(
        actions
            .borrow()
            .iter()
            .all(|r| !matches!(r["op"].as_str(), Some("rename" | "send" | "open")))
    );
    assert_eq!(app.error(), None);
}

#[test]
fn sidebar_project_button_creates_a_draft_without_hover() {
    let (Shell { mut app, actions }, _) = populated(1440.);
    capture(&mut app, "project-buttons", 1440, HEIGHT as u32);
    app.click(r#"role:button "New chat in jcode-desktop""#);
    app.frames(20);
    assert!(
        actions
            .borrow()
            .iter()
            .any(|a| a["op"] == "new" && a["arg"]["project"] == "/fixture/jcode-desktop")
    );
}
