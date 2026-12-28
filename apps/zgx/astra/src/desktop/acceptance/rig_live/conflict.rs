use super::*;

// The operator marks the next fault in the server's disposable directory.
// The same application command and confirmation pass through the normal UI.
fn fault(ui: &mut Window, alpha: &Path, marker: &str) {
    show(ui, "Inbox");
    assert_eq!(buttons(ui, "Smoke test").len(), 1);
    selected(ui, "Smoke test", 0);
    ui.settle(|d| d.rig.view().prompt.is_some());
    fs::write(alpha.join(marker), "trigger").unwrap();
    ui.app.click("#astra-rig-confirm");
    ui.settle(|d| !d.rig.view().busy && d.rig.view().prompt.is_none());
}

pub(super) fn verify(ui: &mut Window, alpha: &Path, beta: &Path) {
    let n = posts(alpha).len();
    fault(ui, alpha, "moved");
    assert!(ui.desk.borrow().rig.view().notice.contains("changed"));
    assert_eq!(posts(alpha).len(), n);
    fs::remove_file(alpha.join("moved")).unwrap();
    fault(ui, alpha, "conflict");
    assert_eq!(posts(alpha).len(), n + 1);
    assert_eq!(posts(alpha)[n]["status"], 409);
    assert!(
        ui.desk.borrow().rig.view().notice.contains("revision"),
        "{}",
        ui.desk.borrow().rig.view().notice
    );
    assert_eq!(buttons(ui, "Smoke test").len(), 1);
    fault(ui, alpha, "lost");
    assert!(!ui.desk.borrow().rig.view().notice.contains("recorded"));
    assert_eq!(posts(alpha).len(), n + 2);
    assert_eq!(posts(alpha)[n + 1]["status"], 200);
    assert!(buttons(ui, "Smoke test").is_empty());
    show(ui, "Inbox");
    assert!(buttons(ui, "Smoke test").is_empty());
    assert_eq!(posts(alpha).len(), n + 2);
    assert_eq!(posts(beta).len(), 1);
}
