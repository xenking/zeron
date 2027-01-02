use super::*;
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    sync::{Mutex, atomic::AtomicUsize},
};

#[test]
fn navigating_before_dispatch_preserves_a_decision_and_returns_its_receipt_to_the_right_chat() {
    let mut rig = Rig::new("http://127.0.0.1:1").unwrap();
    rig.detail = Detail::Decisions("here".into(), "one".into());
    let (tx, rx) = mpsc::channel();
    rig.start(true, true, move |_, active| {
        rx.recv_timeout(Duration::from_secs(3)).unwrap();
        assert!(active.load(Ordering::Acquire));
        Reply::Write(Err("Runner refused".to_owned()))
    });
    rig.show("");
    rig.detail = Detail::Decisions("here".into(), "two".into());
    tx.send(()).unwrap();
    settle(&mut rig);
    assert!(rig.view.notice.is_empty());
    rig.detail = Detail::Decisions("here".into(), "one".into());
    rig.restore_receipt();
    assert!(rig.view.notice.contains("Runner refused"));
    assert!(rig.receipts.is_empty());
}

#[test]
fn only_local_operator_origins_can_be_primary() {
    for invalid in [
        "https://example.invalid",
        "http://127.0.0.1/test",
        "http://127.0.0.1:7433/?secret=test",
        "http://user@localhost",
        "http://127.0.0.1:1/x/..",
        "not a URL",
    ] {
        assert!(Rig::new(invalid).is_err());
    }
    let mut rig = Rig::new("http://127.0.0.1:7433").unwrap();
    rig.show("https://example.invalid/");
    assert!(rig.events.is_none() && rig.job.is_none());
    assert!(!rig.poll());
}

#[test]
fn empty_inventory_is_authoritative_but_gaps_and_duplicate_hosts_are_not() {
    let mut fleet = Fleet::fixture();
    let host = fleet.hosts[0].self_host_id.clone().unwrap();
    let mut ids = BTreeSet::from([host.clone()]);
    fleet.hosts[0].rigs = Some(Vec::new());
    assert!(inventory_state(&fleet, &ids, &host, false) == InventoryState::Complete);
    let original = fleet.hosts[0].clone();
    fleet.hosts.push(original);
    assert!(inventory_state(&fleet, &ids, &host, false) == InventoryState::Incomplete);
    fleet.hosts.pop();
    ids.insert("missing-origin".into());
    assert!(inventory_state(&fleet, &ids, &host, false) == InventoryState::Incomplete);
    ids = BTreeSet::from(["standalone".into()]);
    assert!(inventory_state(&fleet, &ids, "standalone", false) == InventoryState::Standalone);
    assert!(inventory_state(&fleet, &ids, "standalone", true) == InventoryState::Incomplete);
}

#[test]
fn alias_overlap_duplicates_and_unavailable_routes_are_not_guessed() {
    let mut fleet = Fleet::fixture();
    let mut page = Page::default();
    page.identify(&fleet);
    assert_eq!(page.managed.len(), 2);
    let (host, native) = page.managed.iter().next().unwrap();
    let target = fleet
        .hosts
        .iter()
        .find(|h| h.self_host_id.as_ref() == Some(host))
        .unwrap()
        .target
        .clone();
    let seat = Seat::resolve(&fleet, &target, native).unwrap();
    assert_eq!(&seat.host, host);
    assert!(
        Seat::resolve(
            &fleet,
            &HostTarget::primary("http://127.0.0.1", "bad"),
            native
        )
        .is_none()
    );
    fleet.hosts.push(
        fleet
            .hosts
            .iter()
            .find(|h| h.target == target)
            .unwrap()
            .clone(),
    );
    assert!(Seat::resolve(&fleet, &target, native).is_none());
    fleet.hosts.pop();
    let old = fleet.hosts.iter_mut().find(|h| h.target == target).unwrap();
    old.error = Some("offline".into());
    assert!(Seat::resolve(&fleet, &target, native).is_none());
    let old = fleet.hosts.iter_mut().find(|h| h.target == target).unwrap();
    old.error = None;
    old.self_host_id = None;
    assert!(Seat::resolve(&fleet, &target, native).is_none());
}

impl Rig {
    pub(crate) fn bind_test_operator(&mut self, host: &str, id: &str) {
        self.managed.insert((host.into(), id.into()));
        self.roles.entry(host.into()).or_default().insert(
            id.into(),
            SessionRole {
                seat: "operator@kernel".into(),
                role: "operator".into(),
                status: None,
            },
        );
    }
}

#[test]
fn role_labels_require_one_verified_seat_on_the_selected_executor() {
    let mut fleet = Fleet::fixture();
    let mut page = Page::default();
    page.identify(&fleet);
    let mut rig = Rig::default();
    let (host, session) = page.managed.iter().next().unwrap().clone();
    rig.replace(page);
    assert!(rig.role("different-host", &session).is_none());
    let role = rig.role(&host, &session).unwrap();
    assert_eq!(role.role, "operator");
    assert_eq!(role.seat, "operator@kernel");
    assert_eq!(role.chat_name(), "Operator · kernel");
    assert_eq!(role.trace_name(), "operator · operator@kernel");
    rig.replace(Page::default()); // Visiting Work does not clear a valid role.
    assert!(rig.role(&host, &session).is_some());

    let duplicate = fleet
        .hosts
        .iter()
        .find(|h| h.self_host_id.as_ref() == Some(&host))
        .unwrap()
        .clone();
    fleet.hosts.push(duplicate);
    let mut ambiguous = Page::default();
    ambiguous.identify(&fleet);
    rig.replace(ambiguous);
    assert!(rig.role(&host, &session).is_none());
    assert!(rig.managed().contains(&(host, session)));
}

#[test]
fn separate_execution_host_disallows_a_fallthrough_to_the_local_harness() {
    let mut fleet = Fleet::fixture();
    for s in fleet
        .hosts
        .iter_mut()
        .flat_map(|h| h.rigs.iter_mut().flatten())
        .flat_map(|r| r.pods.iter_mut().flatten())
        .flat_map(|p| &mut p.seats)
    {
        if s.runtime == Some(Runtime::Jcode) {
            s.jcode_endpoint = Some("private-address-placeholder".into());
        }
    }
    let mut page = Page::default();
    page.identify(&fleet);
    assert!(
        page.roles
            .as_ref()
            .unwrap()
            .values()
            .all(|labels| labels.is_empty())
    );
    page.fleet(&fleet);
    assert!(
        !page
            .actions
            .values()
            .any(|o| matches!(o, Operation::Open(_)))
    );
    assert!(
        page.actions
            .values()
            .any(|o| matches!(o, Operation::Conversation(_)))
    );
    assert!(
        !serde_json::to_string(&page.rows)
            .unwrap()
            .contains("private-address-placeholder")
    );
}

#[test]
fn fleet_shows_model_and_session_differences_without_repeating_equal_values() {
    let mut fleet = Fleet::fixture();
    let seat = |fleet: &mut Fleet, config: &str, work: u64| {
        let s = fleet
            .hosts
            .iter_mut()
            .flat_map(|h| h.rigs.iter_mut().flatten())
            .flat_map(|r| r.pods.iter_mut().flatten())
            .flat_map(|p| &mut p.seats)
            .next()
            .unwrap();
        s.status = Some("running".into());
        s.session_status = Some(if work == 0 { "Running" } else { "waiting" }.into());
        s.activity = Some("Idle".into());
        s.current_work_count = Some(work);
        s.model = Some(config.into());
        s.running_model = Some("model-fast".into());
        let mut page = Page::default();
        page.fleet(fleet);
        page.rows.into_iter().find(|r| r.depth == 3).unwrap().detail
    };
    let equal = seat(&mut fleet, "model-fast", 0);
    assert_eq!(equal.matches("model-fast").count(), 1);
    assert!(
        equal.contains("Idle") && !equal.contains("Work 0") && !equal.contains("Session Running")
    );
    let diff = seat(&mut fleet, "model-large", 3);
    for field in [
        "Running model-fast",
        "Configured model-large",
        "Work 3",
        "Session waiting",
    ] {
        assert!(diff.contains(field), "{field} missing in {diff}");
    }
}

#[test]
fn snapshot_accounts_for_all_desktop_sections_and_absent_values() {
    let snap = Snapshot::fixture();
    assert_eq!(snap.sections.len(), core::SECTIONS.len());
    for (kind, _) in core::SECTIONS {
        assert!(snap.sections.iter().any(|s| s.kind == kind));
    }
    for section in &snap.sections {
        assert!(panel::supported(&format!("{:?}", section.kind)));
    }
    let mut page = Page::default();
    page.fleet(&snap.fleet);
    assert!(page.rows.iter().any(|r| r.detail.contains("Context 41.0%")));
    assert!(!page.rows.iter().any(|r| r.detail.contains("Context 0.0%")));
    page.work(core::work::Work::fixture());
    page.build(build::Build::fixture());
    assert!(
        page.actions
            .values()
            .any(|o| matches!(o, Operation::Preview(..)))
    );
    page.preview(build::fixture_preview("0a25241dadbcaf2d"));
    assert!(page.rows.iter().any(|r| r.label == "Members"));
    assert_eq!(panel::safe("Bearer example"), "[sensitive field withheld]");
    assert_eq!(panel::safe(&"ø".repeat(5000)).chars().count(), 4097);
    for field in [
        "access\u{200b}-token",
        "terminal-token",
        "passwd",
        "api-key",
    ] {
        assert_eq!(panel::safe(field), crate::trace::WITHHELD);
    }
}

#[test]
fn account_metadata_does_not_hide_distinct_estimates_and_reported_charges() {
    let mut page = Page::default();
    page.section(&Snapshot::fixture(), "Cost");
    let row = page.rows.iter().find(|r| r.label == "dev-pi@r").unwrap();
    assert!(row.detail.contains("model-priced estimate"));
    assert!(row.detail.contains("OpenRouter charge"));
    assert!(row.detail.contains("3 charged"));
    assert!(!row.detail.contains("credential env"));
    assert!(row.detail.contains("[sensitive field withheld]"));
}

#[derive(Default)]
struct Peer {
    gets: AtomicUsize,
    streams: AtomicUsize,
    revision: AtomicUsize,
    mode: AtomicUsize,
    can_send: AtomicBool,
    closed: AtomicBool,
    stop: AtomicBool,
    writes: Mutex<Vec<(String, Value)>>,
}

struct Fixture {
    base: String,
    peer: Arc<Peer>,
}
impl Drop for Fixture {
    fn drop(&mut self) {
        self.peer.stop.store(true, Ordering::SeqCst);
    }
}
impl Fixture {
    fn new() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let peer = Arc::new(Peer::default());
        let service = peer.clone();
        thread::spawn(move || {
            while !service.stop.load(Ordering::Acquire) {
                match listener.accept() {
                    Ok((stream, _)) => {
                        let context = service.clone();
                        thread::spawn(move || {
                            let _ = context.handle(stream);
                        });
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(1))
                    }
                    Err(_) => return,
                }
            }
        });
        Self { base, peer }
    }
}

impl Peer {
    fn handle(&self, mut stream: TcpStream) -> std::io::Result<()> {
        stream.set_nonblocking(false)?;
        stream.set_read_timeout(Some(Duration::from_secs(2)))?;
        let mut reader = BufReader::new(&stream);
        let mut first = String::new();
        reader.read_line(&mut first)?;
        let mut words = first.split_whitespace();
        let method = words.next().unwrap_or("");
        let route = words.next().unwrap_or("");
        let mut length = 0;
        for line in reader.by_ref().lines() {
            let line = line?;
            if line.is_empty() {
                break;
            }
            if let Some((k, v)) = line.split_once(':')
                && k.eq_ignore_ascii_case("content-length")
            {
                length = v.trim().parse::<usize>().unwrap().min(65_536);
            }
        }
        if route == "/api/activity/events" {
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\ndata: {{\"kind\":\"changed\"}}\n\n"
            )?;
            self.streams.fetch_add(1, Ordering::SeqCst);
            while !self.stop.load(Ordering::Acquire) && stream.write_all(b": keepalive\n\n").is_ok()
            {
                thread::sleep(Duration::from_millis(20));
            }
            self.streams.fetch_sub(1, Ordering::SeqCst);
            return Ok(());
        }
        let mut status = "200 OK";
        let mode = self.mode.load(Ordering::SeqCst);
        let closed = self.closed.load(Ordering::SeqCst);
        let payload = if method == "POST" {
            let mut body = vec![0; length];
            reader.read_exact(&mut body)?;
            let value: Value = serde_json::from_slice(&body)?;
            self.writes.lock().unwrap().push((route.into(), value));
            match mode {
                1 => {
                    status = "409 Conflict";
                    json!({"ok":false,"detail":"Revision refused at Core."})
                }
                2 => {
                    self.closed.store(true, Ordering::SeqCst);
                    return Ok(());
                }
                3 => json!({"ok":false,"detail":"Denied by Core."}),
                4 => json!({"ok":true,"state":"refused","reason":"Operator rejected."}),
                8 => {
                    json!({"ok":true,"seat":{"nodeId":"operator"},"to":"test","applied":"next_launch"})
                }
                9 => json!({"ok":true,"seat":{"nodeId":"operator"},"to":"test","applied":"now"}),
                13 => json!({"ok":true,"seat":{"nodeId":"operator"},"to":"test","changed":true}),
                10 => json!({"entry":{"outboxId":"message-1"},"effect":"Retired"}),
                11 => json!({"unknown":true,"delivered":false}),
                17..=22 => json!({"delivered":true,"files":1}),
                12 => {
                    thread::sleep(Duration::from_millis(150));
                    self.closed.store(true, Ordering::SeqCst);
                    json!({"ok":true})
                }
                _ => {
                    self.closed.store(true, Ordering::SeqCst);
                    json!({"ok":true,"delivered":true})
                }
            }
        } else {
            self.gets.fetch_add(1, Ordering::SeqCst);
            match route {
                "/healthz" => json!({"selfHostId":"host1","status":"ok"}),
                "/api/hosts" => json!({"ownName":"test","hosts":[]}),
                "/api/rigs/summary" => json!([{"id":"rig","name":"kernel"}]),
                "/api/rigs/rig/nodes" => {
                    json!([{"nodeId":"operator","logicalId":"operator.agent","runtime":"jcode","nativeRef":"session_1",
                    "canonicalSessionName":"operator@kernel","sessionStatus":"running","podId":"p"}])
                }
                "/api/queue/list?limit=101&sort=updated" => json!([{
                    "qitemId":"step",
                    "destinationSession": if mode == 14 { "replacement@kernel" } else { "operator@kernel" }
                }]),
                "/api/workflow/list?limit=101" => json!([{
                    "instanceId":"release", "workflowName":"Release", "currentFrontier":["step"],
                    "createdBySession":"advisor@kernel"
                }]),
                "/api/queue/list?attention=1" if !closed => {
                    json!([{"qitemId":"q","summary":"Choice","state":"pending","sourceSession":"operator@kernel","humanQuestions":[
                        {"id":"first","question":"How?","options":[{"id":"a","label":"A"}]},
                        {"id":"second","question":"Where?","options":[{"id":"b","label":"B"}]}
                    ]}])
                }
                "/api/attention?kind=action" if closed => json!({"sources":[],"items":[]}),
                "/api/attention?kind=action" => {
                    json!({"sources":[],"items":[{"id":"queue:q","revision":format!("rev{}",self.revision.load(Ordering::SeqCst)),"answer":{"verb":"answer"}}]})
                }
                "/api/activity/parked?rig=kernel" if mode == 10 => json!({"rig":{"seats":[{
                    "seatNodeId":"operator","sessionName":"operator@kernel","parked":true,"reason":"review","activity":{}
                }]}}),
                "/api/activity/parked?rig=kernel" => json!({"rig":{"seats":[]}}),
                "/api/seat/held-messages/operator%40kernel?limit=100&offset=0" if mode == 10 => {
                    json!({"truncated":false,"items":[{"outboxId":"message-1","senderSession":"sender@kernel",
                        "destinationSession":"operator@kernel","body":"test","tsDispatched":"2026-01-01T00:00:00Z",
                        "deliveryState":"retained","guardBinding":{"nodeId":"operator"}}]})
                }
                "/api/seat/model-catalog/node/operator" => {
                    json!({"ok":true,"seat":{"nodeId":"operator"},"runtime":"jcode",
                    "saved":{"model":"desired"}})
                }
                "/api/seat/held-messages/operator%40kernel?limit=100&offset=0" => {
                    json!({"truncated":false,"items":[]})
                }
                "/api/jcode-conversations" if mode == 15 => {
                    status = "503 Service Unavailable";
                    json!({})
                }
                "/api/jcode-conversations" if mode == 16 => json!({"seats":[]}),
                "/api/jcode-conversations" => {
                    json!({"seats":[{"seat":"operator@kernel","state":"working","binding":"c".repeat(64),
                    "endpoint":if mode==7{Some("separate")}else{None}}]})
                }
                "/api/jcode-conversations/paired/nas/operator%40kernel" => {
                    json!({"state":"working","messages":[],"binding":"c".repeat(64),
                    "machine": if mode==20 { "other" } else { "nas" },
                    "canSend":true,"canAttach":true,
                    "endpoint": if mode==22 { "moved" } else { "separate" },
                    "attachmentBinding": match mode {
                        19 => None,
                        21 => Some("e".repeat(64)),
                        _ => Some("d".repeat(64)),
                    }})
                }
                "/api/jcode-conversations/operator%40kernel" if mode == 18 => {
                    json!({"state":"working","messages":[],"binding":"c".repeat(64),
                        "endpoint":"separate","canAttach":true,"canSend":true})
                }
                "/api/jcode-conversations/operator%40kernel" => {
                    json!({"binding":"c".repeat(64),"state":if mode==6{"detached"}else{"working"},"model":"effective",
                    "messages":[{"role":"user","text":"transient history"}],"canAttach":mode==17,"canSend":self.can_send.load(Ordering::SeqCst)})
                }
                r if r.starts_with("/api/queue/list?tag=") && mode == 4 => {
                    json!([{"qitemId":"perm","state":"pending",
                    "tags":["runner-permission","permission-node:n","permission-generation:1"],
                    "humanQuestions":[{"id":"permission","question":"Continue?","options":[{"id":"block","label":"Decline"}]}]}])
                }
                r if r.starts_with("/api/queue/list?") => json!([]),
                _ => {
                    status = "404 Not Found";
                    json!({})
                }
            }
        };
        let body = payload.to_string();
        write!(
            stream,
            "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
    }
}

fn settle(rig: &mut Rig) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while rig.job.is_some() || !rig.lookup.is_empty() || rig.refresh {
        rig.poll();
        assert!(Instant::now() < deadline, "Timed out waiting for fixture");
        thread::sleep(Duration::from_millis(2));
    }
}
fn click(rig: &mut Rig, label: &str) {
    let id = rig
        .view
        .rows
        .iter()
        .flat_map(|r| &r.actions)
        .find(|b| b.label == label)
        .unwrap_or_else(|| {
            panic!(
                "Missing {label} in {}",
                serde_json::to_string(&rig.view).unwrap()
            )
        })
        .id
        .clone();
    rig.click(&id);
}
fn decide(rig: &mut Rig) {
    let id = rig.view.prompt.as_ref().unwrap().id.clone();
    rig.confirm(&id, "test");
    rig.confirm(&id, "test");
    settle(rig);
}

fn check_executor_inventory(fixture: &Fixture, route: &Executor) {
    let origin = &route.host_id;
    let worker = &route.executor_host_id;
    let local = BTreeSet::from([origin.clone()]);
    let both = BTreeSet::from([origin.clone(), worker.clone()]);
    // Core's nodes response identifies session_1, but only the conversations
    // summary says whether it runs locally or on the separate machine.
    for (mode, complete) in [(15, false), (16, false), (0, true), (7, true)] {
        fixture.peer.mode.store(mode, Ordering::SeqCst);
        let mut fleet = core::fetch_hud_fleet(&fixture.base, &local).unwrap();
        let mut executor = fleet.hosts[0].clone();
        executor.self_host_id = Some(worker.clone());
        executor.rigs = Some(Vec::new());
        fleet.hosts.push(executor);
        managed::resolve_executors(&mut fleet);
        assert!(inventory_state(&fleet, &local, origin, true) == InventoryState::Complete);
        assert_eq!(
            inventory_state(&fleet, &both, worker, true) == InventoryState::Complete,
            complete,
            "presence mode {mode}"
        );
        let mut page = Page {
            routes: vec![route.clone()].into(),
            ..Default::default()
        };
        page.identify(&fleet);
        assert_eq!(
            page.managed.contains(&(worker.clone(), "session_1".into())),
            mode == 7
        );
    }
}

#[test]
fn synthetic_core_checks_action_identity_refresh_failure_and_single_delivery() {
    // Never pass the operator's OpenRig credentials to a loopback fixture.
    if std::env::var_os("ASTRA_TEST_CORE_CHILD").is_none() {
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .arg("--exact")
            .arg(thread::current().name().unwrap())
            .env("ASTRA_TEST_CORE_CHILD", "1")
            .env(
                "OPENRIG_HOME",
                std::env::temp_dir().join(format!("astra-no-credentials-{}", std::process::id())),
            )
            .env_remove("OPENRIG_AUTH_BEARER_TOKEN")
            .env_remove("OPENRIG_TERMINAL_BEARER_TOKEN")
            .status()
            .unwrap();
        assert!(status.success());
        return;
    }
    let fixture = Fixture::new();
    let state = &fixture.peer;
    let mut rig = Rig::new(&fixture.base).unwrap();
    rig.watch_host("host1", false);
    assert!(rig.is_checking("host1"));
    settle(&mut rig);
    assert!(!rig.is_checking("host1"));
    assert!(
        rig.managed()
            .contains(&("host1".into(), "session_1".into()))
    );
    assert!(rig.role("host1", "session_1").is_some());
    assert!(rig.role("host2", "session_1").is_none());
    assert!(rig.was_managed_locally("session_1"));
    assert!(!rig.was_managed_locally("unrelated"));

    // The displayed owner still has a running seat but lost the assignment.
    rig.show("Work");
    settle(&mut rig);
    click(&mut rig, "Inspect");
    settle(&mut rig);
    state.mode.store(14, Ordering::SeqCst);
    click(&mut rig, "Open Jcode session");
    settle(&mut rig);
    assert!(rig.take_open().is_none());
    assert!(rig.view.notice.contains("owner or seat changed"));
    assert!(state.writes.lock().unwrap().is_empty());
    state.mode.store(0, Ordering::SeqCst);
    for _ in 0..2 {
        rig.show("Fleet");
        settle(&mut rig);
        click(&mut rig, "Open Jcode");
        settle(&mut rig);
        assert_eq!(rig.take_open(), Some(("host1".into(), "session_1".into())));
        assert!(rig.take_open().is_none());
    }
    rig.show("Inbox");
    settle(&mut rig);
    click(&mut rig, "B");
    assert!(rig.view.prompt.as_ref().unwrap().effect.contains("Where?"));
    let stale = rig.view.prompt.as_ref().unwrap().id.clone();
    rig.cancel();
    rig.confirm(&stale, "test");
    click(&mut rig, "A");
    let stale = rig.view.prompt.as_ref().unwrap().id.clone();
    rig.show("Fleet");
    rig.confirm(&stale, "test");
    settle(&mut rig);
    rig.show("Inbox");
    settle(&mut rig);
    click(&mut rig, "B");
    state.revision.store(1, Ordering::SeqCst);
    decide(&mut rig);
    assert!(rig.view.notice.contains("revision"));
    assert!(state.writes.lock().unwrap().is_empty());
    for (mode, reason) in [
        (1, "Revision refused"),
        (3, "Denied by Core"),
        (4, "Runner refused"),
    ] {
        state.mode.store(mode, Ordering::SeqCst);
        rig.show("Inbox");
        settle(&mut rig);
        click(&mut rig, if mode == 4 { "Decline" } else { "A" });
        decide(&mut rig);
        assert!(rig.view.notice.contains(reason), "{}", rig.view.notice);
    }
    state.mode.store(2, Ordering::SeqCst);
    rig.show("Inbox");
    settle(&mut rig);
    click(&mut rig, "B");
    decide(&mut rig);
    assert!(
        rig.view.notice.contains("timed out"),
        "{} {:?}",
        rig.view.notice,
        state.writes.lock().unwrap()
    );
    assert!(
        rig.view
            .rows
            .iter()
            .any(|row| row.label == "No pending requests")
    );
    let writes = state.writes.lock().unwrap();
    assert_eq!(writes.len(), 4);
    assert_eq!(writes.last().unwrap().0, "/api/mission-control/action");
    assert_eq!(
        writes.last().unwrap().1,
        json!({"verb":"answer","qitemId":"q","actorSession":"human@host","authority":"primary-user","questionId":"second","optionId":"b","expectedRevision":"rev1"})
    );
    drop(writes);

    let route = Executor {
        host_id: "host1".into(),
        endpoint: "separate".into(),
        executor_host_id: "host2".into(),
    };
    check_executor_inventory(&fixture, &route);
    assert!(
        Rig::new(&fixture.base)
            .unwrap()
            .with_executors(vec![route.clone(), route.clone()])
            .is_err()
    );
    state.mode.store(7, Ordering::SeqCst);
    rig.show("Fleet");
    settle(&mut rig);
    assert!(
        !rig.actions
            .values()
            .any(|op| matches!(op, Operation::Open(_)))
    );
    let mut paired = Rig::new(&fixture.base)
        .unwrap()
        .with_executors(vec![route])
        .unwrap();
    paired.show("Fleet");
    settle(&mut paired);
    click(&mut paired, "Open Jcode");
    settle(&mut paired);
    assert_eq!(
        paired.take_open(),
        Some(("host2".into(), "session_1".into()))
    );
    paired.show("");
    state.mode.store(6, Ordering::SeqCst);
    state.can_send.store(true, Ordering::SeqCst);
    rig.show("Fleet");
    settle(&mut rig);
    click(&mut rig, "Conversation");
    settle(&mut rig);
    assert!(
        !serde_json::to_string(&rig.view)
            .unwrap()
            .contains("transient history")
    );
    assert!(
        !rig.actions
            .values()
            .any(|a| matches!(a, Operation::Message(..)))
    );
    state.mode.store(0, Ordering::SeqCst);
    rig.read(true);
    settle(&mut rig);
    click(&mut rig, "Message");
    assert!(rig.view.prompt.as_ref().unwrap().attach.is_none());
    state.can_send.store(false, Ordering::SeqCst);
    decide(&mut rig);
    assert_eq!(state.writes.lock().unwrap().len(), 4);
    state.can_send.store(true, Ordering::SeqCst);
    rig.read(true);
    settle(&mut rig);
    click(&mut rig, "Message");
    decide(&mut rig);
    assert_eq!(state.writes.lock().unwrap().len(), 5);
    assert_eq!(
        state.writes.lock().unwrap().last().unwrap().1,
        json!({"text":"test","binding":"c".repeat(64)})
    );
    state.mode.store(11, Ordering::SeqCst);
    click(&mut rig, "Message");
    decide(&mut rig);
    assert!(rig.view.notice.contains("unconfirmed"));
    assert_eq!(state.writes.lock().unwrap().len(), 6);
    assert!(
        rig.view
            .rows
            .iter()
            .any(|r| r.detail.contains("Running model effective")
                && r.detail.contains("Saved model desired"))
    );
    for (mode, outcome) in [
        (1, "Revision refused"),
        (8, "next launch"),
        (9, "running model"),
        (13, "Could not verify the saved model"),
    ] {
        state.mode.store(mode, Ordering::SeqCst);
        click(&mut rig, "Set model");
        decide(&mut rig);
        assert!(rig.view.notice.contains(outcome), "{}", rig.view.notice);
        let writes = state.writes.lock().unwrap();
        let (path, body) = writes.last().unwrap();
        assert_eq!(path, "/api/seat/set-model/node/operator");
        assert_eq!(body["model"], "test");
        assert!(body.get("operator").is_none());
    }
    let before_held = state.writes.lock().unwrap().len();
    state.mode.store(10, Ordering::SeqCst);
    rig.show("Inbox");
    settle(&mut rig);
    assert!(
        rig.view
            .rows
            .iter()
            .any(|r| r.detail.contains("Parked · rig/operator"))
    );
    click(&mut rig, "Retire held message");
    let intent = rig.view.prompt.as_ref().unwrap().id.clone();
    rig.confirm(&intent, "   ");
    assert_eq!(state.writes.lock().unwrap().len(), before_held);
    decide(&mut rig);
    assert_eq!(
        state.writes.lock().unwrap().last().unwrap().0,
        "/api/seat/retire-held-message/operator%40kernel/message-1"
    );
    state.mode.store(12, Ordering::SeqCst);
    state.closed.store(false, Ordering::SeqCst);
    rig.show("Inbox");
    settle(&mut rig);
    click(&mut rig, "B");
    let request = rig.view.prompt.as_ref().unwrap().id.clone();
    rig.confirm(&request, "");
    let deadline = Instant::now() + Duration::from_secs(3);
    while state.writes.lock().unwrap().len() == before_held + 1 {
        assert!(Instant::now() < deadline);
        thread::sleep(Duration::from_millis(2));
    }
    rig.show("Fleet");
    rig.show("Inbox");
    rig.confirm(&request, "");
    settle(&mut rig);
    assert_eq!(state.writes.lock().unwrap().len(), before_held + 2);
    assert!(
        rig.view
            .rows
            .iter()
            .any(|row| row.label == "No pending requests")
    );
    assert!(state.streams.load(Ordering::SeqCst) > 0);
    rig.show("");
    let deadline = Instant::now() + Duration::from_secs(2);
    while state.streams.load(Ordering::SeqCst) > 0 {
        assert!(Instant::now() < deadline);
        thread::sleep(Duration::from_millis(20));
    }
    let before = state.gets.load(Ordering::SeqCst);
    rig.last_read = Instant::now() - Duration::from_secs(100);
    assert!(!rig.poll());
    assert!(rig.job.is_none() && rig.events.is_none());
    assert_eq!(before, state.gets.load(Ordering::SeqCst));
    check_managed_files(&fixture.base, state);
    check_paired_files(&fixture.base, state);
}

fn check_paired_files(base: &str, state: &Peer) {
    let get = |mode, machine| {
        state.mode.store(mode, Ordering::SeqCst);
        managed::conversation(base, machine, "operator@kernel")
    };
    let before = state.writes.lock().unwrap().len();
    let selected = get(18, "nas").unwrap().1.unwrap();
    assert!(selected.can_attach());
    assert!(!get(19, "nas").unwrap().1.unwrap().can_attach());
    assert!(get(20, "nas").is_err());
    for changed in [21, 22] {
        assert!(get(changed, "nas").unwrap().1.as_ref() != Some(&selected));
    }
    assert_eq!(state.writes.lock().unwrap().len(), before);
    let files = vec![json!({"name":"notes.txt","mime":"text/plain","data":"YWJj"})];
    for (machine, prefix) in [("nas", "paired/nas/"), ("local", "")] {
        let recipient = get(18, machine).unwrap().1.unwrap();
        recipient
            .send_with_files("Check [#file 1]", files.clone())
            .unwrap();
        let writes = state.writes.lock().unwrap();
        let (path, body) = writes.last().unwrap();
        assert_eq!(
            *path,
            format!("/api/jcode-conversations/{prefix}operator%40kernel/with-files")
        );
        assert_eq!(body["endpoint"], "separate");
        assert_eq!(body["files"], json!(files));
        if machine == "local" {
            assert!(body.get("attachmentBinding").is_none());
        } else {
            assert_eq!(body["attachmentBinding"], "d".repeat(64));
        }
    }
    assert_eq!(state.writes.lock().unwrap().len(), before + 2);
}

fn check_managed_files(base: &str, state: &Peer) {
    let mut rig = Rig::new(base).unwrap();
    state.mode.store(17, Ordering::SeqCst);
    state.can_send.store(true, Ordering::SeqCst);
    rig.show("Fleet");
    settle(&mut rig);
    click(&mut rig, "Conversation");
    settle(&mut rig);
    let before = state.writes.lock().unwrap().len();
    for revoked in [true, false] {
        state.mode.store(17, Ordering::SeqCst);
        rig.read(true);
        settle(&mut rig);
        click(&mut rig, "Message");
        let prompt = rig.view.prompt.as_ref().unwrap();
        let id = prompt.id.clone();
        assert_eq!(prompt.attach, Some(format!("rig-seat-{id}")));
        if revoked {
            state.mode.store(0, Ordering::SeqCst);
        }
        let file = crate::harness::ReplyFile {
            id: "opaque".into(),
            name: "notes.txt".into(),
            bytes: Arc::from(&b"abc"[..]),
        };
        rig.confirm_with_files(&id, "Check [#file 1]", vec![file]);
        rig.confirm(&id, "duplicate");
        settle(&mut rig);
        assert_eq!(
            state.writes.lock().unwrap().len(),
            before + usize::from(!revoked)
        );
    }
    let writes = state.writes.lock().unwrap();
    let (path, body) = writes.last().unwrap();
    assert_eq!(
        path,
        "/api/jcode-conversations/operator%40kernel/with-files"
    );
    assert_eq!(
        *body,
        json!({"binding":"c".repeat(64),"text":"Check [#file 1]",
        "files":[{"name":"notes.txt","mime":"text/plain","data":"YWJj"}]})
    );
}
