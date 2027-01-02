use super::*;
use jcode_applet_types::compile_express;
use serde_json::json;

fn snapshot() -> AgentApplets {
    let view =
        compile_express(r#"root = ReviewChange("Review patch", "src/ui.rs", "change42")"#).unwrap();
    serde_json::from_value(json!({"instances":[{
        "id":"review", "applet":agent::APPLET_ID,
        "placement":{"kind":"inline","session_id":"a","anchor":{"kind":"end"}},
        "scope":{"kind":"session","session_id":"a"},
        "document":{"title":"Review patch","revision":1,"view":view,"state":{"context":"private"}}
    }]}))
    .unwrap()
}

#[test]
fn agent_guide_examples_compile_with_the_pinned_jcode_server() {
    let mut count = 0;
    let mut reports = 0;
    for block in include_str!("../../SURFACES.md")
        .split("```")
        .skip(1)
        .step_by(2)
    {
        let (kind, body) = block.split_once('\n').unwrap();
        let payload;
        let source = match kind {
            "json" => {
                payload = serde_json::from_str::<Value>(body).unwrap();
                if payload.get("html").is_some() {
                    let doc: api::inline_html::Document = serde_json::from_value(payload).unwrap();
                    doc.validate().unwrap();
                    reports += 1;
                    continue;
                }
                payload["express"]
                    .as_str()
                    .or_else(|| payload["body"]["express"].as_str())
                    .unwrap()
            }
            "text" => body,
            _ => continue,
        };
        let mut sample = snapshot();
        sample.instances[0].document.view = compile_express(source).unwrap();
        let cards = Session::default().replace("a", sample, None, false);
        assert_eq!(cards.len(), 1, "invalid guide example: {source}");
        count += 1;
    }
    assert_eq!(count, 5);
    assert_eq!(reports, 1);
}

#[test]
fn express_review_maps_the_button_back_to_the_original_action() {
    let mut session = Session::default();
    let cards = session.replace("a", snapshot(), Some("m"), false);
    let card = &cards[0];
    let control = &card.view["children"][2]["control"];
    let intent: Intent = serde_json::from_value(json!({
        "session":"a","card":card.id,"revision":"1","control":control,"values":{"note":"yes"}
    }))
    .unwrap();
    let (control, state) = session.mounts[0].prepare("a", &intent).unwrap();
    assert_eq!(control.key.as_deref(), Some("approve"));
    assert_eq!(control.action.action, "review.approve");
    assert_eq!(control.action.args, json!({"change_id":"change42"}));
    assert_eq!(state, json!({"note":"yes","context":"private"}));
    let projection = serde_json::to_string(card).unwrap();
    for private in ["change42", "review.approve", "private"] {
        assert!(!projection.contains(private));
    }
}

fn approval(card: &Card) -> Intent {
    let control = card.view["children"][2]["control"].as_str().unwrap();
    Intent {
        session: "a".into(),
        card: card.id.clone(),
        revision: card.revision.clone(),
        control: control.into(),
        values: Value::Null,
        files: Vec::new(),
    }
}

#[test]
fn handles_expire_on_patch_withdrawal_and_rebinding_even_for_the_same_server_id() {
    let mut session = Session::default();
    let first = session.replace("a", snapshot(), Some("m"), false).remove(0);
    let old = approval(&first);
    let same = session
        .replace("a", snapshot(), Some("later"), false)
        .remove(0);
    assert_eq!(same.id, first.id);
    assert_eq!(
        same.anchor,
        Anchor::AfterMessage {
            message_id: "m".into()
        }
    );
    let mut update = snapshot();
    update.instances[0].document.revision = u64::MAX;
    let second = session.replace("a", update, Some("later"), false).remove(0);
    assert_eq!(second.revision, "18446744073709551615");
    assert_eq!(second.anchor, first.anchor);
    assert!(session.mounts[0].prepare("a", &old).is_err());
    let mut click = approval(&second);
    assert!(session.mounts[0].prepare("a", &click).is_ok());
    assert!(session.mounts[0].prepare("other", &click).is_err());
    click.revision = "1".into();
    assert!(session.mounts[0].prepare("a", &click).is_err());
    assert!(
        session
            .replace("a", AgentApplets::default(), None, false)
            .is_empty()
    );
    assert!(session.mounts.is_empty());
    let rebound = session.replace("a", snapshot(), Some("m"), false).remove(0);
    assert_ne!(rebound.id, first.id);
    assert!(session.mounts[0].prepare("a", &old).is_err());
    let mut stale = approval(&rebound);
    stale.control = old.control;
    assert!(session.mounts[0].prepare("a", &stale).is_err());
}

#[test]
fn only_current_session_mounts_from_the_agent_and_unique_ids_can_receive_input() {
    for kind in [
        "scope",
        "placement",
        "global",
        "background",
        "applet",
        "duplicate",
        "invalid",
    ] {
        let mut snap = snapshot();
        let mount = &mut snap.instances[0];
        match kind {
            "scope" => {
                mount.scope = Scope::Session {
                    session_id: "b".into(),
                }
            }
            "placement" => {
                mount.placement = Placement::Composer {
                    session_id: "b".into(),
                }
            }
            "global" => mount.scope = Scope::Global,
            "background" => mount.placement = Placement::Background,
            "applet" => mount.applet = "plugin.other".into(),
            "duplicate" => snap.instances.push(snap.instances[0].clone()),
            "invalid" => mount.id = "not/an/id".into(),
            _ => unreachable!(),
        }
        let mut session = Session::default();
        assert!(session.replace("a", snap, None, false).is_empty(), "{kind}");
    }
    let mut session = Session::default();
    let mut valid = snapshot();
    valid.requesters.insert("review".into(), "worker".into());
    let card = session.replace("a", valid.clone(), None, false).remove(0);
    assert!(card.forwarded);
    assert!(!serde_json::to_string(&card).unwrap().contains("worker"));
    valid.requesters.insert("review".into(), "another".into());
    assert!(session.replace("a", valid, None, false).is_empty());
}

#[test]
fn access_changes_rebind_controls_but_do_not_reactivate_an_uncertain_reply() {
    let mut session = Session::default();
    let first = session.replace("a", snapshot(), None, false).remove(0);
    let passive = session.replace("a", snapshot(), None, true).remove(0);
    assert!(passive.disabled);
    assert_ne!(first.id, passive.id);
    let active = session.replace("a", snapshot(), None, false).remove(0);
    assert!(!active.disabled);
    assert!(session.mounts[0].prepare("a", &approval(&first)).is_err());
    assert!(session.mounts[0].prepare("a", &approval(&active)).is_ok());
    session.mounts[0].card.disabled = true;
    session.mounts[0].card.notice = Some(UNCONFIRMED);
    for locked in [true, false] {
        let uncertain = session.replace("a", snapshot(), None, locked).remove(0);
        assert!(uncertain.disabled);
        assert_eq!(uncertain.notice, Some(UNCONFIRMED));
        assert!(session.mounts[0].prepare("a", &approval(&active)).is_err());
    }
}

#[test]
fn state_updates_are_distinct_from_replacing_actions_without_a_patch() {
    let mut session = Session::default();
    let first = session.replace("a", snapshot(), None, false).remove(0);
    let mut changed = snapshot();
    changed.instances[0].document.state["note"] = json!("Another device");
    let second = session.replace("a", changed.clone(), None, false).remove(0);
    assert_ne!(second.id, first.id);
    assert_eq!(second.view["children"][1]["value"], "Another device");
    assert!(session.mounts[0].prepare("a", &approval(&first)).is_err());
    changed.instances[0].document.view =
        compile_express(r#"root = Button("Stop", "stop")"#).unwrap();
    assert!(session.replace("a", changed, None, false).is_empty());
}

#[test]
fn allowlisted_controls_accept_only_declared_bound_values() {
    let mut snap = snapshot();
    snap.instances[0].document.view = compile_express(
        r#"root = Card("Options", [
        Select("choice", [{"label":"One","value":"1"},{"label":"Two","value":"2"}]),
        Toggle("Notify", "notify"),
        Button("Confirm", "save"),
        Input("note","Memo")
    ])"#,
    )
    .unwrap();
    let mut session = Session::default();
    let card = session.replace("a", snap, None, false).remove(0);
    let mut click = approval(&card);
    click.values = json!({"choice":"1","notify":false,"note":"\u{03bb}"});
    let (_, state) = session.mounts[0].prepare("a", &click).unwrap();
    assert_eq!(state["notify"], false);
    assert_eq!(state["choice"], "1");
    assert_eq!(state["context"], "private");
    for invalid in [
        json!({"choice":"3"}),
        json!({"notify":"false"}),
        json!({"context":"override"}),
        json!({"note":true}),
        json!({"note":"x".repeat(16*1024+1)}),
        json!({"note":"\u{0000}"}),
        json!(["note"]),
        json!({"unknown":"x"}),
    ] {
        click.values = invalid;
        assert!(session.mounts[0].prepare("a", &click).is_err());
    }
    assert!(
        serde_json::from_value::<Intent>(json!({
            "session":"a","card":"id","revision":"1","control":"x","action":"replace"
        }))
        .is_err()
    );
}

#[test]
fn submitted_applet_fields_keep_types_bounds_and_explicit_clears() {
    let mut sample = snapshot();
    sample.instances[0].document.view = compile_express(r#"root = Card("Run checks", [
        Select("targets", [{"label":"Linux","value":"linux"},{"label":"macOS","value":"mac"}],
          {"field":{"label":"Targets","mode":"multiple","default":["mac"],"required":true}}),
        Input("runs","Count",{"field":{"label":"Runs","mode":"number","min":1,"max":5,"default":2}}),
        Button("Run","run"),
        Select("branch", [{"label":"Local","value":"local"}],
          {"field":{"label":"Branch","mode":"dropdown","default":"local"}})
    ])"#).unwrap();
    let mut session = Session::default();
    let card = session.replace("a", sample.clone(), None, false).remove(0);
    assert_eq!(card.view["children"][0]["value"], json!(["mac"]));
    assert_eq!(card.view["children"][1]["min"], 1);
    let mut answer = approval(&card);
    for invalid in [
        json!({}),
        json!({"targets":[]}),
        json!({"targets":"linux"}),
        json!({"targets":["other"]}),
        json!({"targets":["linux","linux"]}),
        json!({"targets":["mac"],"runs":6}),
        json!({"targets":["mac"],"runs":"3"}),
        json!({"targets":["mac"],"branch":"other"}),
    ] {
        answer.values = invalid;
        assert!(session.mounts[0].prepare("a", &answer).is_err());
    }
    answer.values = json!({"targets":["mac","linux"],"runs":3,"branch":"local"});
    let (_, state) = session.mounts[0].prepare("a", &answer).unwrap();
    assert_eq!(
        state,
        json!({"targets":["mac","linux"],"runs":3,"branch":"local","context":"private"})
    );
    sample.instances[0].document.state = state;
    let card = session.replace("a", sample.clone(), None, false).remove(0);
    let mut answer = approval(&card);
    answer.values = json!({"targets":["linux"],"runs":null,"branch":null});
    let (_, state) = session.mounts[0].prepare("a", &answer).unwrap();
    assert_eq!(
        state,
        json!({"targets":["linux"],"runs":null,"branch":null,"context":"private"})
    );
    sample.instances[0].document.state = state;
    let card = session.replace("a", sample, None, false).remove(0);
    for i in [1, 3] {
        assert!(card.view["children"][i].get("value").is_none());
    }
}

#[test]
fn ask_uses_inert_layout_and_reuses_its_own_choices() {
    let options: Vec<_> = (1..=100)
        .map(|n| json!({"label":format!("File {n}"),"value":n.to_string()}))
        .collect();
    let full = format!(
        r#"root = Grid([Select("files", {}, {{"field":{{"label":"Files","mode":"multiple"}}}})])"#,
        json!(options)
    );
    let view = compile_express(&full).unwrap();
    let tree = ask_layout(&view).unwrap();
    assert_eq!(tree["children"][0], json!({"kind":"select","bind":"files"}));
    for source in [
        r#"root = Button("Run", "run")"#,
        r#"root = Input("note", "Memo")"#,
        r#"root = Tabs("section", [Tab("one","One",[Text("One")])])"#,
        r#"root = List([ListItem("Details",{"on_press":{"action":"inspect"}})])"#,
    ] {
        assert!(ask_layout(&compile_express(source).unwrap()).is_none());
    }
}

#[test]
fn closing_an_incomplete_form_requires_an_explicit_button_and_never_submits() {
    let mut sample = snapshot();
    sample.instances[0].document.view = compile_express(
        r#"root = Card("Close", [
        Input("note","Feedback",{"field":{"label":"Changes","required":true}}),
        ListItem("Open", {"on_press":{"action":"host.close"}}),
        Button("Dismiss","host.close")
    ])"#,
    )
    .unwrap();
    let mut session = Session::default();
    let card = session.replace("a", sample, None, false).remove(0);
    assert!(card.view["children"][1].get("control").is_none());
    let (control, state) = session.mounts[0].prepare("a", &approval(&card)).unwrap();
    assert_eq!(control.action.action, host_action::CLOSE);
    assert_eq!(state, Value::Null);
}

#[test]
fn no_provider_code_host_effects_private_payloads_or_disabled_controls_reach_zgx() {
    let mut snap = snapshot();
    snap.instances[0].document.view = serde_json::from_value(json!({
        "type":"stack","children":[
            {"type":"html","source":"<script>danger()</script>","height":50,"fallback":"Safe fallback"},
            {"type":"future","onclick":"danger()","fallback":"New widget"},
            {"type":"button","label":"Disabled","disabled":true,"on_press":{"action":"disabled"}},
            {"type":"button","label":"Copy","on_press":{"action":"host.copy","args":{"text":"private-clipboard"}}},
            {"type":"button","label":"Visit","on_press":{"action":"host.open_url","args":{"url":"https://invalid.test"}}},
            {"type":"button","label":"Compose","on_press":{"action":"host.send_prompt","args":{"text":"send-me"}}},
            {"type":"image","alt":"Description","source":{"data":"data:image/svg+xml;base64,PHN2Zy8+"}},
            {"type":"image","alt":"Mismatch","source":{"data":"data:image/png;base64,PHN2Zy8+"}}
        ]
    })).unwrap();
    let mut session = Session::default();
    let card = session.replace("a", snap, None, false).remove(0);
    assert!(session.mounts[0].form.controls.is_empty());
    let tree = card.view.to_string();
    for forbidden in [
        "danger()",
        "<script>",
        "host.",
        "private-clipboard",
        "https://",
        "send-me",
        "PHN2Zy8+",
    ] {
        assert!(!tree.contains(forbidden), "{forbidden}");
    }
    assert!(tree.contains("Safe fallback"));
    assert!(tree.contains("New widget"));
    assert!(tree.contains("Description"));
}

#[test]
fn oversized_malformed_and_external_images_never_gain_controls() {
    for view in [
        json!({"type":"image","alt":"local","source":{"path":"/tmp/demo.png"}}),
        json!({"type":"image","alt":"remote","source":{"url":"https://invalid.test/a.png"}}),
        json!({"type":"stack","children":[{"type":"input","bind":"x"},{"type":"input","bind":"x"}]}),
        json!({"type":"table","columns":["1","2"],"rows":[["only one"]]}),
        json!({"type":"table","columns":["1","2"],"rows":vec![["a","b"];300]}),
        json!({"type":"text","text":"x".repeat(65537)}),
        json!({"type":"stack","children":vec![json!({"type":"spacer"});256]}),
    ] {
        let mut snap = snapshot();
        snap.instances[0].document.view = serde_json::from_value(view).unwrap();
        assert!(
            Session::default()
                .replace("a", snap, None, false)
                .is_empty()
        );
    }
}

#[test]
fn drafts_and_files_can_follow_progress_but_never_a_new_recipient_or_action() {
    let mut session = Session::default();
    let mut spec = snapshot();
    let first = session
        .replace("a", spec.clone(), Some("m"), false)
        .remove(0);
    let field = first.input_key("note");
    let old = approval(&first);
    spec.instances[0].document.revision = 2;
    spec.instances[0].document.view = compile_express(
        r#"root = ReviewChange("Review patch", "Rechecked src/ui.rs", "change42")"#,
    )
    .unwrap();
    let refreshed = session.replace("a", spec.clone(), None, false).remove(0);
    assert!(refreshed.has_input(&field));
    assert_ne!(refreshed.id, first.id);
    assert!(session.mounts[0].prepare("a", &old).is_err());
    let mut current = approval(&refreshed);
    current.values = json!({"note":"[#draft-a]"});
    current
        .attach(&[refreshed.clone()], |k, text| {
            assert_eq!(k, field);
            assert_eq!(text, "[#draft-a]");
            Ok(("file".into(), vec![]))
        })
        .unwrap();
    assert_eq!(current.values["note"], "file");

    spec.instances[0].document.revision = 3;
    spec.instances[0].document.view = compile_express(
        r#"root = ReviewChange("Review patch", "Rechecked src/ui.rs", "different")"#,
    )
    .unwrap();
    let replaced = session.replace("a", spec.clone(), None, false).remove(0);
    assert!(!replaced.has_input(&field));
    assert!(session.mounts[0].prepare("a", &current).is_err());
    let previous = replaced.input_key("note");
    spec.requesters
        .insert("review".into(), "new-recipient".into());
    assert!(session.replace("a", spec.clone(), None, false).is_empty());
    let forwarded = session.replace("a", spec, None, false).remove(0);
    assert_ne!(forwarded.input_key("note"), previous);
    assert!(!forwarded.has_input(&field));
}
