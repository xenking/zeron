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
