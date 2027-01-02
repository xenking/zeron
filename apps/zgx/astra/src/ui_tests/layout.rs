//! Use the application's native shell, not an isolated example of the widgets.
use super::*;
use serde_json::Value as Json;
use std::{cell::RefCell, rc::Rc};

#[path = "header.rs"]
mod header;
#[path = "linked_work.rs"]
mod linked_work;
mod panel_resize;
#[path = "sidebar.rs"]
mod sidebar;
#[path = "../surfaces/ui_tests.rs"]
mod surfaces;
#[path = "tool_result.rs"]
mod tool_result;
#[path = "transcript.rs"]
mod transcript;

const MODEL: &str = r#"#chat-composer >> role:button "Model""#;
const CURRENT: &str = r#"#shell-sidebar >> role:button "Current work""#;
const WAITING: &str = r#"#shell-sidebar >> role:button "Needs review""#;
const OLD: &str = r#"#shell-sidebar >> role:button "Archived task""#;
const LONG: &str =
    "Project with an unusually long name that will exceed the entire width of a compact composer";
const HEIGHT: f32 = 810.;

struct Shell {
    app: TestApp,
    actions: Rc<RefCell<Vec<Json>>>,
}

fn shell(width: f32) -> Shell {
    shell_with_storage(width, None)
}

fn shell_with_storage(width: f32, storage: Option<&std::path::Path>) -> Shell {
    let tmp = tempfile::tempdir().unwrap();
    let store = crate::profile::Store::open(tmp.path().join("profile")).unwrap();
    let mut state = Desktop::new(store).unwrap().state();
    let actions = Rc::new(RefCell::new(Vec::new()));
    let capture = actions.clone();
    let app = TestApp::with_desktop(|rt| {
        let host = ScriptHost::new(
            rt,
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../ui/app.luau"),
        );
        let host = if let Some(dir) = storage {
            host.storage(dir)
        } else {
            host
        };
        host.shared("window", "main");
        host.shared("platform", "macos");
        host.shared("jcode", true);
        crate::shell_services(&host);
        host.shared("astra", Value::from_json(&state.to_string()).unwrap());
        host.action("astra", move |action| {
            capture
                .borrow_mut()
                .push(serde_json::from_str(&action.to_json()).unwrap())
        });
        host.window_size(rt.signal((width, HEIGHT)));
        host
    });
    app.ui.scene.borrow_mut().resize(width, HEIGHT);
    crate::desktop::voice_editor::install(&app.host, &app.ui);
    app.frames(10);
    let project = format!("/fixture/{LONG}");
    let model = format!("provider/{}-large-preview", LONG.replace(' ', "-"));
    state["name"] = json!(format!("New workstation · {LONG}"));
    state["draft"]["text"] = json!("Keep this draft");
    let j = &mut state["j"];
    j["online"] = json!(true);
    j["capabilities"] = json!(["runtime_commands", "skill_message_v1"]);
    j["session_id"] = json!("current");
    j["working_dir"] = json!(project);
    j["model"] = json!(model);
    j["models"] = json!([model, "Other model"]);
    j["status"] = json!("Idle");
    j["prompt_tokens"] = json!(12_000);
    j["budget"] = json!(100_000);
    j["catalog"] = json!([
        {"id":"current","title":"Current work","working_dir":project,"status":"Idle","updated_at_ms":2_000_000_000_000_u64},
        {"id":"pending","title":"Needs review","working_dir":project,"status":"Waiting","updated_at_ms":1_000_000_000_000_u64},
        {"id":"old","title":"Archived task","working_dir":project,"status":"Idle","archived":true},
        {"id":"empty","title":"No timestamp","working_dir":"/fixture/other","status":"Idle"}
    ]);
    j["rows"] = json!([{"id":"one","role":"user","text":"Check the layout"},{"id":"two","role":"assistant","text":"Review changes"}]);
    app.host
        .shared("astra", Value::Nil)
        .set(Value::from_json(&state.to_string()).unwrap());
    app.frames(45);
    assert_eq!(app.error(), None);
    actions.borrow_mut().clear();
    Shell { app, actions }
}

fn focused(app: &mut TestApp) -> String {
    app.tree()
        .lines()
        .find(|line| line.contains(" focused"))
        .unwrap_or("")
        .to_string()
}

#[test]
fn responsive_long_names_keep_title_actions_and_composer_targets_separate_in_both_themes() {
    for width in [832., 1440.] {
        let Shell { mut app, actions } = shell(width);
        for _ in 0..2 {
            assert!(app.host.run_command("theme"));
            app.frames(30);
            for selector in [
                "#fleet",
                "#inbox",
                "#jcode-composer-menu",
                "#jcode-project",
                "#draft",
                "#send",
                MODEL,
                "#composer-context",
            ] {
                let rect = app.bounds(selector);
                assert!(
                    rect.width >= 20.
                        && rect.height >= 20.
                        && rect.x >= -0.5
                        && rect.y >= -0.5
                        && rect.x + rect.width <= width + 0.5
                        && rect.y + rect.height <= HEIGHT + 0.5,
                    "{selector} at {width}: {rect:?}"
                );
            }
            crate::ui_tests::capture(
                &mut app,
                &format!("controls-{}", width as u32),
                width as u32,
                HEIGHT as u32,
            );
            let fleet = app.bounds("#fleet");
            let inbox = app.bounds("#inbox");
            assert!(fleet.x + fleet.width <= inbox.x + 0.5);
            let menu = app.bounds("#jcode-composer-menu");
            let send = app.bounds("#send");
            let context = app.bounds("#composer-context");
            let model = app.bounds(MODEL);
            let project = app.bounds("#jcode-project");
            let frame = app.bounds("#chat-composer");
            assert!(
                project.y + project.height <= app.bounds("#draft").y,
                "project {project:?} model {model:?} menu {menu:?}"
            );
            assert!(
                context.x + context.width <= menu.x
                    && menu.x + menu.width < model.x
                    && menu.x >= frame.x
                    && send.x + send.width <= frame.x + frame.width + 1.
            );
            assert!(
                context.x >= frame.x && model.x + model.width <= frame.x + frame.width + 1.,
                "{model:?} {context:?} {frame:?}"
            );
            assert!(
                (send.x + send.width - model.x - model.width).abs() <= 10.,
                "send {send:?} context {context:?} model {model:?}"
            );
            let before = app.bounds("#jcode-composer-menu");
            app.hover("#jcode-composer-menu");
            app.frames(12);
            let after = app.bounds("#jcode-composer-menu");
            assert_eq!(
                (before.x, before.y, before.width, before.height),
                (after.x, after.y, after.width, after.height)
            );
            assert_eq!(app.error(), None);
        }
        assert!(
            !actions
                .borrow()
                .iter()
                .any(|event| event["op"] == "open" || event["op"] == "send")
        );
    }
}

#[test]
fn native_sidebar_single_line_search_active_and_account_actions_are_separate() {
    let Shell { mut app, actions } = shell(1320.);
    let search = r#"#shell-sidebar >> role:button "Search""#;
    let header = app.bounds("#jcode-active");
    let find = app.bounds(search);
    let top = app.bounds("#sidebar-actions");
    assert!(
        (0.0..=10.0).contains(&(header.y - top.y - top.height)),
        "{top:?} {header:?}"
    );
    let pending = app.bounds(WAITING);
    let current = app.bounds(CURRENT);
    let account = app.bounds("#connect");
    let sidebar = app.bounds("#shell-sidebar");
    assert!(
        account.x + account.width <= sidebar.x + sidebar.width,
        "{account:?} {sidebar:?}"
    );
    assert!(find.y + find.height <= header.y + 1. && header.y + header.height <= pending.y);
    assert!(
        pending.height >= 26.
            && pending.height <= 32.
            && pending.y + pending.height <= current.y + 1.
    );
    assert!(current.height == pending.height && current.y + current.height < account.y);
    assert!(app.find(r#"#jcode-active >> ~"1""#).is_some());
    app.click("#jcode-active");
    app.frames(40);
    assert!(app.find(WAITING).is_some() && app.find(CURRENT).is_none());
    assert!(app.find(r#"#shell-sidebar >> ~"Needs you""#).is_some());
    app.click("#jcode-projects");
    app.frames(40);
    assert!(app.find(CURRENT).is_some());
    app.host
        .set_state("shell_sidebar_compact", Value::Bool(true))
        .unwrap();
    app.frames(40);
    assert!(app.bounds(WAITING).height <= 32.);
    app.host
        .set_state("shell_sidebar_compact", Value::Bool(false))
        .unwrap();
    app.frames(40);
    assert_eq!(app.bounds(WAITING).height, pending.height);
    app.click(search);
    app.frames(24);
    assert!(app.find("#shell-palette").is_some());
    app.keys("Escape");
    app.frames(45);
    app.click("#connect");
    app.frames(24);
    assert_eq!(
        app.host.shared("astra.panel", Value::Nil).get().to_json(),
        r#""Hosts""#
    );
    assert!(
        !actions
            .borrow()
            .iter()
            .any(|e| matches!(e["op"].as_str(), Some("open" | "send" | "close")))
    );
    assert_eq!(app.error(), None);
}

#[test]
fn sidebar_waiting_first_and_archive_are_stable_across_grouping_and_hide() {
    let Shell { mut app, actions } = shell(1360.);
    app.host
        .set_state("shell_sidebar_activity", Value::Bool(false))
        .unwrap();
    for groups in [json!(["project"]), json!([]), json!(["project"])] {
        app.host
            .set_state(
                "shell_sidebar_organize",
                Value::from_json(&groups.to_string()).unwrap(),
            )
            .unwrap();
        app.frames(45);
        let side = app.bounds("#shell-sidebar");
        let pending = app.bounds(WAITING);
        let current = app.bounds(CURRENT);
        assert!(side.width > 150. && side.width <= 360. && pending.width <= side.width);
        assert!(
            pending.height >= 20.
                && pending.height <= 62.
                && pending.y + pending.height <= current.y + 0.5,
            "{pending:?}, {current:?}"
        );
        assert!(app.tree().contains("No timestamp"));
        assert!(!app.texts().iter().any(|text| {
            text.strip_suffix('w')
                .and_then(|value| value.parse::<u64>().ok())
                .is_some_and(|weeks| weeks > 1000)
        }));
        if app.find(OLD).is_none() {
            app.click(r#"#shell-sidebar >> "Archived""#);
            app.frames(45);
        }
        assert!(app.find(OLD).is_some());
        app.hover(OLD);
        app.frames(12);
        assert!(
            app.find(&format!(r#"{OLD} >> role:button "Unarchive""#))
                .is_none()
        );
    }
    app.click("#draft");
    app.frames(8);
    for _ in 0..2 {
        assert!(app.host.run_command("shell.toggle_sidebar"));
        app.frames(45);
        assert_eq!(app.text("#draft"), "Keep this draft");
        assert!(
            focused(&mut app).contains("#draft"),
            "{}",
            focused(&mut app)
        );
    }
    assert!(app.find(CURRENT).is_some());
    assert!(
        !actions
            .borrow()
            .iter()
            .any(|e| matches!(e["op"].as_str(), Some("open" | "send" | "close")))
    );
    assert_eq!(app.error(), None);
}

#[test]
fn project_and_flat_order_survive_reopening_a_private_window() {
    let dir = tempfile::tempdir().unwrap();
    let set = "shell_sidebar_organize";
    for groups in [json!(["project"]), json!([])] {
        {
            let Shell { app, .. } = shell_with_storage(1360., Some(dir.path()));
            app.host
                .set_state(set, Value::from_json(&groups.to_string()).unwrap())
                .unwrap();
            app.frames(40);
            app.host.save();
        }
        let Shell { mut app, .. } = shell_with_storage(1360., Some(dir.path()));
        let restored = app
            .host
            .states()
            .into_iter()
            .find(|(name, _)| name.ends_with("::shell_sidebar_organize"))
            .unwrap()
            .1;
        assert_eq!(
            serde_json::from_str::<Json>(&restored.to_json()).unwrap(),
            groups
        );
        let pending = app.bounds(WAITING);
        let current = app.bounds(CURRENT);
        assert!(pending.y + pending.height <= current.y + 0.5);
        assert_eq!(app.error(), None);
    }
}

#[test]
fn split_tabs_keep_hit_targets_when_hovering_scrolling_and_switching() {
    const LEFT: &str = "#jcode-tab-1";
    const RIGHT: &str = "#jcode-tab-2";
    let Shell { mut app, actions } = shell(1440.);
    let signal = app.host.shared("astra", Value::Nil);
    let mut state: Json = serde_json::from_str(&signal.get().to_json()).unwrap();
    state["j"]["catalog"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id":"other","title":"Another view","status":"Idle"}));
    state["j"]["rows"]=Json::Array((0..90).map(|n| json!({"id":format!("row-{n}"),"role":if n%2==0 {"user"}else{"assistant"},"text":format!("Message {n} in a scrolling conversation.")})).collect());
    state["pane"] = json!("current");
    state["id"] = json!(1);
    state["tabs"]=Json::Array(["current","pending","empty","other"].into_iter().enumerate().map(|(i,pane)| {
        json!({"id":i+1,"pane":pane,"session":pane,"title":pane,"here":true,"online":true,"name":"This Mac","waiting":0,"running":false})
    }).collect());
    signal.set(Value::from_json(&state.to_string()).unwrap());
    app.frames(20);
    let split = json!([
        {"kind":"row","key":"current","children":[{"kind":"leaf","id":"current"},{"kind":"leaf","id":"empty"}]},
        {"kind":"row","key":"pending","children":[{"kind":"leaf","id":"pending"},{"kind":"leaf","id":"other"}]}
    ]);
    app.host
        .set_state(
            "jcode_split_trees",
            Value::from_json(&split.to_string()).unwrap(),
        )
        .unwrap();
    app.frames(48);
    assert_eq!(app.error(), None);
    let targets = |app: &mut TestApp| {
        [LEFT, RIGHT].map(|selector| {
            let id = app.find(selector).unwrap();
            let hit = app.ui.scene.borrow().hit_bounds(id);
            [hit.x, hit.y, hit.width, hit.height]
        })
    };
    let baseline = targets(&mut app);
    let [left, right] = baseline;
    assert!(left[2] >= 24. && left[3] >= 20. && right[2] >= 24. && right[3] >= 20.);
    assert!(
        left[0] + left[2] <= right[0] + 1. && right[0] + right[2] <= app.bounds("#fleet").x + 1.,
        "{baseline:?}"
    );
    let transcript = "#split-pane-current >> #transcript";
    let start = app
        .tree()
        .lines()
        .filter(|line| line.contains("in a scrolling conversation."))
        .map(str::to_owned)
        .collect::<Vec<_>>();
    app.scroll(transcript, -520.);
    app.frames(12);
    app.hover(RIGHT);
    app.frames(15);
    assert_eq!(targets(&mut app), baseline);
    let scrolled = app
        .tree()
        .lines()
        .filter(|line| line.contains("in a scrolling conversation."))
        .map(str::to_owned)
        .collect::<Vec<_>>();
    assert!(!start.is_empty() && !scrolled.is_empty() && start != scrolled);
    app.hover(LEFT);
    app.frames(12);
    assert_eq!(targets(&mut app), baseline);
    actions.borrow_mut().clear();
    for (n, (selector, expected)) in [(RIGHT, "pending"), (LEFT, "current"), (RIGHT, "pending")]
        .into_iter()
        .enumerate()
    {
        app.click(selector);
        app.frames(3);
        let requests = actions
            .borrow_mut()
            .drain(..)
            .filter(|event| event["op"] == "tab")
            .collect::<Vec<_>>();
        assert_eq!(requests.len(), 1, "{requests:?}");
        let id = if expected == "current" { 1 } else { 2 };
        assert_eq!(requests[0]["arg"]["id"], id);
        state["pane"] = json!(expected);
        state["id"] = json!(id);
        state["token"] = json!(format!("tab-{n}"));
        state["j"]["session_id"] = json!(expected);
        signal.set(Value::from_json(&state.to_string()).unwrap());
        app.frames(5);
        assert_eq!(targets(&mut app), baseline);
        assert_eq!(app.error(), None);
    }
}

#[test]
fn pending_switch_cancel_then_escape_returns_to_same_conversation() {
    let Shell { mut app, actions } = shell(1260.);
    app.click("#draft");
    app.frames(8);
    let signal = app.host.shared("astra", Value::Nil);
    let mut state: Json = serde_json::from_str(&signal.get().to_json()).unwrap();
    state["j"]["pending_model"] = json!("Other model");
    state["j"]["account_reports"] = json!([{"provider":"team","windows":[]}]);
    signal.set(Value::from_json(&state.to_string()).unwrap());
    app.frames(12);
    assert!(app.host.run_command("models"));
    app.frames(30);
    assert!(
        focused(&mut app).contains(r#"textbox "Search""#),
        "{}",
        focused(&mut app)
    );
    app.click(r#"role:button "Cancel switch""#);
    app.frames(12);
    assert_eq!(
        actions
            .borrow()
            .iter()
            .filter(|event| event["arg"]["kind"] == "cancel_model")
            .count(),
        1
    );
    state["j"]["pending_model"] = Json::Null;
    signal.set(Value::from_json(&state.to_string()).unwrap());
    app.frames(10);
    assert!(app.find(r#"role:button "Cancel switch""#).is_none());
    app.click(r#"role:textbox "Search""#);
    app.keys("Escape");
    app.frames(30);
    assert_eq!(
        app.host.shared("astra.panel", Value::Nil).get().to_json(),
        r#""""#
    );
    assert!(
        focused(&mut app).contains("#draft"),
        "after closing Models: {}",
        focused(&mut app)
    );
    assert!(app.host.run_command("models"));
    app.frames(24);
    app.click("#model-picker-account");
    app.frames(16);
    assert_eq!(
        app.host.shared("astra.panel", Value::Nil).get().to_json(),
        r#""""#
    );
    assert!(app.shown("#routing-page"));
    assert!(!focused(&mut app).contains("#draft"));
    assert!(app.host.run_command("dismiss"));
    app.frames(24);
    assert!(
        focused(&mut app).contains("#draft"),
        "after replacing Models: {}",
        focused(&mut app)
    );
    assert_eq!(app.text("#draft"), "Keep this draft");
    assert!(
        !actions
            .borrow()
            .iter()
            .any(|event| event["op"] == "send" || event["arg"]["kind"] == "set_model")
    );
    assert_eq!(app.error(), None);
}

#[test]
fn model_picker_escape_and_command_palette_return_to_the_unsent_draft() {
    fn visible_dialogs(app: &mut TestApp) -> Vec<String> {
        app.tree()
            .lines()
            .filter(|line| {
                line.contains(" dialog ") && !line.contains(" hidden") && !line.contains("Tooltip")
            })
            .map(str::to_owned)
            .collect()
    }
    let Shell { mut app, actions } = shell(1260.);
    app.click("#draft");
    app.frames(8);
    assert!(
        focused(&mut app).contains("#draft"),
        "{}",
        focused(&mut app)
    );
    app.click(MODEL);
    app.frames(30);
    assert!(!visible_dialogs(&mut app).is_empty());
    assert!(app.find("#model-picker-account").is_none()); // No account routes on this host.
    app.keys("Escape");
    app.frames(30);
    app.keys("cmd+/");
    app.frames(24);
    assert!(!visible_dialogs(&mut app).is_empty(), "{}", app.tree());
    app.keys("Escape");
    app.frames(30);
    let visible = visible_dialogs(&mut app);
    assert!(visible.is_empty(), "{visible:?} {}", focused(&mut app));
    assert!(
        focused(&mut app).contains("#draft"),
        "{}",
        focused(&mut app)
    );
    assert!(app.host.run_command("shell.palette"));
    app.frames(24);
    assert!(!focused(&mut app).contains("#draft"));
    app.keys("Escape");
    app.frames(30);
    assert!(
        focused(&mut app).contains("#draft"),
        "{}",
        focused(&mut app)
    );
    assert_eq!(app.text("#draft"), "Keep this draft");
    assert!(
        !actions
            .borrow()
            .iter()
            .any(|event| event["op"] == "send" || event["arg"]["kind"] == "set_model")
    );
    assert_eq!(app.error(), None);
}

#[test]
fn connection_tools_reuse_zeron_panel_and_never_cover_inbox_or_erase_the_draft() {
    for width in [832., 1320.] {
        let Shell { mut app, actions } = shell(width);
        let signal = app.host.shared("astra", Value::Nil);
        let mut state: Json = serde_json::from_str(&signal.get().to_json()).unwrap();
        state["name"] = json!("This Mac");
        state["j"]["status"] = json!("Waiting for capacity");
        state["j"]["revision"] = json!("revision-private");
        state["j"]["machine"] =
            json!({"sharing":"ready","can_restore":true,"transport":"This Mac"});
        state["machine_list"] = json!([
            {"name":"This Mac","key":"here","current":true,"default":true},
            {"name":"Lab","key":"lab","current":false,"saved":true},
            {"name":"SSH · Lab","key":"ssh","current":false,"saved":true,"in_use":true}
        ]);
        state["j"]["capabilities"] = json!(["internal-test-capability"]);
        signal.set(Value::from_json(&state.to_string()).unwrap());
        app.frames(22);
        app.click("#connect");
        app.frames(48);
        assert_eq!(app.error(), None);
        let tree = app.tree();
        assert!(
            tree.contains("Waiting for capacity") && !tree.contains("internal-test-capability"),
            "{tree}"
        );
        let bounds = app.bounds("#session-action");
        let draft = app.bounds("#draft");
        assert!(app.find("#jcode-inspector").is_none());
        assert!(
            bounds.width > 200.
                && bounds.x >= 0.
                && bounds.x + bounds.width <= width
                && bounds.y + bounds.height <= draft.y,
            "{draft:?} {bounds:?}"
        );
        let fleet = app.bounds("#fleet");
        let inbox = app.bounds("#inbox");
        assert!(fleet.x + fleet.width <= inbox.x, "{fleet:?} {inbox:?}");
        capture(
            &mut app,
            &format!("17-connections-{}", width as u32),
            width as u32,
            HEIGHT as u32,
        );
        assert!(app.find("#host-details").is_none());
        assert!(app.find("#machine-default").is_none());
        assert!(!tree.contains("revision-private") && !tree.contains("Jcode · This Mac"));
        assert!(tree.contains("Tabs & drafts · Synced"));
        for label in ["Lab", "SSH · Lab"] {
            assert_eq!(
                app.texts().iter().filter(|s| s.as_str() == label).count(),
                1
            );
        }
        assert!(
            app.find(r##"#machine-2 >> role:button "Forget profile""##)
                .is_some()
        );
        assert!(
            app.find(r##"#machine-3 >> role:button "Forget profile""##)
                .is_none()
        );
        assert!(app.host.run_command("dismiss"));
        app.frames(45);
        assert!(app.find("#session-action").is_none());
        assert_eq!(app.text("#draft"), "Keep this draft");
        assert!(
            !actions
                .borrow()
                .iter()
                .any(|e| matches!(e["op"].as_str(), Some("send" | "close" | "iroh")))
        );
    }
}

#[test]
fn delayed_earlier_page_preserves_the_visible_message_after_reversing_scroll() {
    let Shell { mut app, actions } = shell(1320.);
    let signal = app.host.shared("astra", Value::Nil);
    let mut state: Json = serde_json::from_str(&signal.get().to_json()).unwrap();
    let rows = |start| {
        Json::Array(
            (start..200)
                .map(|n| {
                    json!({
                        "id":format!("row-{n}"), "role":if n%2==0 {"user"}else{"assistant"},
                        "text":format!("Review item {n} in scope.")
                    })
                })
                .collect(),
        )
    };
    state["j"]["clean"] = json!(true);
    state["j"]["capabilities"] = json!(["bounded_history_v1", "clean_history_v1"]);
    state["j"]["rows"] = rows(100);
    state["j"]["earlier"] = json!(true);
    let count = || {
        actions
            .borrow()
            .iter()
            .filter(|e| e["arg"]["kind"] == "earlier")
            .count()
    };
    signal.set(Value::from_json(&state.to_string()).unwrap());
    app.frames(50);
    assert_eq!(count(), 0);
    app.scroll("#transcript", -450.);
    app.frames(22);
    app.scroll("#transcript", -24_000.);
    app.frames(40);
    let trace = |app: &TestApp| {
        [
            "chat.transcript.anchor",
            "chat.transcript.offset",
            "chat.transcript.session",
        ]
        .map(|key| app.host.shared(key, Value::Nil).get().to_json())
    };
    assert_eq!(count(), 1, "{:?}", trace(&app));
    app.scroll("#transcript", 430.);
    app.frames(35);
    let row = r#"~"Review item 108 in scope.""#;
    // The modes have different row heights. Place this prompt at the top
    // so the invariant concerns the reader's anchor in both layouts.
    let top = app.bounds("#transcript").y;
    let delta = app.bounds(row).y - top - 10.;
    app.scroll("#transcript", delta);
    app.frames(35);
    let before = app.bounds(row);
    assert_eq!(count(), 1);
    state["j"]["rows"] = rows(0);
    state["j"]["earlier"] = json!(false);
    signal.set(Value::from_json(&state.to_string()).unwrap());
    app.frames(55);
    assert!(app.find(row).is_some(), "{:?} {}", trace(&app), app.tree());
    let after = app.bounds(row);
    assert!(
        (before.y - after.y).abs() < 3.,
        "{before:?} {after:?} {:?}",
        trace(&app)
    );
    assert_eq!(count(), 1);
    // A mode toggle must include the visible row even if that row was
    // fetched on a previous page, with the same draft still in the editor.
    assert!(app.host.run_command("clean"));
    app.frames(8);
    let toggle = actions
        .borrow()
        .iter()
        .find(|e| e["arg"]["kind"] == "clean")
        .unwrap()
        .clone();
    assert_eq!(toggle["arg"]["anchor"], "row-108", "{:?}", trace(&app));
    assert_eq!(toggle["arg"]["enabled"], false);
    state["j"]["clean"] = json!(false);
    for idx in (0..100).step_by(4).rev() {
        state["j"]["rows"].as_array_mut().unwrap().insert(
            idx,
            json!({"id":format!("extra-{idx}"),"role":"tool","text":"Hidden result"}),
        );
    }
    signal.set(Value::from_json(&state.to_string()).unwrap());
    app.frames(60);
    assert!(app.find(row).is_some(), "{:?}", trace(&app));
    let restored = app.bounds(row);
    assert!(
        (before.y - restored.y).abs() < 3.,
        "{before:?} {restored:?} {:?} {toggle:?}",
        trace(&app)
    );
    assert_eq!(app.text("#draft"), "Keep this draft");
    assert!(!actions.borrow().iter().any(|e| e["op"] == "open"));
    assert_eq!(app.error(), None);
}

#[test]
fn file_panel_is_restored_only_on_the_attached_host_and_without_message_text() {
    let profile = tempfile::tempdir().unwrap();
    for restart in [false, true] {
        let Shell { mut app, .. } = shell_with_storage(1320., Some(profile.path()));
        let signal = app.host.shared("astra", Value::Nil);
        let mut state: Json = serde_json::from_str(&signal.get().to_json()).unwrap();
        let select = |app: &mut TestApp, state: &mut Json, name: &str, online: bool| {
            state["bookmark_key"] = json!(format!("{name}:current"));
            state["j"]["online"] = json!(online);
            signal.set(Value::from_json(&state.to_string()).unwrap());
            app.frames(48);
        };
        assert_eq!(state["j"]["rows"][1]["text"], "Review changes");
        select(&mut app, &mut state, "first", true);
        if !restart {
            assert!(app.host.run_command("shell.toggle_files"));
            app.frames(48);
        }
        assert!(app.bounds("#shell-files").width > 150.);
        select(&mut app, &mut state, "second", true);
        assert!(app.bounds("#shell-files").width < 1.);
        select(&mut app, &mut state, "first", false);
        assert!(app.bounds("#shell-files").width < 1.);
        select(&mut app, &mut state, "first", true);
        assert!(app.bounds("#shell-files").width > 150.);
        assert_eq!(app.error(), None);
        app.host.save();
    }
    let mut folders = vec![profile.path().to_path_buf()];
    let mut saved = 0;
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(folder).unwrap() {
            let entry = entry.unwrap();
            if entry.file_type().unwrap().is_dir() {
                folders.push(entry.path());
            } else {
                let data = std::fs::read(entry.path()).unwrap();
                assert!(!String::from_utf8_lossy(&data).contains("Review changes"));
                saved += 1;
            }
        }
    }
    assert!(saved > 0);
}

#[test]
fn default_clean_setting_and_per_host_full_override_survive_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    for restart in [false, true] {
        let Shell { mut app, .. } = shell_with_storage(1320., Some(dir.path()));
        let signal = app.host.shared("astra", Value::Nil);
        let mut s: Json = serde_json::from_str(&signal.get().to_json()).unwrap();
        s["j"]["rows"] = json!([
            {"id":"success","role":"tool","text":"Done","detail":{"name":"read","complete":true}},
            {"id":"failure","role":"tool","text":"Error","detail":{"name":"exec","failed":true}},
            {"id":"reply","role":"assistant","text":"Tests need attention"}
        ]);
        let select = |app: &mut TestApp, state: &mut Json, name: &str| {
            state["bookmark_key"] = json!(format!("{name}:current"));
            signal.set(Value::from_json(&state.to_string()).unwrap());
            app.frames(32);
            assert_eq!(app.error(), None);
            assert_eq!(app.find("#tool-result-failure").is_some(), name == "alpha");
        };
        select(&mut app, &mut s, "alpha");
        assert!(app.find("#tool-result-success").is_some());
        if !restart {
            app.host
                .set_state("settings_clean_chat_default", Value::Bool(true))
                .unwrap();
            app.frames(28);
            assert!(app.find("#tool-result-success").is_none());
            assert!(app.find("#tool-result-failure").is_none());
            app.click("#transcript-full");
            app.frames(22);
            assert!(app.find("#tool-result-success").is_some());
        }
        select(&mut app, &mut s, "beta");
        assert!(app.find("#tool-result-success").is_none());
        select(&mut app, &mut s, "alpha");
        assert!(app.find("#tool-result-success").is_some());
        app.host.save();
    }
}
