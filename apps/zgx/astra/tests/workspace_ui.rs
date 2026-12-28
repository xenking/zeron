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
                Value::from_json(r#"{"workspace_tokens":["local","remote"]}"#).unwrap(),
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
    fn drafts_survive_navigation_but_not_a_disconnected_tab() {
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
        // Drop the background tab, then reuse its test token and file path.
        for tokens in [r#"["remote"]"#, r#"["local","remote"]"#] {
            let json = format!(r#"{{"workspace_tokens":{tokens}}}"#);
            app.host
                .shared("astra", Value::Nil)
                .set(Value::from_json(&json).unwrap());
            app.frames(8);
        }
        change(&mut app, "owner", Value::Bool(true));
        assert!(!app.tree().contains("Discard"), "{}", app.tree());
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
        assert!(app.tree().contains("shell ready"), "{}", app.tree());
        app.host.set_state("owner", Value::Bool(false)).unwrap();
        app.frames(20);
        assert_eq!(app.error(), None);
        assert!(
            app.tree().contains("verified local owner"),
            "{}",
            app.tree()
        );
        assert!(!app.tree().contains("shell ready"));
        app.host.set_state("history", Value::Bool(true)).unwrap();
        app.host.set_state("panel", Value::from("Git")).unwrap();
        app.frames(20);
        assert_eq!(app.error(), None);
        assert!(app.tree().contains("Turn diff"));
        assert!(!app.tree().contains("View checkout"));
        app.host.set_state("history", Value::Bool(false)).unwrap();
        app.frames(20);
        assert!(
            app.tree()
                .contains("Git requires a verified local checkout"),
            "{}",
            app.tree()
        );
    }
}
