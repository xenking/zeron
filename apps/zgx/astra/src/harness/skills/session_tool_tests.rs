use super::*;

fn ready(session: &str, count: usize) -> ApiEvent {
    ApiEvent::McpReady {
        session_id: session.into(),
        tool_count: count,
        failed_servers: vec!["calendar".into()],
    }
}

fn refresh() -> Command {
    serde_json::from_value(json!({"kind":"mcp","action":"tools"})).unwrap()
}

#[test]
fn mcp_picker_keeps_context_and_only_caches_names_and_help_for_this_session() {
    for local in [true, false] {
        let (mut w, peer) = tests::worker(local);
        w.view.details = json!({"total_tokens":45});
        w.event(ready("same", 14));
        w.command(refresh()).unwrap();
        let cache = json!(w.view.session_tools);
        assert_eq!(cache["count"], 14);
        assert_eq!(cache["failed"], json!(["calendar"]));
        assert_eq!(
            cache["tools"],
            json!([{"name":"mcp__docs__lookup","description":"Find a page"},{"name":"read","description":"Read files"}])
        );
        assert_eq!(w.view.details["total_tokens"], 45);
        w.event(ready("other", 1));
        assert_eq!(json!(w.view.session_tools), cache);
        w.command(refresh()).unwrap();
        assert_eq!(w.view.details["total_tokens"], 45);
        w.event(ready("same", 15));
        w.command(refresh()).unwrap();
        assert_eq!(w.view.session_tools.count, Some(15));
        w.view.clear_session(2);
        assert!(w.view.session_tools.tools.is_none());
        assert!(w.view.session_tools.count.is_none());
        drop(w);
        let calls = peer.join().unwrap();
        let reads: Vec<_> = calls.iter().filter(|r| r["req"] == "list_tools").collect();
        assert_eq!(reads.len(), 2);
        assert!(reads.iter().all(|r| r["session_id"] == "same"));
    }
}

#[test]
fn mcp_picker_stays_quiet_during_turns_and_never_crosses_read_only_bindings() {
    let (mut w, peer) = tests::worker(false);
    w.view.running = true;
    w.command(refresh()).unwrap();
    w.view.running = false;
    w.view.read_only = true;
    w.event(ready("same", 1));
    assert!(w.command(refresh()).is_err());
    assert!(w.view.session_tools.count.is_none());
    w.view.read_only = false;
    w.view.session_id = Some("another".into());
    w.command(refresh()).unwrap();
    assert!(w.view.session_tools.unavailable);
    assert!(w.view.session_tools.tools.is_none());
    drop(w);
    let calls = peer.join().unwrap();
    let reads: Vec<_> = calls.iter().filter(|r| r["req"] == "list_tools").collect();
    assert_eq!(reads.len(), 1);
    assert_eq!(reads[0]["session_id"], "another");
}
