//! Exercise delivery, durable queue edits and window lifetime without a real provider.
use super::{
    continuity::{isolated, select},
    *,
};

fn apply(ui: &mut Window, cmd: Command) {
    ui.desk
        .borrow_mut()
        .tabs
        .iter_mut()
        .find(|t| t.target.is_some())
        .unwrap()
        .harness
        .dispatch(cmd)
        .unwrap();
}
fn wait(ui: &mut Window, condition: impl Fn(&crate::harness::View) -> bool) {
    ui.settle(|d| {
        let v = &d.tab().harness.view;
        assert!(v.error.is_none(), "{:?} ({})", v.error, v.status);
        condition(v)
    });
}

#[test]
#[ignore = "requires a disposable local daemon with a synthetic model"]
fn isolated_queue_survives_detach_and_file_deletion() {
    let root = tempfile::tempdir().unwrap();
    let mut ui = isolated(root.path());
    ui.app.fill("#draft", "[e2e:ask-user]");
    ui.app.frames(5);
    ui.app.click("#send");
    wait(&mut ui, |v| !v.decisions.is_empty());
    let sid = ui.desk.borrow().tab().target.clone().unwrap();
    let f = root.path().join("sample.txt");
    std::fs::write(&f, b"fixture bytes").unwrap();
    let clip = root.path().join("clip.mp4");
    let png = root.path().join("still.png");
    std::fs::write(&clip, b"fixture clip").unwrap();
    std::fs::write(&png, b"fixture still").unwrap();
    let p = crate::harness::pastes::Paste {
        anchor: 7,
        text: "pasted body".into(),
    };
    let queue = |text: &str, pastes, files| Command::Compose {
        text: text.to_owned(),
        mode: "after_yield".into(),
        skill: None,
        pinned: false,
        files,
        pastes,
        context_folders: Default::default(),
        working_dir: None,
    };
    apply(
        &mut ui,
        queue(
            "one [#paste 7]",
            vec![p],
            vec![f.clone(), clip.clone(), png.clone()],
        ),
    );
    wait(&mut ui, |v| v.queue.len() == 1);
    let first = ui.desk.borrow().tab().harness.view.queue[0].id.clone();
    std::fs::remove_file(f).unwrap();
    std::fs::remove_file(clip).unwrap();
    std::fs::remove_file(png).unwrap();
    apply(&mut ui, queue("two", vec![], vec![]));
    wait(&mut ui, |v| v.queue.len() == 2);
    let second = ui
        .desk
        .borrow()
        .tab()
        .harness
        .view
        .queue
        .iter()
        .find(|q| q.id != first)
        .unwrap()
        .id
        .clone();
    apply(
        &mut ui,
        Command::Reorder {
            ids: vec![second.clone(), first.clone()],
        },
    );
    wait(&mut ui, |v| v.queue.first().is_some_and(|q| q.id == second));
    apply(
        &mut ui,
        Command::Hold {
            id: first.clone(),
            editing: true,
        },
    );
    wait(&mut ui, |v| {
        v.queue.iter().any(|q| q.id == first && q.editing)
    });
    apply(
        &mut ui,
        Command::Edit {
            id: first.clone(),
            text: "edited [#paste 7]".into(),
            files: vec![],
        },
    );
    wait(&mut ui, |v| {
        v.queue
            .iter()
            .any(|q| q.id == first && q.text.starts_with("edited"))
    });
    apply(&mut ui, Command::Remove { id: second.clone() });
    wait(&mut ui, |v| v.queue.len() == 1 && v.queue[0].id == first);
    drop(ui);
    let mut ui = isolated(root.path());
    select(&mut ui, &sid);
    wait(&mut ui, |v| !v.decisions.is_empty() && !v.queue.is_empty());
    {
        let desk = ui.desk.borrow();
        let h = &desk.tab().harness;
        assert_eq!(h.view.queue.len(), 1);
        assert_eq!(h.view.queue[0].id, first);
        let wire = h.client().unwrap().get_queued_prompts(&sid).unwrap();
        assert_eq!(wire.len(), 1);
        assert_eq!(wire[0].content, "edited [#paste 7]");
        assert_eq!(
            wire[0].images,
            [
                ("video/mp4".into(), "Zml4dHVyZSBjbGlw".into()),
                ("image/png".into(), "Zml4dHVyZSBzdGlsbA==".into())
            ]
        );
        let attachments = serde_json::to_string(&wire[0].attachments).unwrap();
        assert!(
            attachments.contains("Zml4dHVyZSBieXRlcw==") && attachments.contains("pasted body")
        );
    }
    apply(&mut ui, Command::Remove { id: first });
    wait(&mut ui, |v| v.queue.is_empty());
    ui.app.frames(8);
    ui.app.click("#ask-option-1-1");
    ui.app.frames(6);
    let stamp = ui.desk.borrow().tab().harness.view.decisions[0]
        .stamp
        .clone();
    ui.app.click(&format!("#submit-{stamp}"));
    wait(&mut ui, |v| v.decisions.is_empty() && !v.running);
    assert!(ui.desk.borrow().tab().harness.view.queue.is_empty());
}
