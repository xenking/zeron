use super::*;
use crate::trace::{Status, TraceState};

const TEST_ORIGIN: &str = "http://127.0.0.1:1";

fn test_proof(name: &str) -> String {
    (if name == "g" { "6" } else { name }).repeat(64)
}

fn at(sec: u32) -> String {
    format!("2026-01-02T12:{:02}:{:02}.000Z", sec / 60, sec % 60)
}
fn w1() -> Value {
    let mut trail = Vec::new();
    let mut actors = Vec::new();
    let mut packets = Vec::new();
    for (name, step, queued, closed, status, next) in [
        ("a", "plan", 0, 2, "handoff", Some("q-b")),
        ("b", "check", 2, 12, "handoff", None),
        ("c", "verify", 2, 10, "failed", None),
        ("e", "verify", 15, 25, "handoff", Some("q-g")),
        ("g", "decision", 25, 45, "handoff", Some("q-d")),
        ("d", "publish", 45, 58, "done", None),
    ] {
        trail.push(json!({
            "instanceId":"w1", "stepId":step,"stepRole":step, "trailId":format!("t-{name}"),
            "priorQitemId":format!("q-{name}"),"nextQitemId":next,"actorSession":format!("{name}@lab"),
            "closureReason":status, "closedAt":at(closed)
        }));
        actors.push(json!({"session":format!("{name}@lab"),
            "packetId":format!("q-{name}"), "trailId":format!("t-{name}"), "binding":test_proof(name)}));
        packets.push(
            json!({"packetId":format!("q-{name}"),"destinationSession":format!("{name}@lab"),
           "queuedAt":at(queued), "claimedAt":at(if name=="g" {43} else {queued+1})}),
        );
    }
    trail[0]["closureEvidence"] = json!({"next_qitem_ids":["q-b","q-c"]});
    trail.push(json!({"instanceId":"w1","stepId":"verify","stepRole":"verify","trailId":"t-resume",
        "priorQitemId":"q-c","nextQitemId":"q-e","actorSession":"a@lab","closureReason":"resumed","closedAt":at(15)}));
    trail.reverse();
    json!({
        "instance":{"instanceId":"w1","workflowName":"Release","workflowVersion":"1",
            "createdBySession":"a@lab","boundRig":"lab","status":"completed","version":7,
            "currentFrontier":[],"createdAt":at(0),
            "startedSpec":{"spec":{"steps":[{"id":"plan"},{"id":"check","depends_on":["plan"]},
                {"id":"verify","depends_on":["plan"]},{"id":"decision","depends_on":["check","verify"]},
                {"id":"publish","depends_on":["check","verify","decision"]}]}}},
        "trail":trail,"trailCompleteness":"complete","frontier":[],
        "failures":[{"instanceId":"w1","stepId":"verify","occurrenceId":"failure-1",
            "status":"resolved","failedPacketId":"q-c","redrivePacketId":"q-e","failedAt":at(10)}],
        "executionHistory":{"version":1,"packets":packets,"actors":actors,"transitions":[
            {"packetId":"q-g","transitionId":81,"ts":at(25),"state":"blocked"},
            {"packetId":"q-g","transitionId":82,"ts":at(43),"state":"in-progress"}]}
    })
}

fn fleet() -> Fleet {
    let mut fleet = Fleet::fixture();
    let i = fleet
        .hosts
        .iter()
        .position(|h| h.queue_host_id() == "local")
        .unwrap();
    let mut host = fleet.hosts.remove(i);
    let mut rig = host
        .rigs
        .take()
        .unwrap()
        .into_iter()
        .find(|r| {
            r.pods
                .iter()
                .flatten()
                .any(|p| p.seats.iter().any(|s| s.logical_id == "operator.agent"))
        })
        .unwrap();
    let mut pod = rig
        .pods
        .take()
        .unwrap()
        .into_iter()
        .find(|p| p.seats.iter().any(|s| s.logical_id == "operator.agent"))
        .unwrap();
    let seed = pod
        .seats
        .iter()
        .find(|s| s.logical_id == "operator.agent")
        .unwrap()
        .clone();
    host.id = "host-w1".into();
    host.self_host_id = Some(host.id.clone());
    host.target = HostTarget::primary(TEST_ORIGIN, &host.id);
    rig.id = "r1".into();
    rig.name = "lab".into();
    pod.seats = ["a", "b", "c", "d", "e", "g"]
        .into_iter()
        .map(|name| {
            let mut s = seed.clone();
            s.id = format!("n-{name}");
            s.logical_id = format!("{name}.agent");
            s.canonical_session_name = Some(format!("{name}@lab"));
            s.jcode_session_id = Some(format!("session_{name}"));
            s.jcode_endpoint = None;
            s.route_error = None;
            s.binding = Some(serde_json::from_value(json!(test_proof(name))).unwrap());
            s.session_status = Some("running".into());
            s
        })
        .collect();
    rig.pods = Some(vec![pod]);
    host.rigs = Some(vec![rig]);
    Fleet { hosts: vec![host] }
}

fn evaluate(data: Value, fleet: &Fleet) -> WorkflowTrace {
    evaluate_at(data, fleet, TEST_ORIGIN, "host-w1")
}

fn evaluate_at(data: Value, fleet: &Fleet, base: &str, host: &str) -> WorkflowTrace {
    let snap: wire::Snapshot = serde_json::from_value(data).unwrap();
    let key = Key {
        origin: wire::Origin {
            target: HostTarget::primary(base, "local"),
            id: host.into(),
        },
        instance: snap.instance.workflow.instance_id.clone(),
        created: snap
            .instance
            .workflow
            .created_at
            .map(|t| t.timestamp_millis()),
    };
    let scope = key.scope(base);
    let entry = Entry {
        source: Source::Work(key.item()),
        key,
    };
    project::build(entry, scope, &snap, fleet, &[])
}

#[test]
fn r1_host_loss_and_late_reply_never_replace_a_peer_with_the_same_packet_and_native_id() {
    let mut rig = Rig::init(Some(TEST_ORIGIN.to_owned()));
    let left = evaluate(w1(), &fleet());
    let stale_scope = left.scope().to_owned();
    let left_seat = left.links["packet:q-c"].seat.as_ref().unwrap().clone();
    rig.receive_trace(Ok(Box::new(left)));

    // Simulate an in-flight read that completes after its panel was closed.
    let (release, blocked) = mpsc::channel();
    let (cancelled, delivered) = mpsc::channel();
    rig.start(true, false, move |_, active| {
        blocked.recv_timeout(Duration::from_secs(10)).unwrap();
        cancelled.send(!active.load(Ordering::Acquire)).unwrap();
        Reply::Open(Ok(left_seat))
    });
    rig.show("");
    assert!(rig.workflow().is_none());
    assert!(rig.view().workflow_scope.is_none());

    let peer_base = "http://127.0.0.1:2";
    let mut peer = fleet();
    let b = &mut peer.hosts[0];
    b.id = "host-b".into();
    b.self_host_id = Some(b.id.clone());
    b.target = HostTarget::primary(peer_base, &b.id);
    let mut data = w1();
    data["instance"]["workflowName"] = json!("Peer only");
    let right = evaluate_at(data, &peer, peer_base, "host-b");
    let current = right.scope().to_owned();
    assert_ne!(stale_scope, current);
    let seat = right.links["packet:q-c"].seat.as_ref().unwrap();
    assert_eq!(seat.host, "host-b");
    assert_eq!(seat.native, "session_c");
    rig.base = Some(peer_base.into());
    rig.receive_trace(Ok(Box::new(right)));
    release.send(()).unwrap();
    assert!(delivered.recv_timeout(Duration::from_secs(10)).unwrap());
    rig.poll();
    for operation in ["session", "fleet", "refresh", "back"] {
        assert!(
            rig.workflow_action(&stale_scope, "packet:q-c", operation)
                .is_err()
        );
    }
    assert!(rig.job.is_none());
    assert!(rig.take_open().is_none());
    assert_eq!(rig.workflow_ref().as_deref(), Some(current.as_str()));
    let trace = rig.workflow().unwrap();
    assert_eq!(trace.links("packet:q-c")["session"], true);
    let mut state = TraceState::default();
    assert!(state.action(
        &trace.journal,
        &json!({"action":"select","id":"packet:q-c"})
    ));
    let ui = state.project(&trace.journal);
    assert_eq!(ui["selected"], "packet:q-c");
    assert_eq!(ui["detail"]["host"], "host-b");
    assert!(!ui.to_string().contains("host-w1"));

    rig.receive_trace(Err("Host unavailable".to_owned()));
    assert!(rig.workflow().is_none());
    assert!(
        rig.workflow_action(&current, "packet:q-c", "session")
            .is_err()
    );
    assert!(rig.job.is_none());
    let denied = evaluate_at(w1(), &fleet(), peer_base, "host-b");
    assert_eq!(denied.links("packet:q-c")["session"], false);
}

#[test]
fn r1_delayed_fleet_lookup_needs_both_the_requesting_tab_and_the_same_seat() {
    let mut rig = Rig::init(None);
    rig.install_workflow_fixture();
    let selected = rig.workflow().unwrap().links["packet:q-c"]
        .seat
        .clone()
        .unwrap();
    let scope = rig.workflow_ref();
    rig.base = Some(TEST_ORIGIN.into());
    let requested = selected.clone();
    rig.start(true, false, move |_, _| Reply::Locate(Ok(requested)));
    settle(&mut rig);
    assert!(!rig.apply_location(false));
    assert!(
        !rig.apply_location(true),
        "A cancelled location cannot be replayed"
    );
    assert_eq!(rig.view().section, "Work");
    assert_eq!(rig.workflow_ref(), scope);
    assert!(rig.job.is_none());

    // Between the preflight and the second, independent Fleet read a new
    // occupant can reuse a native ID, even behind the same executor alias.
    for state in ["same", "rebound", "new-node", "other-core"] {
        let mut rig = Rig::init(None);
        rig.install_workflow_fixture();
        rig.location = Some(Box::new(selected.clone()));
        assert!(rig.apply_location(true));
        assert_eq!(rig.view().section, "Fleet");
        let mut current = fleet();
        let host = &mut current.hosts[0];
        let seat = &mut host.rigs.as_mut().unwrap()[0].pods.as_mut().unwrap()[0].seats[2];
        match state {
            "rebound" => {
                seat.binding = Some(serde_json::from_value(json!(test_proof("e"))).unwrap())
            }
            "new-node" => seat.id = "replacement-node".into(),
            "other-core" => {
                host.id = "host-b".into();
                host.self_host_id = Some(host.id.clone());
                host.target = HostTarget::primary("http://127.0.0.1:2", &host.id);
                seat.jcode_endpoint = Some("shared".into());
                rig.routes = vec![Executor {
                    host_id: host.id.clone(),
                    endpoint: "shared".into(),
                    executor_host_id: selected.host.clone(),
                }]
                .into();
            }
            _ => (),
        }
        let mut page = Page {
            routes: rig.routes.clone(),
            ..Default::default()
        };
        page.fleet(&current);
        assert!(
            page.actions
                .values()
                .any(|action| matches!(action, Operation::Open(s)
            if s.native == selected.native
            && executor(&rig.routes, &s.host, s.endpoint.as_deref()) == Some(&selected.host)))
        );
        // The test supplies the new page itself, with no network origin.
        rig.view.notice.clear();
        rig.replace(page);
        assert_eq!(
            rig.view().rows.iter().filter(|r| r.focused).count(),
            usize::from(state == "same"),
            "{state}"
        );
        assert_eq!(rig.view().notice.is_empty(), state == "same", "{state}");
    }
}

#[test]
fn r1_deleted_renamed_and_untrusted_routes_never_inherit_a_recorded_execution() {
    for state in [
        "deleted",
        "renamed",
        "stopped",
        "pending",
        "offline",
        "untrusted",
    ] {
        let mut f = fleet();
        let host = &mut f.hosts[0];
        let seats = &mut host.rigs.as_mut().unwrap()[0].pods.as_mut().unwrap()[0].seats;
        match state {
            "deleted" => {
                seats.remove(2);
            }
            "renamed" => seats[2].canonical_session_name = Some("new@lab".into()),
            "stopped" => seats[2].session_status = Some("stopped".into()),
            "pending" => seats[2].binding = None,
            "offline" => host.error = Some("unreachable".into()),
            _ => seats[2].jcode_endpoint = Some("unknown".into()),
        }
        let trace = evaluate(w1(), &f);
        let c = trace.links("packet:q-c");
        assert_eq!(c["actor"], "c@lab");
        assert_eq!(c["session"], false, "{state}");
        assert_eq!(c["fleet"], false, "{state}");
        assert_eq!(
            trace.journal.span("packet:q-c").unwrap().status,
            Status::Failed
        );
        assert_eq!(trace.links("packet:q-e")["session"], state != "offline");
    }
}

impl Rig {
    /// Frozen W1 for the native window tests. This instance has no HTTP origin.
    pub(crate) fn install_workflow_fixture(&mut self) {
        *self = Rig::init(None);
        self.view.section = "Work".into();
        self.receive_trace(Ok(Box::new(evaluate(w1(), &fleet()))));
    }
}

#[test]
fn w1_keeps_the_two_branches_and_retries_without_counting_the_session() {
    let mut data = w1();
    data["executionHistory"]["packets"]
        .as_array_mut()
        .unwrap()
        .push(json!({"packetId":"unrelated","destinationSession":"e@lab","queuedAt":at(1)}));
    let trace = evaluate(data, &fleet());
    assert_eq!(trace.journal.len(), 7);
    assert!(trace.journal.span("packet:unrelated").is_none());
    assert!(
        trace
            .journal
            .spans()
            .all(|s| s.usage.is_none() && s.turn.is_none())
    );
    assert_eq!(trace.summary["creator"], "a@lab");
    assert_eq!(trace.summary["partial"], false);
    for (name, status) in [
        ("b", Status::Succeeded),
        ("c", Status::Failed),
        ("e", Status::Succeeded),
        ("d", Status::Succeeded),
    ] {
        let id = format!("packet:q-{name}");
        let span = trace.journal.span(&id).unwrap();
        assert_eq!(span.status, status);
        assert_eq!(span.actor, Some(format!("{name}@lab")));
        assert_eq!(trace.links(&id)["session"], true);
        assert_eq!(
            trace.links[&id].seat.as_ref().unwrap().native,
            format!("session_{name}")
        );
    }
    let wait = trace.journal.span("wait:transition:81").unwrap();
    assert_eq!(wait.end_ms.unwrap() - wait.start_ms.unwrap(), 18000);
    assert!(wait.end_ms < trace.journal.span("packet:q-d").unwrap().start_ms);
    let mut view = TraceState::default();
    for (id, words) in [
        ("q-c", vec!["retry", "q-e"]),
        ("q-d", vec!["join", "q-b", "q-e", "q-g"]),
        ("q-a", vec!["dispatch", "q-b", "q-c"]),
    ] {
        assert!(view.action(
            &trace.journal,
            &json!({"action":"select","id":format!("packet:{id}")})
        ));
        let ui = view.project(&trace.journal).to_string();
        for word in words {
            assert!(ui.contains(word), "missing {word} in {ui}")
        }
    }
}

#[test]
fn w1_gate_has_a_blocker_and_no_future_publish() {
    let mut data = w1();
    data["instance"]["currentFrontier"] = json!(["q-g"]);
    data["instance"]["status"] = json!("waiting");
    data["frontier"] = json!([{"packetId":"q-g","stepId":"decision","ownerSession":"g@lab",
        "queueState":"blocked","gate":{"target":"human@host"},"dependsOn":["check","verify"]}]);
    data["trail"]
        .as_array_mut()
        .unwrap()
        .retain(|v| !matches!(v["priorQitemId"].as_str(), Some("q-g" | "q-d")));
    data["executionHistory"]["transitions"]
        .as_array_mut()
        .unwrap()
        .pop();
    data["executionHistory"]["packets"]
        .as_array_mut()
        .unwrap()
        .pop();
    let trace = evaluate(data, &fleet());
    assert_eq!(trace.summary["active"][0]["owner"], "g@lab");
    assert_eq!(trace.summary["blockers"][0]["id"], "packet:q-g");
    assert_eq!(
        trace.links("packet:q-g")["session_label"],
        "Open current owner"
    );
    assert_eq!(
        trace.journal.span("packet:q-g").unwrap().status,
        Status::Waiting
    );
    assert!(trace.journal.span("packet:q-d").is_none());
    assert!(
        trace
            .journal
            .span("wait:transition:81")
            .unwrap()
            .end_ms
            .is_none()
    );
}

#[test]
fn r1_unsupported_history_and_changed_seats_are_not_opened_by_actor_name() {
    let mut data = w1();
    let mut changed = fleet();
    let c = &mut changed.hosts[0].rigs.as_mut().unwrap()[0]
        .pods
        .as_mut()
        .unwrap()[0]
        .seats[2];
    c.jcode_session_id = Some("replacement".into());
    c.binding = Some(serde_json::from_value(json!("0".repeat(64))).unwrap());
    let trace = evaluate(data.clone(), &changed);
    assert_eq!(trace.links("packet:q-c")["session"], false);
    assert_eq!(trace.links("packet:q-e")["session"], true);
    data["executionHistory"]["version"] = json!(99);
    let partial = evaluate(data.clone(), &fleet());
    assert_eq!(partial.summary["partial"], true);
    assert_eq!(partial.links("packet:q-c")["session"], false);
    assert_eq!(
        partial.journal.span("packet:q-c").unwrap().status,
        Status::Failed
    );
    assert!(
        partial
            .journal
            .span("packet:q-c")
            .unwrap()
            .start_ms
            .is_none()
    );
    data["trail"] = json!([]);
    data["failures"] = json!([]);
    data["trailCompleteness"] = json!("recent");
    let empty = evaluate(data, &fleet());
    assert!(empty.journal.is_empty());
    assert_eq!(empty.summary["partial"], true);
}

#[test]
fn r1_identical_delivery_is_idempotent_but_disagreeing_bindings_are_not_opened() {
    let f = fleet();
    let verified = evaluate(w1(), &f);
    let mut data = w1();
    for key in [
        "/trail",
        "/failures",
        "/executionHistory/packets",
        "/executionHistory/actors",
        "/executionHistory/transitions",
    ] {
        let rows = data.pointer_mut(key).unwrap().as_array_mut().unwrap();
        rows.extend_from_within(..);
    }
    let repeated = evaluate(data.clone(), &f);
    assert_eq!(verified.summary, repeated.summary);
    assert_eq!(verified.journal.len(), repeated.journal.len());
    for span in verified.journal.spans() {
        let same = repeated.journal.span(&span.id).unwrap();
        assert_eq!(same.status, span.status);
        assert_eq!(same.start_ms, span.start_ms);
        assert_eq!(verified.links(&span.id), repeated.links(&span.id));
    }
    data["executionHistory"]["actors"][2]["binding"] = json!(test_proof("e"));
    let contested = evaluate(data, &f);
    assert_eq!(contested.links("packet:q-c")["session"], false);
    assert_eq!(contested.links("packet:q-e")["session"], true);
    assert_eq!(contested.summary["partial"], true);

    let mut live = Rig::parallel_workflow_sample(42);
    live["frontier"]
        .as_array_mut()
        .unwrap()
        .extend_from_within(42..43);
    live["instance"]["currentFrontier"]
        .as_array_mut()
        .unwrap()
        .push(json!("q-42"));
    let repeated = evaluate(live.clone(), &f);
    assert_eq!(repeated.journal.len(), 50);
    assert_eq!(
        repeated.journal.span("packet:q-42").unwrap().status,
        Status::Waiting
    );
    live["frontier"][50]["ownerSession"] = json!("c@lab");
    let conflict = evaluate(live, &f);
    assert_eq!(
        conflict.journal.span("packet:q-42").unwrap().status,
        Status::Unknown
    );
    assert!(
        conflict
            .journal
            .span("packet:q-42")
            .unwrap()
            .actor
            .is_none()
    );
    assert!(conflict.links("packet:q-42")["owner"].is_null());
    assert_eq!(conflict.links("packet:q-42")["session"], false);
}

#[test]
fn r1_distinct_hosts_replay_filters_and_partial_graph() {
    let mut data = w1();
    let duplicate = data["trail"][0].clone();
    data["trail"].as_array_mut().unwrap().push(duplicate);
    data["instance"]["startedSpec"]["spec"]["steps"][0]["depends_on"] = json!(["publish"]);
    data["executionHistory"]["packets"][0]["queuedAt"] = json!(at(59));
    data["instance"]["workflowName"] = json!("password=synthetic_hidden");
    data["trail"][0]["closureEvidence"] =
        json!({"output":"private reasoning","auth_token":"synthetic_hidden"});
    let trace = evaluate(data, &fleet());
    assert_eq!(trace.journal.len(), 7);
    assert_eq!(trace.summary["partial"], true);
    assert!(trace.journal.span("packet:q-a").unwrap().start_ms.is_none());
    let mut other = trace.entry.key.clone();
    other.origin.target = HostTarget::primary("http://127.0.0.1:2", "local");
    assert_ne!(other.scope(TEST_ORIGIN), trace.scope());
    assert!(!other.matches(trace.links["packet:q-c"].seat.as_ref().unwrap()));
    other = trace.entry.key.clone();
    other.origin.id = "host-2".into();
    assert_ne!(other.scope(TEST_ORIGIN), trace.scope());
    assert_ne!(trace.entry.key.scope("http://127.0.0.1:2"), trace.scope());
    let mut state = TraceState::default();
    assert!(state.action(&trace.journal, &json!({"action":"actor","value":"c@lab"})));
    let ui = state.project(&trace.journal);
    assert_eq!(ui["matches"], 1);
    assert!(state.action(&trace.journal, &json!({"action":"host","value":"host-2"})));
    assert_eq!(state.project(&trace.journal)["matches"], 0);
    assert!(state.action(&trace.journal, &json!({"action":"reset"})));
    assert!(state.action(
        &trace.journal,
        &json!({"action":"search","value":"synthetic_hidden"})
    ));
    assert_eq!(state.project(&trace.journal)["matches"], 0);
    for text in [
        ui.to_string(),
        trace.summary.to_string(),
        trace.links("packet:q-a").to_string(),
    ] {
        for marker in [
            "synthetic_hidden",
            "private reasoning",
            "session_a",
            "http://127.",
        ] {
            assert!(!text.contains(marker));
        }
        for name in ["a", "b", "c", "d", "e", "g"] {
            assert!(!text.contains(&test_proof(name)[..12]));
        }
    }
    for bad in ["", "..", ".", "a/b", "a?x", "127.0.0.1%2F", "a\\b"] {
        assert!(!wire::instance_id(bad));
    }
}

#[test]
fn w1_recorded_decisions_are_read_only_markers_in_their_own_attempt() {
    let mut data = w1();
    let decision = json!({"actionId":"gate-1","packetId":"q-g","verb":"resolve","actedAt":at(43),
        "actorSession":"human@host","decision":"unused reply"});
    let unrelated =
        json!({"actionId":"foreign","packetId":"elsewhere","verb":"resolve","actedAt":at(44)});
    data["executionHistory"]["decisions"] = json!([decision, decision, unrelated]);
    let trace = evaluate(data, &fleet());
    let marker = trace.journal.span("decision:gate-1").unwrap();
    assert_eq!(marker.parent.as_deref(), Some("packet:q-g"));
    assert_eq!(marker.actor.as_deref(), Some("human@host"));
    assert_eq!(
        marker.start_ms,
        trace.journal.span("wait:transition:81").unwrap().end_ms
    );
    assert!(trace.journal.span("decision:foreign").is_none());
    assert_eq!(trace.links("decision:gate-1")["session"], false);
    let mut state = TraceState::default();
    assert!(state.action(&trace.journal, &json!({"action":"select","id":marker.id})));
    assert!(
        !state
            .project(&trace.journal)
            .to_string()
            .contains("unused reply")
    );
}

impl Rig {
    pub(crate) fn parallel_workflow_sample(blocker: usize) -> Value {
        let mut data = w1();
        data["trail"] = json!([]);
        data["failures"] = json!([]);
        let rows = (0..50)
            .map(|i| {
                json!({
                    "packetId": format!("q-{i}"),
                    "stepId": format!("step-{i}"),
                    "ownerSession": format!("agent-{i}@lab"),
                    "queueState": if i==blocker {"blocked"} else {"in-progress"}
                })
            })
            .collect::<Vec<_>>();
        data["instance"]["currentFrontier"] =
            Value::Array(rows.iter().map(|r| r["packetId"].clone()).collect());
        data["instance"]["status"] = json!("active");
        data["frontier"] = Value::Array(rows);
        data["executionHistory"] = json!({"version":1,"actors":[],
        "packets":(0..50).map(|i|json!({"packetId":format!("q-{i}"),"queuedAt":at(i),"claimedAt":at(i+1)})).collect::<Vec<_>>()});
        data
    }
}

#[test]
fn r1_fifty_parallel_owners_use_a_bounded_window() {
    let data = Rig::parallel_workflow_sample(42);
    let current = fleet();
    let start = Instant::now();
    let trace = evaluate(data, &current);
    let ingest = start.elapsed().as_micros();
    assert_eq!(trace.journal.len(), 50);
    assert_eq!(trace.summary["active"].as_array().unwrap().len(), 50);
    assert_eq!(trace.summary["blockers"][0]["id"], "packet:q-42");
    let mut state = TraceState::default();
    assert!(state.action(
        &trace.journal,
        &json!({"action":"window","limit":12,"value":0})
    ));
    let start = Instant::now();
    let ui = state.project(&trace.journal);
    let cold = start.elapsed().as_micros();
    assert_eq!(ui["rows"].as_array().unwrap().len(), 12);
    assert_eq!(ui["totals"]["attempts"], 50);
    assert_eq!(ui["totals"]["participants"], 50);
    let start = Instant::now();
    for _ in 0..20 {
        std::hint::black_box(state.project(&trace.journal));
    }
    let warm = start.elapsed().as_micros() / 20;
    let start = Instant::now();
    assert!(state.action(
        &trace.journal,
        &json!({"action":"actor","value":"agent-42@lab"})
    ));
    let filtered = state.project(&trace.journal);
    let query = start.elapsed().as_micros();
    assert_eq!(filtered["matches"], 1);
    assert_eq!(filtered["rows"][0]["id"], "packet:q-42");
    println!(
        "workflow_bench n=50 ingest_us={ingest} cold_us={cold} warm_us={warm} query_us={query} window_bytes={}",
        ui.to_string().len()
    );
    assert!(state.action(&trace.journal, &json!({"action":"reset"})));
    assert!(state.action(
        &trace.journal,
        &json!({"action":"filter","value":"waiting"})
    ));
    assert_eq!(state.project(&trace.journal)["matches"], 1);
}

#[test]
fn r1_catalog_keeps_distinct_runs_and_ignores_missing_or_duplicate_assignments() {
    use jcode_desktop_openrig::work::{HostWork, QueueItem, Work, Workflow};
    let trace = evaluate(w1(), &fleet());
    let seat = trace.links["packet:q-e"].seat.as_ref().unwrap();
    let origin = &trace.entry.key.origin;
    let flows = (0..=100)
        .map(|i| {
            serde_json::from_value::<Workflow>(json!({
                "instanceId":format!("wf-{i}"),
                "workflowName":"Release",
                "currentFrontier":[format!("q-{i}")]
            }))
            .unwrap()
        })
        .collect::<Vec<_>>();
    let queue = ["q-0", "q-1", "q-100", "unrelated"]
        .into_iter()
        .map(|id| {
            serde_json::from_value::<QueueItem>(json!({
                "qitemId":id,"destinationSession":"e@lab","state":"pending"
            }))
            .unwrap()
        })
        .collect::<Vec<_>>();
    let mut work = Work {
        hosts: vec![HostWork {
            host: "local".into(),
            queue: Ok(queue.into()),
            workflows: Ok(flows.into()),
        }],
        discovery_issue: None,
    };
    let index = Index::new(&work, std::slice::from_ref(origin));
    assert!(work.hosts[0].workflows.as_ref().unwrap().truncated);
    assert_eq!(index.keys().count(), 100);
    assert_eq!(
        index
            .assigned(seat)
            .into_iter()
            .map(|k| k.instance)
            .collect::<Vec<_>>(),
        ["wf-0", "wf-1"]
    );
    assert_eq!(
        Index::new(&work, &[origin.clone(), origin.clone()])
            .keys()
            .count(),
        0
    );
    let rows = &mut work.hosts[0].queue.as_mut().unwrap().items;
    rows.push(rows[1].clone());
    let index = Index::new(&work, std::slice::from_ref(origin));
    let assigned = index.assigned(seat);
    assert_eq!(assigned.len(), 1);
    assert_eq!(assigned[0].instance, "wf-0");
    work.hosts[0].workflows.as_mut().unwrap().items[1].current_frontier = Some(vec!["q-0".into()]);
    assert!(
        Index::new(&work, std::slice::from_ref(origin))
            .assigned(seat)
            .is_empty()
    );
}

#[test]
fn trace_titles_do_not_repeat_the_seat_or_expose_credential_fields() {
    let role = |role: &str, seat: &str| {
        SessionRole {
            role: role.into(),
            seat: seat.into(),
            status: None,
        }
        .trace_name()
    };
    assert_eq!(role("Verifier", "check@lab"), "Verifier · check@lab");
    assert_eq!(role("  Lead ", "lead"), "lead");
    assert_eq!(role("", "test@lab"), "test@lab");
    assert!(!role("token=hidden", "test@lab").contains("hidden"));
    assert!(!role("Review", "Authorization Redacted").contains("Redacted"));
}

fn settle(rig: &mut Rig) {
    let limit = Instant::now() + Duration::from_secs(15);
    while rig.job.is_some() {
        rig.poll();
        assert!(Instant::now() < limit, "Core timed out");
        thread::sleep(Duration::from_millis(5));
    }
}

/// Requires a fresh isolated W1 created by the private Bun acceptance harness.
/// The executable and all profile paths are supplied by the launcher.
#[test]
#[ignore = "requires disposable W1 Core, synthetic model, five isolated Jcode sessions"]
fn isolated_w1_workflow_navigation() {
    use std::{fs, path::PathBuf};
    let root = PathBuf::from(std::env::var_os("ASTRA_TEST_WORKFLOW_HOME").unwrap())
        .canonicalize()
        .unwrap();
    assert!(root.starts_with("/private/tmp") && root.ends_with("lab-w1"));
    assert_eq!(
        fs::read_to_string(root.join(".allow-astra-core-test")).unwrap(),
        "synthetic-only"
    );
    assert_eq!(
        PathBuf::from(std::env::var_os("OPENRIG_HOME").unwrap()),
        root.join("openrig")
    );
    for key in ["OPENRIG_AUTH_BEARER_TOKEN", "OPENRIG_TERMINAL_BEARER_TOKEN"] {
        assert!(std::env::var_os(key).is_none());
    }
    let read =
        |name: &str| serde_json::from_slice::<Value>(&fs::read(root.join(name)).unwrap()).unwrap();
    let marker = |name: &str| fs::write(root.join(name), b"test").unwrap();
    let wait_marker = |name: &str| {
        let end = Instant::now() + Duration::from_secs(10);
        while !root.join(name).exists() {
            assert!(Instant::now() < end);
            thread::sleep(Duration::from_millis(15));
        }
    };
    let ready = read("ready");
    let instance = ready["instance"].as_str().unwrap();
    let span = |letter: &str| format!("packet:{}", ready["packets"][letter].as_str().unwrap());
    let session = |letter: &str| {
        ready["sessions"]
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["letter"] == letter)
            .unwrap()["sid"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    let mut rig = Rig::new(ready["base"].as_str().unwrap()).unwrap();
    // The same seat owns two active releases. A managed chat must show the choice.
    rig.show("Fleet");
    settle(&mut rig);
    rig.trace_for_seat("lab-w1", &session("a")).unwrap();
    settle(&mut rig);
    assert!(rig.workflow().is_none(), "multiple assignments");
    assert_eq!(rig.view().section, "Work");
    let choices = rig
        .view()
        .rows
        .iter()
        .filter(|r| r.focused && r.actions.iter().any(|b| b.label == "Trace"));
    assert_eq!(choices.count(), 2, "{}", rig.view().notice);
    rig.show("Work");
    settle(&mut rig);
    let button = rig
        .actions
        .iter()
        .find_map(|(id, op)| {
            let Operation::Trace(entry) = op else {
                return None;
            };
            let Source::Work(work) = &entry.source else {
                return None;
            };
            (work.tab == "Workflows" && work.id == instance).then(|| id.clone())
        })
        .expect("Trace on selected Work row");
    rig.click(&button);
    settle(&mut rig);
    let trace = rig
        .workflow()
        .unwrap_or_else(|| panic!("{}", rig.view().notice));
    let scope = trace.scope().to_owned();
    assert_eq!(trace.summary["instance"], instance);
    assert_eq!(trace.summary["creator"], "a-agent@lab");
    assert_eq!(trace.summary["blockers"][0]["id"], span("g"));
    assert_eq!(
        trace.journal.span(&span("c")).unwrap().status,
        Status::Failed
    );
    assert_eq!(
        trace.journal.span(&span("e")).unwrap().status,
        Status::Succeeded
    );
    assert_eq!(
        trace.journal.span(&span("g")).unwrap().status,
        Status::Waiting
    );
    assert!(
        !trace
            .journal
            .spans()
            .any(|s| s.title == "ship" || s.id.contains("unrelated"))
    );
    let mut state = TraceState::default();
    for action in [
        json!({"action":"select","id":span("c")}),
        json!({"action":"seek","value":25}),
        json!({"action":"stop"}),
    ] {
        assert!(state.action(&trace.journal, &action));
        let _ = state.project(&trace.journal);
    }
    for letter in ["e", "c"] {
        assert_eq!(
            rig.workflow().unwrap().links(&span(letter))["session"],
            true
        );
        rig.workflow_action(&scope, &span(letter), "session")
            .unwrap();
        settle(&mut rig);
        assert_eq!(rig.take_open(), Some(("lab-w1".into(), session(letter))));
    }
    rig.workflow_action(&scope, &span("e"), "fleet").unwrap();
    settle(&mut rig);
    assert!(rig.apply_location(true));
    settle(&mut rig);
    assert_eq!(rig.view().section, "Fleet");
    assert_eq!(
        rig.view().rows.iter().find(|r| r.focused).unwrap().label,
        "e.agent"
    );
    rig.restore_workflow(&scope).unwrap();
    settle(&mut rig);
    assert_eq!(rig.workflow_ref(), Some(scope.clone()));
    rig.workflow_action(&scope, "", "back").unwrap();
    settle(&mut rig);
    assert!(
        rig.view()
            .rows
            .iter()
            .any(|r| r.focused && r.actions.iter().any(|b| b.label == "Trace"))
    );
    marker("snapshot");
    wait_marker("counts");
    for key in ["queue", "transitions", "trail"] {
        assert_eq!(read("counts")[key], ready[key]);
    }
    assert_eq!(read("records")["writes"], json!([]));
    marker("approve");
    wait_marker("approved");
    let d = format!("packet:{}", read("ready")["packets"]["d"].as_str().unwrap());
    rig.trace_for_seat("lab-w1", &session("d")).unwrap();
    settle(&mut rig);
    assert_eq!(
        rig.workflow_ref(),
        Some(scope.clone()),
        "{}",
        rig.view().notice
    );
    assert_eq!(
        rig.workflow().unwrap().journal.span(&d).unwrap().status,
        Status::Running
    );
    assert!(
        rig.workflow()
            .unwrap()
            .journal
            .spans()
            .any(|s| s.id.starts_with("decision:")
                && s.parent.as_ref() == Some(&span("g"))
                && s.actor.as_deref() == Some("human@host"))
    );
    marker("revoke");
    wait_marker("revoked");
    rig.workflow_action(&scope, &span("c"), "session").unwrap();
    settle(&mut rig);
    assert!(rig.take_open().is_none());
    assert_eq!(rig.workflow().unwrap().links(&span("c"))["session"], false);
    assert_eq!(rig.workflow().unwrap().links(&span("e"))["session"], true);
    for flag in [
        "legacy",
        "missing",
        "index-only",
        "denied",
        "offline",
        "moved",
    ] {
        marker(flag);
        rig.restore_workflow(&scope).unwrap();
        settle(&mut rig);
        match flag {
            "legacy" | "missing" | "index-only" => {
                let w = rig.workflow().unwrap();
                assert_eq!(w.summary["partial"], true);
                assert_eq!(w.links(&span("e"))["session"], false);
                assert_eq!(w.journal.span(&span("e")).is_some(), flag == "legacy");
                assert_eq!(w.journal.span(&span("c")).is_some(), flag != "index-only");
                assert_eq!(w.links(&d)["session"], flag != "index-only");
                if flag == "legacy" {
                    let event = w.journal.span(&span("c")).unwrap();
                    assert!(event.start_ms.is_some());
                    assert!(event.exec_ms.is_none());
                }
            }
            _ => assert!(rig.workflow().is_none()),
        }
        fs::remove_file(root.join(flag)).unwrap();
    }
    rig.show("");
    assert_eq!(read("records")["writes"], json!([]));
    assert_eq!(read("records")["seed"].as_array().unwrap().len(), 5);
}
