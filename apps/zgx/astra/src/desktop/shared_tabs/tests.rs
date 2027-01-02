use super::*;
use document::Cache;
use jcode_sdk::desktop_state::DesktopStateMirror;
use jcode_session_types::desktop_state::{DesktopStateEntry, validate_entry};
use std::path::Path;

pub(super) fn titles(ids: Vec<String>) -> Result<HashMap<String, String>, ()> {
    Ok(ids
        .into_iter()
        .filter(|id| id != "hidden")
        .map(|id| (id.clone(), format!("Session {id}")))
        .collect())
}

fn edit(i: usize, text: &str) -> Edit {
    Edit {
        pane: format!("pane{i}"),
        panel: format!("p{i}"),
        session: Some(format!("s{i}")),
        project: None,
        local: None,
        choice: None,
        expected: None,
        draft: Draft {
            text: text.into(),
            ..Default::default()
        },
    }
}
pub(super) fn tabs(count: usize) -> Write {
    Write {
        edits: (0..count).map(|i| edit(i, "ok")).collect(),
        order: (0..count)
            .map(|i| Split::Leaf {
                id: format!("p{i}"),
            })
            .collect(),
        ..Default::default()
    }
}
fn planned(m: &DesktopStateMirror, w: Write, native: bool) -> writer::Plan {
    let mut cache = Cache::default();
    let doc = cache.read(m, titles).unwrap();
    cache
        .lookup(w.edits.iter().filter_map(|e| e.session.clone()), titles)
        .unwrap();
    writer::plan(m, &doc, &cache, w, Path::new("/"), native)
}
pub(super) fn apply(m: &mut DesktopStateMirror, w: Write) -> Ack {
    let p = planned(m, w, true);
    for group in p.batches {
        assert!(!group.is_empty() && group.len() <= 64);
        let rev = m.rev() + 1;
        let entries = group
            .into_iter()
            .map(|c| {
                let value = c.value.map(|v| validate_entry(&c.key, &v).unwrap());
                DesktopStateEntry {
                    key: c.key,
                    rev,
                    value,
                }
            })
            .collect::<Vec<_>>();
        m.merge(rev, &entries);
        assert!(m.keys().count() <= 256);
        let doc = Cache::default().read(m, titles).unwrap();
        assert!(doc.skipped.is_empty());
        for row in doc.rows {
            assert!(m.get(&format!("panel/{}", row.panel)).is_some())
        }
    }
    p.ack
}

#[test]
fn large_layout_is_atomic_and_selective_open_does_not_close_remote_siblings() {
    let mut m = DesktopStateMirror::default();
    let plan = planned(&m, tabs(96), true);
    assert_eq!(plan.batches.len(), 4);
    for batch in plan.batches.iter().take(3) {
        assert!(batch.iter().all(|c| c.key.contains('/')));
    }
    let ack = apply(&mut m, tabs(96));
    assert_eq!(ack.marked.len(), 96);
    let doc = Cache::default().read(&m, titles).unwrap();
    assert_eq!(doc.rows.len(), 96);
    let w = Write {
        moved: Some(1),
        order: vec![Split::Col {
            children: vec![
                Split::Leaf { id: "p1".into() },
                Split::Leaf { id: "p0".into() },
            ],
            shares: vec![0.25, 0.75],
        }],
        ..Default::default()
    };
    apply(&mut m, w);
    let doc = Cache::default().read(&m, titles).unwrap();
    assert_eq!(doc.rows.len(), 96);
    assert_eq!(doc.rows[0].panel, "p1");
    assert_eq!(doc.rows[95].panel, "p95");
    assert!(matches!(&doc.trees[0],Split::Col{shares,..} if shares==&[0.25,0.75]));
    let before = m.rev();
    let mut w = tabs(2);
    w.edits[0].expected = doc.rows[1].stamp;
    w.edits[1].expected = doc.rows[0].stamp;
    apply(&mut m, w);
    assert_eq!(m.rev(), before);
}

#[test]
fn interrupted_first_publish_recovers_the_panel_before_reconciling_its_draft() {
    for local in ["", "a competing edit"] {
        let mut m = DesktopStateMirror::default();
        // The first packet commits 32 panel/draft pairs. The connection
        // drops before the following packet publishes the layout.
        let mut plan = planned(&m, tabs(32), true);
        assert_eq!(plan.batches.len(), 2);
        let entries = plan
            .batches
            .remove(0)
            .into_iter()
            .map(|c| DesktopStateEntry {
                value: c.value.map(|v| validate_entry(&c.key, &v).unwrap()),
                key: c.key,
                rev: 1,
            })
            .collect::<Vec<_>>();
        m.merge(1, &entries);
        assert!(m.get("layout").is_none());
        let original = m.get("draft/p0").unwrap().clone();

        // Another device opens p0 from the catalog while p0 is invisible.
        let mut opening = tabs(1);
        opening.edits[0] = edit(0, local);
        let ack = apply(&mut m, opening);
        assert_eq!(m.get("draft/p0"), Some(&original));
        assert!(ack.marked.is_empty());
        assert!(
            Cache::default()
                .read(&m, titles)
                .unwrap()
                .panel("p0")
                .is_some()
        );

        // The original client can complete its publication idempotently.
        let ack = apply(&mut m, tabs(32));
        assert_eq!(ack.marked.len(), 32);
        assert_eq!(Cache::default().read(&m, titles).unwrap().rows.len(), 32);
        assert_eq!(m.get("draft/p0"), Some(&original));
    }
}

#[test]
fn late_attachment_inserts_at_its_original_position_without_reordering_other_devices() {
    for remote_reordered in [false, true] {
        let mut m = DesktopStateMirror::default();
        let mut ready = tabs(3);
        ready.edits.remove(1);
        ready.order.remove(1);
        if remote_reordered {
            ready.order.reverse();
        }
        apply(&mut m, ready);
        let mut late = tabs(3);
        late.edits.retain(|e| e.panel == "p1");
        apply(&mut m, late);
        let mut expected = tabs(3).order;
        if remote_reordered {
            expected = vec![
                expected[2].clone(),
                expected[0].clone(),
                expected[1].clone(),
            ];
        }
        assert_eq!(Cache::default().read(&m, titles).unwrap().trees, expected);
    }
}

#[test]
fn two_writers_can_converge_or_conflict_but_never_erase_newer_drafts() {
    let mut m = DesktopStateMirror::default();
    let ack = apply(&mut m, tabs(2));
    let version = ack.marked[0].1.remote;
    let update = |text: &str| Write {
        edits: vec![Edit {
            expected: version,
            ..edit(0, text)
        }],
        ..Default::default()
    };
    apply(&mut m, update("newer"));
    let before = m.rev();
    assert_eq!(apply(&mut m, update("newer")).marked.len(), 1);
    let conflict = apply(&mut m, update("offline"));
    assert_eq!(conflict.issues[0].3, Reason::Conflict);
    let mut close = Closed {
        scope: "test".into(),
        panel: "p0".into(),
        session: Some("s0".into()),
        remote: version,
    };
    apply(
        &mut m,
        Write {
            closed: vec![close.clone()],
            ..Default::default()
        },
    );
    assert_eq!(m.rev(), before);
    assert_eq!(m.get("draft/p0").unwrap()["text"], "newer");
    close.remote = conflict.issues[0].2;
    apply(
        &mut m,
        Write {
            closed: vec![close],
            ..Default::default()
        },
    );
    assert!(m.get("draft/p0").is_none() && m.get("panel/p0").is_none());
    assert_eq!(m.get("draft/p1").unwrap()["text"], "ok");
}
#[test]
fn legacy_daemon_limits_hidden_sessions_and_rejected_drafts_do_not_create_partial_tabs() {
    let m = DesktopStateMirror::default();
    let legacy = planned(&m, tabs(2), false);
    assert!(legacy.batches.iter().flatten().all(|c| c.key != "splits"));
    let too_many = planned(&m, tabs(128), true);
    assert!(too_many.batches.is_empty() && too_many.ack.refused);
    let mut w = tabs(3);
    w.edits[0].session = Some("hidden".into());
    w.edits[1].draft.uncertain = true;
    let plan = planned(&m, w, true);
    assert_eq!(plan.ack.issues.len(), 2);
    assert_eq!(plan.ack.marked.len(), 1);
    assert_eq!(plan.ack.marked[0].0, "pane2");
}

#[test]
fn bad_routes_and_foreign_draft_paths_are_filtered_without_looking_up_the_wrong_host() {
    let mut m = DesktopStateMirror::default();
    let values = [
        (
            "layout",
            json!({"v":1,"rows":[(["a","b","c","d","e","f","g"].map(|s|json!({"panel":s,"width":1.0})))]}),
        ),
        (
            "panel/a",
            json!({"v":1,"kind":"session","session_id":"a_1"}),
        ),
        (
            "panel/b",
            json!({"v":1,"kind":"session","session_id":"host.name"}),
        ),
        ("panel/c", json!({"v":1,"kind":"compose","session_id":"c"})),
        (
            "panel/d",
            json!({"v":1,"kind":"session","session_id":"a_1"}),
        ),
        (
            "panel/e",
            json!({"v":1,"kind":"session","session_id":"remote://e"}),
        ),
        ("panel/f", json!({"v":1,"kind":"compose"})),
        ("draft/f", json!({"v":1,"text":"[#draft-x]","cursor":0})),
        (
            "panel/g",
            json!({"v":1,"kind":"session","session_id":"g-2","title":"untrusted"}),
        ),
    ];
    m.merge(
        1,
        &values.map(|(k, v)| DesktopStateEntry {
            key: k.into(),
            rev: 1,
            value: Some(v),
        }),
    );
    let mut cache = Cache::default();
    let doc = cache
        .read(&m, |ids| {
            assert_eq!(ids.len(), 2);
            titles(ids)
        })
        .unwrap();
    assert_eq!(doc.rows.len(), 2);
    assert_eq!(doc.rows[1].title, "Session g-2");
    assert_eq!(
        cache
            .read(&m, |_| panic!("catalog reread"))
            .unwrap()
            .rows
            .len(),
        2
    );
    assert!(!document::native_id(&"a".repeat(129)));
    assert!(!document::native_id(""));
}

#[test]
fn first_keystroke_and_close_guard_the_same_pair_of_keys() {
    let mut m = DesktopStateMirror::default();
    let mut blank = tabs(2);
    blank.edits[0] = edit(0, "");
    let ack = apply(&mut m, blank);
    let owner = &ack.marked[0].1;
    assert_eq!(owner.remote, None);
    let close = || Write {
        closed: vec![Closed {
            scope: "host".into(),
            panel: "p0".into(),
            session: Some("s0".into()),
            remote: None,
        }],
        ..Default::default()
    };
    let type_first = || Write {
        edits: vec![edit(0, "typing")],
        ..Default::default()
    };
    for w in [close(), type_first()] {
        let plan = planned(&m, w, true);
        assert_eq!(plan.batches.len(), 1);
        for key in ["panel/p0", "draft/p0"] {
            assert!(plan.batches[0].iter().any(|change| change.key == key));
        }
    }
    apply(&mut m, type_first());
    apply(&mut m, close());
    assert_eq!(m.get("draft/p0").unwrap()["text"], "typing");
}

#[test]
fn bulk_close_frees_room_before_new_edits_and_keeps_each_layout_valid() {
    let mut m = DesktopStateMirror::default();
    let published = apply(&mut m, tabs(127));
    assert_eq!(m.keys().count(), 256);
    let extra = || Write {
        edits: vec![edit(127, "new")],
        order: vec![Split::Leaf { id: "p127".into() }],
        ..Default::default()
    };
    assert!(planned(&m, extra(), true).ack.refused);
    let mut pending: Vec<_> = published
        .marked
        .into_iter()
        .map(|(_, mark)| Closed {
            scope: "test".into(),
            panel: mark.panel,
            session: mark.session,
            remote: mark.remote,
        })
        .collect();
    while !pending.is_empty() {
        let ack = apply(
            &mut m,
            Write {
                closed: pending.clone(),
                ..extra()
            },
        );
        assert!(!ack.refused && !ack.closed.is_empty());
        pending.retain(|p| !ack.closed.contains(p));
        assert_eq!(
            Cache::default().read(&m, titles).unwrap().rows.len(),
            pending.len()
        );
    }
    assert!(!apply(&mut m, extra()).refused);
    assert_eq!(m.get("draft/p127").unwrap()["text"], "new");
}
