//! A separate opt-in client for a disposable, tool-limited Jcode session.
//! The test never chooses a provider, starts a daemon or reads credentials.
use super::*;

fn wait(w: &mut Window, ready: impl Fn(&crate::harness::View) -> bool) {
    let start = Instant::now();
    loop {
        let tick = Instant::now();
        w.settle(|d| {
            let v = &d.tab().harness.view;
            assert!(v.error.is_none(), "Interaction failed before completion");
            assert!(
                v.decisions
                    .iter()
                    .all(|q| q.kind == "question" && !q.blocked && q.owner == SESSION)
            );
            ready(v) || tick.elapsed() > Duration::from_millis(350)
        });
        if ready(&w.desk.borrow().tab().harness.view) {
            w.app.frames(25);
            return;
        }
        if start.elapsed() > Duration::from_secs(85) {
            w.capture("interaction-timeout");
            panic!("Timed out waiting for a model interaction");
        }
    }
}

// Live providers can repeat the prompt's field names or use Markdown. Accept
// those variations only when the selected values are exact, ordered and unique.
fn answer_matches(text: &str, expected: &str) -> bool {
    if expected != "Mac + Linux / Stable" {
        return text.contains(expected);
    }
    text.split(|c: char| !c.is_alphanumeric())
        .map(str::to_ascii_lowercase)
        .filter(|word| !matches!(word.as_str(), "" | "build" | "builds" | "channel"))
        .eq(["mac", "linux", "stable"])
}

#[test]
fn choice_receipt_requires_exact_selections_even_with_model_formatting() {
    let expected = "Mac + Linux / Stable";
    for text in [
        expected,
        "Build + Mac, Linux / Channel + Stable",
        "**Builds** Mac + Linux\n**Channel** Stable",
    ] {
        assert!(answer_matches(text, expected));
    }
    for text in [
        "Mac + Linux / Stable or Beta",
        "Mac + Windows + Linux / Stable",
        "Mac + Linux / Stable Stable",
        "Mac / Stable",
        "Linux + Mac / Stable",
    ] {
        assert!(!answer_matches(text, expected));
    }
}

fn received(v: &crate::harness::View, expected: &str) -> bool {
    if v.running {
        return false;
    }
    // Match the visible reply. The user_response envelope can contain the
    // expected value even if the tool failed or returned a different answer.
    let mut display = json!({"rows": v.rows});
    crate::desktop::display::project(&mut display, false);
    display["rows"].as_array().unwrap().iter().any(|r| {
        r["role"] == "assistant"
            && r["text"]
                .as_str()
                .is_some_and(|t| answer_matches(t, expected))
    })
}

#[test]
fn choice_receipt_reads_the_visible_tool_answer() {
    use crate::harness::{Row, View};
    let expected = "Mac + Linux / Stable";
    let payload = json!({"content":expected});
    let mut v = View::default();
    let mut row = Row::default();
    row.role = "tool".into();
    row.detail = json!({"name":"user_response","input":payload.to_string(),"complete":true});
    v.rows.push(row);
    assert!(received(&v, expected));
    v.rows[0].detail["failed"] = json!(true);
    assert!(!received(&v, expected));
    v.rows[0].detail = json!({"tool":{"name":"user_response","id":"test","input":payload}});
    assert!(received(&v, expected));
    v.rows[0].detail["tool"]["input"]["content"] = json!("Mac + Windows + Linux / Stable");
    assert!(!received(&v, expected));
    assert!(!received(&v, "test"));
}

fn send_prompt(w: &mut Window, prompt: &str) {
    w.app.fill("#draft", prompt);
    w.app.frames(16);
    assert!(
        w.app.text("#draft") == prompt,
        "Prompt editor did not receive the replacement"
    );
    click(w, "#send");
    wait(w, |v| {
        v.rows
            .iter()
            .any(|r| r.role == "user" && r.text.contains(prompt))
    });
}

fn restored(w: &mut Window, spec: &Value, base: &Path) {
    let wanted = spec.get("switch").unwrap_or(spec)["expected"]
        .as_str()
        .unwrap();
    let old: Value = serde_json::from_slice(&fs::read(base.join("outcome.json")).unwrap()).unwrap();
    settle(w, base, |v| !v.rows.is_empty() && !v.running);
    if w.app.find("#trace-page").is_some() {
        click(w, "#trace-close");
        w.settle(|_| true);
        w.app.frames(24);
    }
    assert!(w.app.find("#trace-page").is_none());
    assert_eq!(w.app.text("#draft"), "Keep this draft private");
    assert!(
        w.app
            .texts()
            .iter()
            .any(|text| answer_matches(text, wanted)),
        "Final answer missing after restart"
    );
    let turns = if spec.get("switch").is_some() { 2 } else { 1 };
    {
        let desk = w.desk.borrow();
        let view = &desk.tab().harness.view;
        assert_eq!(
            view.rows
                .iter()
                .filter(|r| r.detail["stats"].is_object())
                .count(),
            turns
        );
        assert_eq!(view.rows.iter().filter(|r| r.role == "user").count(), turns);
        if spec["scenario"] == "tabs" {
            assert_eq!(view.surfaces.len(), 1);
            assert_eq!(json!(view.surfaces[0])["revision"], "2");
            assert!(w.app.find(r#"role:button "Request changes""#).is_none());
        }
    }
    w.capture("interaction-restored");
    click(w, "#trace-open");
    w.settle(|_| true);
    w.app.frames(20);
    let totals = w.desk.borrow().trace_page()["data"]["totals"].clone();
    for key in [
        "turns",
        "models",
        "tokens",
        "input",
        "output",
        "cached_input",
        "cost_nanos",
        "cost_kind",
        "by_model",
    ] {
        assert_eq!(totals[key], old["totals"][key], "Restored {key}");
    }
    assert!(totals["duration_ms"].is_u64());
    click(w, "#trace-cost");
    w.settle(|_| true);
    w.app.frames(16);
    w.capture("interaction-restored-usage");
    fs::write(base.join("restored.json"), totals.to_string()).unwrap();
}

fn switch_model(w: &mut Window, spec: &Value, draft: &str) {
    let id = spec["id"].as_str().unwrap();
    let label = spec["label"].as_str().unwrap();
    let prompt = spec["prompt"].as_str().unwrap();
    let expected = spec["expected"].as_str().unwrap();
    assert!(!expected.is_empty() && !prompt.contains(expected));
    assert_ne!(
        w.desk.borrow().tab().harness.view.model.as_deref(),
        Some(id)
    );
    click(w, "#composer-model");
    wait(w, |v| !v.models.is_empty());
    w.app.fill(r#"role:textbox "Search""#, label);
    w.app.frames(16);
    let option = format!(r#"role:option "{label}""#);
    assert!(w.app.find(&option).is_some(), "Second model unavailable");
    w.app.click(&option);
    w.app.frames(16);
    wait(w, |v| v.model.as_deref() == Some(id));
    assert_eq!(w.app.text("#draft"), draft);
    // The menu stays open for effort and speed. Close it before editing
    // the prompt underneath, then check the exact draft before Send.
    w.app.keys("Escape");
    w.app.frames(28);
    assert!(
        !w.app
            .tree()
            .lines()
            .any(|line| line.contains("#model-sources") && !line.contains("hidden"))
    );
    w.capture("interaction-switch");
    send_prompt(w, prompt);
    w.app.fill("#draft", draft);
    w.app.frames(16);
    wait(w, |v| received(v, expected));
    assert!(
        w.app
            .texts()
            .iter()
            .any(|text| answer_matches(text, expected))
    );
    assert_eq!(w.app.text("#draft"), draft);
    w.capture("interaction-second-reply");
}

#[test]
#[ignore = "requires an explicitly provisioned disposable interactive test session"]
fn isolated_interactive_turn() {
    let (mut w, base, spec) = isolated_window(false, "interaction-only");
    if spec["restore"] == true {
        return restored(&mut w, &spec, &base);
    }
    let scenario = spec["scenario"].as_str().unwrap();
    let prompt = spec["prompt"].as_str().unwrap();
    let expected = spec["expected"].as_str().unwrap();
    assert!(!expected.trim().is_empty() && !prompt.contains(expected));
    assert!(matches!(
        scenario,
        "reply" | "choices" | "form" | "report" | "tabs"
    ));
    let draft = "Keep this draft private";
    let resume = spec["resume_answer"] == true;
    if !resume {
        assert!(w.desk.borrow().tab().harness.view.rows.is_empty());
        send_prompt(&mut w, prompt);
        w.app.fill("#draft", draft);
        w.app.frames(20);
    }
    if scenario == "choices" || scenario == "form" {
        if resume {
            observe(&mut w, &base, |v| v.decisions.len() == 1);
        } else {
            wait(&mut w, |v| v.decisions.len() == 1);
        }
        let d = w.desk.borrow().tab().harness.view.decisions[0].clone();
        if !resume {
            w.capture("interaction-prompt");
        }
        if resume {
            w.app.frames(25);
            assert_eq!(w.app.text("#draft"), draft);
            assert!(!d.blocked && d.owner == SESSION);
            if scenario == "choices" {
                assert!(w.app.find("#ask-review").is_some());
                let review = w.app.texts().join("\n");
                for value in ["Mac", "Linux", "Stable"] {
                    assert!(review.contains(value));
                }
            } else {
                assert_eq!(w.app.text(&format!("#decision-{}-note", d.stamp)), expected);
            }
            w.capture("interaction-resumed");
        } else if scenario == "choices" {
            assert_eq!(d.questions.len(), 2);
            assert!(d.questions[0].multi_select && !d.questions[1].multi_select);
            assert_eq!(d.questions[0].options.len(), 3);
            click(&mut w, "#ask-option-1-1");
            click(&mut w, "#ask-option-1-3");
            w.capture("interaction-multi");
            click(&mut w, "#ask-next");
            click(&mut w, "#ask-option-2-2");
            w.capture("interaction-single");
            click(&mut w, "#ask-next");
            w.capture("interaction-review");
        } else {
            assert!(d.layout.is_some() && d.questions.is_empty());
            assert!(
                d.fields
                    .iter()
                    .any(|f| f["id"] == "note" && f["kind"] == "multiline")
            );
            w.app.fill(&format!("#decision-{}-note", d.stamp), expected);
            w.app.frames(12);
            w.capture("interaction-typed");
        }
        if spec["hold_answer"] == true {
            assert!(!resume);
            return;
        }
        click(&mut w, &format!("#submit-{}", d.stamp));
        wait(&mut w, |v| v.decisions.is_empty());
    } else if matches!(scenario, "report" | "tabs") {
        wait(&mut w, |v| v.surfaces.len() == 1);
        w.capture("interaction-inline");
        if scenario == "tabs" {
            click(&mut w, r#"role:tab "Changes""#);
            assert!(w.app.texts().join("\n").contains("draft.rs"));
        }
        click(&mut w, r#"role:button "Expand report""#);
        w.capture("interaction-expanded");
        click(&mut w, r#"role:button "Close report""#);
        if scenario == "tabs" {
            assert!(w.app.texts().join("\n").contains("draft.rs"));
        }
        let field = r#"role:textbox "Optional note""#;
        if w.app.find(field).is_none() {
            click(&mut w, r#"role:button "Request changes""#);
        }
        w.capture("interaction-editor");
        w.app.type_text(field, expected);
        w.app.frames(12);
        assert_eq!(w.app.text(field), expected);
        w.capture("interaction-note");
        click(&mut w, r#"role:button "Request changes""#);
        if scenario == "tabs" {
            wait(&mut w, |v| {
                v.surfaces.len() == 1 && json!(v.surfaces[0])["revision"] == "2"
            });
            w.capture("interaction-update");
            assert!(w.app.find(r#"role:button "Request changes""#).is_none());
        }
    }
    wait(&mut w, |v| received(v, expected));
    w.capture("interaction-reply");
    assert!(
        w.app
            .texts()
            .iter()
            .any(|text| answer_matches(text, expected))
    );
    assert_eq!(w.app.text("#draft"), draft);
    if let Some(next) = spec.get("switch") {
        switch_model(&mut w, next, draft);
    }
    click(&mut w, "#trace-open");
    w.settle(|_| true);
    w.app.frames(20);
    let totals = w.desk.borrow().trace_page()["data"]["totals"].clone();
    w.capture("interaction-trace");
    if w.app.find("#trace-cost").is_some() {
        click(&mut w, "#trace-cost");
        w.settle(|_| true);
        w.app.frames(16);
        w.capture("interaction-usage");
    }
    let desk = w.desk.borrow();
    let view = &desk.tab().harness.view;
    assert!(view.decisions.is_empty());
    let tools: Vec<_> = view
        .rows
        .iter()
        .filter_map(|r| {
            r.detail["name"]
                .as_str()
                .or_else(|| r.detail["tool"]["name"].as_str())
        })
        .collect();
    let wanted = match scenario {
        "reply" => "user_response",
        "report" | "tabs" => "applet",
        _ => "ask",
    };
    assert!(tools.contains(&wanted));
    if let Some(next) = spec.get("switch") {
        assert!(tools.contains(&"user_response"));
        let models = totals["by_model"].as_array().unwrap();
        assert_eq!(models.len(), 2);
        assert!(models.iter().any(|m| m["model"] == next["id"]));
    }
    let timing: Vec<_> = view
        .trace
        .spans()
        .map(|s| {
            json!({
                "kind":format!("{:?}",s.kind),"status":format!("{:?}",s.status),
                "clock":s.clock,"start":s.start_ms.is_some(),"end":s.end_ms.is_some(),
                "ms":s.duration_ms,
            })
        })
        .collect();
    let result = json!({"timing":timing,"scenario":scenario,"tools":tools,"returned":true,"draft_preserved":true,"model":view.model,"totals":totals});
    fs::write(base.join("outcome.json"), result.to_string()).unwrap();
}
