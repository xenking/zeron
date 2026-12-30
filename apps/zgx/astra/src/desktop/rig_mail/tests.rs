use super::*;
use std::{
    io::{BufRead, BufReader, Write as _},
    net::TcpListener,
    time::Instant,
};

struct Studio {
    url: String,
    calls: thread::JoinHandle<Vec<Value>>,
}

// A real loopback listener checks the complete HTTP exchange, including the
// browser-independent request guard required by Studio's ingress port.
fn studio(replies: Vec<(&'static str, Value)>) -> Studio {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let expected = url.clone();
    let calls = thread::spawn(move || {
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut observed = vec![];
        for (route, body) in replies {
            let mut stream = loop {
                match listener.accept() {
                    Ok((s, _)) => break s,
                    Err(e)
                        if e.kind() == std::io::ErrorKind::WouldBlock
                            && Instant::now() < deadline =>
                    {
                        thread::sleep(Duration::from_millis(2))
                    }
                    _ => panic!("Missing {route}"),
                }
            };
            // macOS can inherit O_NONBLOCK from the listener. Only accept()
            // should poll, since the request may arrive after the handshake.
            stream.set_nonblocking(false).unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            let mut reader = BufReader::new(&stream);
            let mut start = String::new();
            reader.read_line(&mut start).unwrap();
            assert_eq!(start.trim(), format!("{route} HTTP/1.1"));
            let mut len = 0;
            let mut from = String::new();
            loop {
                let mut line = String::new();
                assert!(reader.read_line(&mut line).unwrap() > 0);
                if line == "\r\n" {
                    break;
                }
                let (k, v) = line.trim().split_once(':').unwrap();
                match k.to_lowercase().as_str() {
                    "content-length" => len = v.trim().parse().unwrap(),
                    "origin" => from = v.trim().to_owned(),
                    "authorization" | "cookie" => panic!("Unexpected credentials"),
                    _ => (),
                }
            }
            if route.starts_with("POST ") {
                assert_eq!(from, expected);
                let mut buf = vec![0; len];
                reader.read_exact(&mut buf).unwrap();
                observed.push(serde_json::from_slice(&buf).unwrap());
            }
            let raw = body.to_string();
            write!(stream,"HTTP/1.1 200 OK\r\nContent-Length: {}\r\nContent-Type: application/json\r\nConnection: close\r\n\r\n{raw}",raw.len()).unwrap();
        }
        observed
    });
    Studio { url, calls }
}

fn settle(mail: &mut Mail) {
    let deadline = Instant::now() + Duration::from_secs(8);
    while !mail.poll() {
        assert!(mail.busy() && Instant::now() < deadline);
        thread::sleep(Duration::from_millis(2));
    }
}

fn need() -> Value {
    json!({"known":true,"viewKey":"private-person","canWrite":true,"canAnswer":true,"layersKnown":true,
        "items":[{"id":"qitem-0123456789","open":true,"title":"Keep edit?","revision":"private-revision",
            "from":{"name":"Reviewer","kind":"agent","address":"review@private-rig"},
            "reference":{"ref":"EX-1024"},"body":"For the release",
            "ask":{"intent":"decision","questions":[{"id":"apply","question":"Accept?","options":[
                {"id":"refuse","label":"Discard"},{"id":"accept","label":"Keep edit"}]}]}}]})
}

const INBOX: &str = "GET /api/places/needs/items";

fn open_mail(studio: &Studio, layer: &str) -> Mail {
    let mut mail = Mail::default();
    mail.act(&studio.url, &json!({"action":"load","layer":layer}))
        .unwrap();
    settle(&mut mail);
    assert_eq!(mail.view()["notice"], "");
    mail
}

#[test]
fn decision_uses_server_owned_view_revision_and_machine_once() {
    let mut page = need();
    let mut remote = page["items"][0].clone();
    remote["machine"] = json!("remote-123");
    page["items"].as_array_mut().unwrap().push(remote);
    let peer = studio(vec![
        (INBOX, page.clone()),
        (INBOX, page),
        (
            "POST /api/places/needs/answer",
            json!({"ok":true,"outcome":"recorded"}),
        ),
        (INBOX, need()),
    ]);
    let mut mail = open_mail(&peer, "current");
    let view = mail.view();
    let rows = &view["items"];
    assert_ne!(rows[0]["draft"], rows[1]["draft"]);
    assert!(rows[1]["messages"] == false);
    for field in [
        "private-person",
        "private-revision",
        "remote-123",
        "qitem-0123456789",
        "review@private-rig",
    ] {
        assert!(!view.to_string().contains(field));
    }
    let mut action = json!({"action":"answer","id":rows[1]["id"],"choices":{"q0":"other"},"machine":"local","viewKey":"fake","revision":"fake"});
    assert!(mail.act(&peer.url, &action).is_err());
    action["choices"]["q0"] = json!("o1");
    mail.act(&peer.url, &action).unwrap();
    assert!(mail.act(&peer.url, &action).is_err());
    settle(&mut mail);
    assert_eq!(mail.view()["receipt"]["draft"], rows[1]["draft"]);
    assert!(mail.act(&peer.url, &action).is_err());
    let writes = peer.calls.join().unwrap();
    assert_eq!(writes.len(), 1);
    assert_eq!(writes[0]["choices"], json!({"apply":"accept"}));
    assert_eq!(writes[0]["machine"], "remote-123");
    assert_eq!(writes[0]["viewKey"], "private-person");
    assert_eq!(writes[0]["revision"], "private-revision");
    assert!(Uuid::parse_str(string(&writes[0]["operationId"])).is_ok());
}

#[test]
fn revision_or_perspective_change_cancels_before_write() {
    let mut replaced = need();
    replaced["items"][0]["revision"] = json!("new");
    let mut other = need();
    other["viewKey"] = json!("other-person");
    for new in [replaced, other] {
        let peer = studio(vec![(INBOX, need()), (INBOX, new)]);
        let mut mail = open_mail(&peer, "current");
        let row = mail.view()["items"][0].clone();
        mail.act(
            &peer.url,
            &json!({"action":"layer","layer":"later","id":row["id"]}),
        )
        .unwrap();
        settle(&mut mail);
        assert_eq!(mail.view()["notice"], CHANGED);
        assert!(!mail.has_item(string(&row["id"])));
        assert!(peer.calls.join().unwrap().is_empty());
    }
}

#[test]
fn files_are_not_posted_after_a_binding_or_capability_change() {
    const THREAD: &str = "GET /api/studio/agents/review%40private-rig/conversation";
    let original = json!({"canSend":true,"canAttach":true,"binding":"a".repeat(64),"messages":[]});
    for (binding, enabled) in [("b", true), ("a", false)] {
        let next =
            json!({"canSend":true,"canAttach":enabled,"binding":binding.repeat(64),"messages":[]});
        let peer = studio(vec![
            (INBOX, need()),
            (THREAD, original.clone()),
            (INBOX, need()),
            (THREAD, next),
        ]);
        let mut mail = open_mail(&peer, "current");
        let id = mail.view()["items"][0]["id"].clone();
        mail.act(&peer.url, &json!({"action":"messages","id":id}))
            .unwrap();
        settle(&mut mail);
        let view = mail.view();
        let key = format!(
            "rig-mail-tab-a-{}",
            view["items"][0]["attach"].as_str().unwrap()
        );
        assert!(mail.owns_attachment("tab-a", id.as_str(), &key));
        assert!(!mail.owns_attachment("tab-b", id.as_str(), &key));
        assert!(!mail.owns_attachment("tab-a", Some("other"), &key));
        let file = ReplyFile {
            id: "opaque".into(),
            name: "notes.txt".into(),
            bytes: Arc::from(&b"abc"[..]),
        };
        mail.act_with_files(
            &peer.url,
            &json!({"action":"ask","id":id,"text":"Check [#file 1]","reply_key":key}),
            vec![file],
        )
        .unwrap();
        settle(&mut mail);
        assert_eq!(mail.view()["notice"], CHANGED);
        assert!(mail.sent_key().is_none());
        assert!(peer.calls.join().unwrap().is_empty());
    }
}

#[test]
fn press_finds_local_request_and_asks_only_in_its_conversation() {
    const THREAD: &str = "GET /api/studio/agents/review%40private-rig/conversation";
    let binding = "a".repeat(64);
    let thread = json!({"canSend":true,"binding":binding,"messages":[
        {"from":"me","about":{"item":"qitem-0123456789"},"text":"This question"},
        {"role":"assistant","text":"This answer"},
        {"from":"me","about":{"item":"qitem-other"},"text":"Other question"},
        {"from":"agent","text":"Elsewhere"},
    ]});
    let peer = studio(vec![
        (
            "GET /api/places/needs/find?ref=EX-1024",
            json!({"found":true,"open":true,"id":"qitem-0123456789"}),
        ),
        (INBOX, need()),
        (THREAD, thread.clone()),
        (INBOX, need()),
        (
            "POST /api/studio/agents/review%40private-rig/send",
            json!({"delivered":true}),
        ),
        (INBOX, need()),
        (THREAD, thread),
    ]);
    let mut mail = Mail::default();
    mail.act(&peer.url, &json!({"action":"load","ref":"EX-1024"}))
        .unwrap();
    settle(&mut mail);
    let id = mail.view()["selected"].clone();
    assert!(id.is_string());
    mail.act(&peer.url, &json!({"action":"messages","id":id}))
        .unwrap();
    settle(&mut mail);
    let view = mail.view();
    assert!(!view.to_string().contains(&binding));
    assert!(view["items"][0]["attach"].is_null());
    assert!(!view.to_string().contains("Elsewhere"));
    assert_eq!(view["items"][0]["thread"][1]["text"], "This answer");
    mail.act(
        &peer.url,
        &json!({"action":"ask","id":id,"text":"What changed?"}),
    )
    .unwrap();
    settle(&mut mail);
    let writes = peer.calls.join().unwrap();
    assert_eq!(writes[0]["about"]["item"], "qitem-0123456789");
    assert_eq!(writes[0]["binding"], binding);
    assert_eq!(mail.view()["receipt"]["action"], "ask");
}

#[test]
fn uncertain_delivery_does_not_retry_or_report_success() {
    const AGENTS: &str = "GET /api/studio/network";
    let agents = json!({"network":{"id":"installed"},"sentAs":"Lead","agents":[{"id":"c_7","name":"Reviewer","address":"review@internal"}]});
    let peer = studio(vec![
        (AGENTS, agents.clone()),
        (AGENTS, agents),
        (
            "POST /api/studio/network/c_7/requests",
            json!({"saved":true,"unknown":true,"id":"saved-only"}),
        ),
    ]);
    let mut mail = open_mail(&peer, "messages");
    let request =
        json!({"action":"request","id":mail.view()["items"][0]["id"],"text":"Please advise"});
    mail.act(&peer.url, &request).unwrap();
    settle(&mut mail);
    assert_eq!(mail.view()["notice"], UNKNOWN);
    assert!(mail.view()["receipt"].is_null());
    assert!(mail.act(&peer.url, &request).is_err());
    assert_eq!(
        peer.calls.join().unwrap(),
        vec![json!({"text":"Please advise"})]
    );
}

#[test]
fn only_local_studio_and_known_routes_are_allowed() {
    for url in [
        "https://example.test",
        "http://user@127.0.0.1:9440",
        "http://127.0.0.1/path",
        "http://127.0.0.1/?token=bad",
        "file:///tmp/not-a-host",
    ] {
        assert!(origin(url).is_err());
    }
    let local = "http://127.0.0.1:9440";
    assert_eq!(origin("http://127.0.0.1:9440/").unwrap(), local);
    for route in [
        "/api/studio/people/self",
        "/api/places/home/press/frame/../people",
        "//example.test",
        "/api/studio/agents/%2e%2e/send",
    ] {
        assert!(studio_press_frame(local, route).is_err());
        assert!(studio_json(local, route, Some(json!({}))).is_err());
    }
}

#[test]
fn explicit_file_links_are_local_read_targets_only() {
    let mut page = need();
    page["items"][0]["evidence"] = json!("/files/work/review/notes.md");
    page["items"][0]["body"] = json!(
        "[Check](/files/work/review/check.md)\n/files/work/summary.txt\n[External](https://example.test/files/work/other.txt)\n[Blocked](/files/work/../private)\n[Encoded](/files/work/%2e%2e/private)\n[Url](file:///tmp/here)"
    );
    let mut remote = page["items"][0].clone();
    remote["machine"] = json!("remote1");
    page["items"].as_array_mut().unwrap().push(remote);
    let peer = studio(vec![(INBOX, page)]);
    let mail = open_mail(&peer, "current");
    let v = mail.view();
    let refs = &v["items"][0]["links"];
    assert_eq!(refs.as_array().unwrap().len(), 3);
    assert_eq!(
        refs[0]["ref"],
        json!({"root":"work","path":"review/check.md"})
    );
    assert_eq!(refs[0]["label"], "check.md");
    assert_eq!(refs[1]["ref"], json!({"root":"work","path":"summary.txt"}));
    assert_eq!(
        refs[2]["ref"],
        json!({"root":"work","path":"review/notes.md"})
    );
    assert!(v["items"][1]["links"].is_null());
    assert!(peer.calls.join().unwrap().is_empty());
}

#[test]
fn permission_needs_complete_unchanged_command() {
    let mut page = need();
    page["items"][0]["permission"] = json!({"command":"verify --original"});
    let mut changed = page.clone();
    changed["items"][0]["permission"] = json!({"command":"verify --other"});
    let mut truncated = page["items"][0].clone();
    truncated["id"] = json!("qitem-9876543210");
    truncated["permission"]["command"] = json!("verify …");
    page["items"].as_array_mut().unwrap().push(truncated);
    let peer = studio(vec![(INBOX, page), (INBOX, changed)]);
    let mut mail = open_mail(&peer, "current");
    let v = mail.view();
    assert_eq!(v["items"][0]["text"], "verify --original");
    assert_eq!(v["items"][0]["detail"], "For the release");
    assert_eq!(v["items"][0]["answer"], true);
    assert_eq!(v["items"][1]["answer"], false);
    mail.act(
        &peer.url,
        &json!({"id":v["items"][0]["id"], "action":"answer", "choices":{"q0":"o1"}}),
    )
    .unwrap();
    settle(&mut mail);
    assert_eq!(mail.view()["notice"], CHANGED);
    assert!(peer.calls.join().unwrap().is_empty());
}

#[test]
fn denied_permission_and_partial_choice_cannot_be_replaced_with_free_text() {
    let mut page = need();
    page["items"][0]["permission"] = json!({"command":"verify"});
    page["items"][0]["ask"]["answers"] = json!({"apply":"accept"});
    let peer = studio(vec![(INBOX, page)]);
    let mut mail = open_mail(&peer, "current");
    let row = mail.view()["items"][0].clone();
    assert_eq!(row["kind"], "permission");
    assert_eq!(row["free"], false);
    assert_eq!(row["answer"], false);
    for action in ["ask", "reply", "answer", "request"] {
        assert!(
            mail.act(
                &peer.url,
                &json!({"id":row["id"],"action":action,"text":"replace"})
            )
            .is_err()
        );
    }
    assert!(peer.calls.join().unwrap().is_empty());
}

#[test]
fn agent_requests_match_exact_local_seats_not_names_or_remote_twins() {
    let mut page = need();
    let mut remote = page["items"][0].clone();
    remote["machine"] = json!("remote");
    remote["title"] = json!("Same seat on a paired machine.");
    let mut other = page["items"][0].clone();
    other["from"]["address"] = json!("review@other-rig");
    let rows = page["items"].as_array_mut().unwrap();
    rows.push(other);
    rows.push(remote);
    let peer = studio(vec![
        (INBOX, page.clone()),
        ("GET /api/places/needs/items?layer=decided", page),
    ]);
    for answered in [false, true] {
        let list = requests_for_agent(&peer.url, "review@private-rig", answered).unwrap();
        assert_eq!(
            list,
            vec![json!({"title":"Keep edit?", "ref":"EX-1024","text":"For the release"})]
        );
    }
    assert!(peer.calls.join().unwrap().is_empty());
}
