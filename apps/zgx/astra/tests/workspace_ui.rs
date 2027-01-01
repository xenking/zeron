#[cfg(test)]
mod tests {
    use zgx_script::{ScriptHost, Value, testing::TestApp};

    fn workspace() -> TestApp {
        let app = TestApp::new(|runtime| {
            let host = ScriptHost::new(
                runtime,
                std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                    .join("../ui/astra_workspace_fixture.luau"),
            );
            host.shared(
                "astra",
                Value::from_json(r#"{"tabs":[{"id":"local"},{"id":"remote"}]}"#).unwrap(),
            );
            host.window_size(runtime.signal((355., 650.)));
            host
        });
        app.ui.scene.borrow_mut().resize(355., 650.);
        app.frames(20);
        assert_eq!(app.error(), None);
        app
    }

    #[test]
    fn drafts_survive_navigation_and_reconnect_but_not_a_closed_tab() {
        let mut app = workspace();
        let change = |app: &mut TestApp, key: &str, value: Value| {
            app.host.set_state(key, value).unwrap();
            app.frames(20);
            assert_eq!(app.error(), None);
        };
        app.fill("#code-editor", "draft 1");
        app.frames(8);
        assert!(app.tree().contains("Discard"));
        change(&mut app, "panel", Value::from("Git"));
        change(&mut app, "panel", Value::from("Files"));
        change(&mut app, "showImage", Value::Bool(true));
        assert!(!app.tree().contains("Discard"));
        change(&mut app, "showImage", Value::Bool(false));
        assert!(app.tree().contains("Discard"));
        change(&mut app, "owner", Value::Bool(false));
        assert!(!app.tree().contains("Discard"));
        change(&mut app, "owner", Value::Bool(true));
        app.click("#astra-save");
        app.frames(8);
        assert!(app.tree().contains("save/draft 1"), "{}", app.tree());
        app.click("#astra-discard");
        app.frames(8);
        change(&mut app, "showImage", Value::Bool(true));
        change(&mut app, "showImage", Value::Bool(false));
        assert!(!app.tree().contains("Discard"));
        app.fill("#code-editor", "draft 2");
        app.frames(8);
        assert!(app.tree().contains("Discard"));
        change(&mut app, "owner", Value::Bool(false));
        change(&mut app, "generation", Value::from("2"));
        change(&mut app, "owner", Value::Bool(true));
        assert!(app.tree().contains("Discard"), "{}", app.tree());
        app.click("#astra-save");
        app.frames(8);
        assert!(
            app.tree().contains("save/draft 2@/workspace:a/b/file.rs"),
            "{}",
            app.tree()
        );
        change(&mut app, "owner", Value::Bool(false));
        // Closing a background tab must retire the draft before its ID can be reused.
        for tabs in [
            r#"[{"id":"remote"}]"#,
            r#"[{"id":"local"},{"id":"remote"}]"#,
        ] {
            let json = format!(r#"{{"tabs":{tabs}}}"#);
            app.host
                .shared("astra", Value::Nil)
                .set(Value::from_json(&json).unwrap());
            app.frames(8);
        }
        change(&mut app, "owner", Value::Bool(true));
        assert!(!app.tree().contains("Discard"), "{}", app.tree());
    }

    fn folder(app: &mut TestApp, root: &str, context: bool, disk: &str) {
        app.host.set_state("folder", Value::from(root)).unwrap();
        app.host.set_state("context", Value::Bool(context)).unwrap();
        app.host.set_state("disk", Value::from(disk)).unwrap();
        app.frames(18);
        assert_eq!(app.error(), None);
    }

    #[test]
    fn same_token_and_relative_path_keep_edits_in_their_own_folder() {
        let mut app = workspace();
        app.fill("#code-editor", "only in first");
        app.frames(5);
        assert!(app.tree().contains("Discard"), "{}", app.tree());
        folder(&mut app, "/context", true, "a different file");
        assert!(app.find("#astra-save").is_none());
        assert!(!app.tree().contains("Discard"), "{}", app.tree());
        assert!(app.tree().contains("Read only"));
        app.host.set_state("panel", Value::from("Git")).unwrap();
        app.frames(18);
        assert!(app.tree().contains("modified.rs"));
        assert!(app.find(r#"role:button "Stage""#).is_none());
        app.host.set_state("panel", Value::from("Files")).unwrap();
        folder(&mut app, "/workspace", false, "fn sample() {}");
        assert!(app.tree().contains("Discard"), "{}", app.tree());
        app.click("#astra-save");
        app.frames(8);
        assert!(
            app.tree()
                .contains("save/only in first@/workspace:a/b/file.rs#1"),
            "{}",
            app.tree()
        );
        // Stress the binding key even if two owner views reuse the same token.
        folder(&mut app, "/another", false, "other base");
        assert!(!app.tree().contains("Discard"), "{}", app.tree());
        app.fill("#code-editor", "only in another");
        app.frames(5);
        folder(&mut app, "/workspace", false, "fn sample() {}");
        app.click("#astra-discard");
        app.frames(8);
        folder(&mut app, "/another", false, "other base");
        app.click("#astra-save");
        app.frames(8);
        assert!(
            app.tree()
                .contains("save/only in another@/another:a/b/file.rs#1"),
            "{}",
            app.tree()
        );
        folder(&mut app, "/workspace", false, "fn sample() {}");
        assert!(!app.tree().contains("Discard"), "{}", app.tree());
    }

    #[test]
    fn changed_owner_base_after_a_context_visit_keeps_unsaved_text_and_blocks_save() {
        let mut app = workspace();
        app.fill("#code-editor", "my patch");
        app.frames(6);
        folder(&mut app, "/context", true, "context base");
        folder(&mut app, "/workspace", false, "another editor wrote here");
        assert!(
            app.tree().contains("File changed since this draft"),
            "{}",
            app.tree()
        );
        app.click("#astra-save");
        app.frames(6);
        assert!(!app.tree().contains("save/my patch"));
        assert!(app.tree().contains("Discard"), "{}", app.tree());
        app.click("#astra-discard");
        app.frames(6);
        assert!(!app.tree().contains("Discard"), "{}", app.tree());
    }

    #[test]
    fn git_opened_during_a_save_waits_for_the_workspace() {
        let mut app = workspace();
        app.host
            .set_state("pending", Value::from("saving"))
            .unwrap();
        app.host.set_state("panel", Value::from("Git")).unwrap();
        app.frames(16);
        assert!(!app.tree().contains("git/@/workspace"));
        app.host.set_state("pending", Value::from("ready")).unwrap();
        app.frames(16);
        assert_eq!(app.error(), None);
        assert!(app.tree().contains("git/@/workspace"), "{}", app.tree());
    }

    #[test]
    fn mount_compact_workspace() {
        let mut app = workspace();
        assert!(app.tree().contains("Save"), "{}", app.tree());
        app.fill("#code-editor", "new text");
        app.frames(8);
        app.click("#astra-save");
        app.frames(8);
        assert!(app.tree().contains("save/new text"), "{}", app.tree());
        app.host.set_state("showImage", Value::Bool(true)).unwrap();
        app.frames(25);
        assert_eq!(app.error(), None);
        assert!(app.bounds("#astra-image").width > 0.);
        assert!(!app.tree().contains("Image could not be decoded"));
        app.host.set_state("panel", Value::from("Git")).unwrap();
        app.frames(20);
        assert_eq!(app.error(), None);
        assert!(app.tree().contains("modified.rs"), "{}", app.tree());
        app.host
            .set_state("panel", Value::from("Terminal"))
            .unwrap();
        app.frames(20);
        assert_eq!(app.error(), None);
        assert!(app.tree().contains("Start terminal"), "{}", app.tree());
        app.click("#astra-terminal-start");
        app.frames(20);
        assert_eq!(app.error(), None);
        assert!(
            app.find("#astra-terminal-surface").is_some(),
            "{}",
            app.tree()
        );
        app.host.set_state("owner", Value::Bool(false)).unwrap();
        app.frames(20);
        assert_eq!(app.error(), None);
        assert!(
            app.tree().contains("verified local owner"),
            "{}",
            app.tree()
        );
        assert!(app.find("#astra-terminal-surface").is_none());
        app.host.set_state("history", Value::Bool(true)).unwrap();
        app.host.set_state("panel", Value::from("Git")).unwrap();
        app.frames(20);
        assert_eq!(app.error(), None);
        assert!(app.tree().contains("Turn diff"));
        assert!(!app.tree().contains("View checkout"));
        app.host.set_state("history", Value::Bool(false)).unwrap();
        app.frames(20);
        assert!(
            app.tree().contains("Git changes unavailable on this host"),
            "{}",
            app.tree()
        );
    }
}
