use super::*;

fn verify_step(ui: &Window, host: &Value, status: &str, step: &str) {
    let d = ui.desk.borrow();
    let rows = &d.rig.view().rows;
    let row = rows
        .iter()
        .find(|r| {
            r.label == "fixture-check" && r.detail.contains(host["workflow"].as_str().unwrap())
        })
        .expect("Missing workflow");
    assert_eq!(row.status, status);
    assert!(row.detail.contains(&format!("Step {step}")));
}

pub(super) fn verify(ui: &mut Window, alpha: &Path, beta: &Path) {
    let a = peer_data(alpha);
    let b = peer_data(beta);
    assert_ne!(a["workflow"], b["workflow"]);
    show(ui, "Work");
    verify_step(ui, &a, "active", "inspect");
    verify_step(ui, &b, "active", "inspect");
    fs::write(beta.join("advance"), "trigger").unwrap();
    ui.settle(|_| beta.join("advanced").is_file());
    ui.app.click("#astra-rig-refresh");
    ui.settle(|d| !d.rig.view().busy);
    verify_step(ui, &a, "active", "inspect");
    verify_step(ui, &b, "waiting", "approve");
    for (idx, role) in [(0, "lab-alpha"), (1, "lab-beta")] {
        show(ui, "Build");
        let choices = buttons(ui, "Review");
        let matched = choices
            .iter()
            .enumerate()
            .filter_map(|(i, (label, _))| (label == "fixture-check").then_some(i))
            .collect::<Vec<_>>();
        assert_eq!(
            matched.len(),
            2,
            "Expected the same review ID on both hosts"
        );
        selected(ui, "Review", matched[idx]);
        ui.settle(|d| !d.rig.view().busy);
        assert!(
            ui.desk
                .borrow()
                .rig
                .view()
                .rows
                .iter()
                .any(|r| r.label == "inspect" && r.detail == format!("Check {role}")),
            "{}",
            ui.app.tree()
        );
        assert!(
            ui.desk
                .borrow()
                .rig
                .view()
                .rows
                .iter()
                .any(|r| r.label == "approve" && r.detail == format!("Acknowledge {role}"))
        );
        ui.action("Back");
        ui.settle(|d| !d.rig.view().busy);
    }
    show(ui, "Cost");
    {
        let d = ui.desk.borrow();
        let rows = &d.rig.view().rows;
        let mut by_name = |name: &str| {
            rows.iter()
                .find(|r| r.label == name)
                .unwrap_or_else(|| panic!("Missing cost {name}: {}", ui.app.tree()))
        };
        assert!(by_name("zero@example").detail.contains("$0.00"));
        assert_eq!(by_name("absent@example").status, "absent");
        assert!(!by_name("absent@example").detail.contains("$0.00"));
        assert!(
            by_name("estimate@example")
                .detail
                .contains("$0.62 client-side estimate")
        );
    }
    fs::write(beta.join("offline"), "trigger").unwrap();
    show(ui, "Work");
    verify_step(ui, &a, "active", "inspect");
    assert!(
        ui.desk
            .borrow()
            .rig
            .view()
            .rows
            .iter()
            .any(|r| r.label == "Workflows" && r.status == "Unavailable")
    );
    show(ui, "Build");
    assert_eq!(
        buttons(ui, "Review")
            .iter()
            .filter(|(s, _)| s == "fixture-check")
            .count(),
        1
    );
    fs::remove_file(beta.join("offline")).unwrap();
}

pub(super) fn verify_owner(ui: &mut Window, alpha: &Path, beta: &Path) {
    let data = peer_data(alpha);
    let expected = &data["sessions"][1];
    assert_ne!(data["sessions"][0]["name"], expected["name"]);
    ui.app.click("#fleet");
    ui.settle(|d| d.rig.view().section == "Fleet" && !d.rig.view().busy);
    ui.app.frames(32);
    ui.app.click(r#"role:button "OpenRig section""#);
    ui.app.frames(12);
    ui.app.click("#select-option-5");
    ui.settle(|d| d.rig.view().section == "Work" && !d.rig.view().busy);
    ui.app.frames(18);
    ui.app.click(r#"role:radio "Workflows""#);
    ui.app.frames(16);
    let row = buttons(ui, "Inspect")
        .iter()
        .position(|(title, _)| title == "fixture-check")
        .unwrap();
    selected(ui, "Inspect", row);
    ui.settle(|d| d.rig.view().inspecting && !d.rig.view().busy);
    verify_step(ui, &data, "active", "inspect");
    assert!(
        ui.desk
            .borrow()
            .rig
            .view()
            .rows
            .iter()
            .any(|r| r.detail.contains("Owner advisor-lead@kernel")
                && r.detail.contains("Creator operator-agent@kernel"))
    );
    ui.capture("rig-two-host-owner");
    ui.action("Open Jcode session");
    ui.settle(|d| d.tab().harness.view.session_id.as_deref() == expected["sid"].as_str());
    {
        let d = ui.desk.borrow();
        assert_eq!(d.tab().harness.view.host_id.as_deref(), Some("lab-alpha"));
        assert!(d.tab().managed && d.tab().harness.view.read_only);
    }
    ui.app.frames(32);
    ui.app.click("#fleet");
    ui.settle(|d| d.rig.view().section == "Fleet" && !d.rig.view().busy);
    ui.app.frames(36);
    assert!(ui.app.tree().contains("Show all seats") && !ui.app.tree().contains("operator.agent"));
    assert_eq!(
        ui.desk
            .borrow()
            .rig
            .view()
            .rows
            .iter()
            .filter(|r| r.focused)
            .map(|r| r.label.clone())
            .collect::<Vec<_>>(),
        ["advisor.lead"]
    );
    ui.capture("rig-two-host-return");
    ui.app.click("#astra-rig-close");
    ui.settle(|d| d.rig.view().section.is_empty());
    assert!(ui.app.host.run_command("close"));
    ui.settle(|d| d.tabs.len() == 1 && d.tab().target.is_none());
    assert!(posts(alpha).is_empty() && posts(beta).is_empty());
}

#[test]
fn build_catalog_and_usage_cover_the_desktop_fixtures_without_writes() {
    let tmp = tempfile::tempdir_in("/tmp").unwrap();
    let (_core, base) = peer("rig_fixture.py", &["--catalog"]);
    let mut desk = Desktop::new(Store::open(tmp.path().join("profile")).unwrap()).unwrap();
    desk.rig = Rig::new(&base).unwrap();
    desk.hosts[0].profile = Profile::Local {
        socket: tmp.path().join("unused.sock"),
    };
    desk.tabs[0].host = desk.hosts[0].clone();
    let mut ui = Window::new(desk);
    ui.app.click("#fleet");
    ui.settle(|d| d.rig.view().section == "Fleet" && !d.rig.view().busy);

    let choose = |ui: &mut Window, name: &str, index| {
        ui.app.frames(18);
        ui.app.click(&format!("role:button \"{name}\""));
        ui.app.frames(12);
        ui.app.click(&format!("#select-option-{index}"));
        ui.app.frames(14);
    };

    choose(&mut ui, "OpenRig section", 6);
    ui.settle(|d| d.rig.view().section == "Build" && !d.rig.view().busy);
    assert!(ui.app.tree().contains("code-review"));
    ui.capture("build-library");
    for (category, entry, expected, shot) in [
        (5, "basic-loop", "intake", "build-review"),
        (6, "agent-browser", "LICENSE.txt", "build-pack"),
        (7, "openrig-core", "claude, codex", "build-plugin"),
        (8, "agent-browser", "LOCAL-INSIGHTS.md", "build-skill"),
    ] {
        choose(&mut ui, "Category", category);
        let tree = ui.app.tree();
        assert!(
            tree.contains(entry) && !tree.contains("code-review"),
            "{tree}"
        );
        if category == 5 {
            ui.capture("build-workflows");
        }
        ui.app.click(&format!("role:button \"{entry}\""));
        ui.settle(|d| d.rig.view().inspecting && !d.rig.view().busy);
        let tree = ui.app.tree();
        assert!(tree.contains(expected) && tree.contains("local"), "{tree}");
        if category == 7 {
            assert!(tree.contains("19") && tree.contains("Skill count"));
        }
        if category == 8 {
            assert!(!tree.contains("LICENSE.txt"));
        }
        ui.capture(shot);
        ui.action("Back");
        ui.settle(|d| !d.rig.view().inspecting && !d.rig.view().busy);
        assert!(!ui.app.tree().contains("code-review"));
    }
    for (index, section, label, detail, shot) in [
        (
            8,
            "Usage",
            "codex · account acct-1",
            "last reading kept",
            "usage-provider",
        ),
        (9, "UsageHosts", "mac-2", "usage unavailable", "usage-hosts"),
        (10, "Cost", "dev-pi@r", "OpenRouter charge", "usage-cost"),
        (
            11,
            "Connections",
            "Slack: degraded · humans: 2",
            "rig slack verify",
            "usage-connections",
        ),
    ] {
        choose(&mut ui, "OpenRig section", index);
        ui.settle(|d| d.rig.view().section == section && !d.rig.view().busy);
        {
            let desk = ui.desk.borrow();
            let rows = &desk.rig.view().rows;
            assert!(
                rows.iter()
                    .any(|r| r.label == label && r.detail.contains(detail)),
                "{section}"
            );
            if section == "UsageHosts" {
                assert!(
                    rows.iter()
                        .any(|r| r.label == "local" && r.detail.contains("usage windows served"))
                );
                assert!(
                    rows.iter()
                        .any(|r| r.label == "old-box" && r.detail.contains("no pairing"))
                );
            }
            if section == "Cost" {
                assert!(rows.iter().any(|r| r.label == label
                    && r.detail.contains("model-priced estimate")
                    && !r.detail.contains("credential env")));
            }
        }
        // Match the full detail in the rendered filter. The text tree elides
        // long labels and cannot check an individual charge by itself.
        if section == "Cost" || section == "Usage" {
            ui.app.click("#astra-rig-filter");
            ui.app.frames(8);
            ui.app
                .ui
                .dispatch(zgx::input::InputEvent::Text(detail.into()));
            ui.app.frames(12);
        }
        assert!(ui.app.tree().contains(label), "{}", ui.app.tree());
        ui.capture(shot);
    }
    let stats: Value = ureq::get(&format!("{base}/_stats"))
        .call()
        .unwrap()
        .into_json()
        .unwrap();
    assert_eq!(stats["review"], 1);
    assert_eq!(stats["post"], 0);
}
