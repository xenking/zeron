#[cfg(test)]
mod tests {
    use zgx_script::{ScriptHost, testing::TestApp};
    #[test]
    fn openrig_fleet_inbox_decision_close() {
        for (w, h) in [(400., 620.), (580., 820.)] {
            let mut app = TestApp::new(|runtime| {
                let host = ScriptHost::new(
                    runtime,
                    std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                        .join("../ui/astra_rig_fixture.luau"),
                );
                host.window_size(runtime.signal((w, h)));
                host
            });
            app.ui.scene.borrow_mut().resize(w, h);
            app.frames(12);
            assert_eq!(app.error(), None);
            assert!(app.tree().contains("Open Jcode"), "{}", app.tree());
            for (id, expected) in [
                ("action-open", "click/open"),
                ("section", "Inbox"),
                ("inbox", "Address the next question"),
                ("action-offer", "Review decision"),
                ("cancel", "cancel/confirm"),
                ("action-offer", "Review decision"),
                ("confirm", "confirm/confirm"),
                ("close", "Closed"),
            ] {
                match id {
                    "section" => app.click(r#"role:button "OpenRig section""#),
                    "inbox" => app.click("#select-option-2"),
                    _ => app.click(&format!("#astra-rig-{id}")),
                };
                app.frames(6);
                assert_eq!(app.error(), None);
                assert!(
                    app.tree().contains(expected),
                    "missing {expected}, tree {}",
                    app.tree()
                );
            }
        }
    }
}
