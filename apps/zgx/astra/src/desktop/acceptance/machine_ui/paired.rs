//! Paired Harness over the real SDK. Only the HTTP/WebSocket peer is synthetic.
use super::*;
use std::io::Write;

#[test]
fn paired_wait_keeps_an_attached_session_and_rejections_never_redial() {
    const CHILD: &str = "ASTRA_PAIRED_UI_TEST";
    if env::var_os(CHILD).is_none() {
        let root = tempfile::tempdir_in("/private/tmp").unwrap();
        let result = Process::new(env::current_exe().unwrap())
            .args(["--exact", thread::current().name().unwrap()])
            .env_clear()
            .env(CHILD, root.path())
            .env("HOME", root.path())
            .env("PATH", "/usr/bin:/bin")
            .env("JCODE_HOME", root.path().join("jcode"))
            .env("ASTRA_DEBUG_LOOPBACK", "1")
            .output()
            .unwrap();
        let report = String::from_utf8_lossy(&result.stdout);
        assert!(
            result.status.success() && report.contains("1 passed"),
            "{report}\n{}",
            String::from_utf8_lossy(&result.stderr)
        );
        return;
    }
    let root = PathBuf::from(env::var_os(CHILD).unwrap());
    assert_eq!(jcode_sdk::user_jcode_home(), root.join("jcode"));
    let profile = root.join("profile");
    let open = |port: u16, code: u16| {
        let store = Store::open(profile.clone()).unwrap();
        let settings = profile.join("profiles.json");
        let suffix = if env::var_os("ASTRA_PAIRED_REOPEN").is_some() {
            "/"
        } else {
            ""
        };
        let config = json!({"hosts":[{"name":"North", "profile":{
            "kind":"paired","origin":format!("http://127.0.0.1:{port}{suffix}"),"token":format!("{code:064}")
        }}]});
        fs::write(&settings, config.to_string()).unwrap();
        fs::set_permissions(&settings, fs::Permissions::from_mode(0o600)).unwrap();
        let mut d = Desktop::new(store).unwrap();
        fs::remove_file(&settings).unwrap();
        d.rig = Rig::new("http://127.0.0.1:1").unwrap();
        let host = d.hosts[1].clone();
        d.select(host, Some("existing".into()), false, false)
            .unwrap();
        let mut ui = Window::new(d);
        ui.app.click("#connect");
        ui
    };
    let check = |ui: &mut Window, expected: &str| {
        ui.settle(|d| d.tab().harness.view.error.is_some());
        let d = ui.desk.borrow();
        assert!(
            d.tab()
                .harness
                .view
                .error
                .as_deref()
                .unwrap()
                .contains(expected)
        );
    };
    if let Ok(port) = env::var("ASTRA_PAIRED_REOPEN") {
        check(&mut open(port.parse().unwrap(), 401), "Access revoked");
        return;
    }
    let mut gateway = Peer(
        Process::new("python3")
            .args(["-I", "-S", "-u", "-c", GATEWAY])
            .current_dir(&root)
            .stdout(Stdio::piped())
            .stdin(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let mut out = BufReader::new(gateway.0.stdout.take().unwrap()).lines();
    let port = out.next().unwrap().unwrap().parse::<u16>().unwrap();
    let other = out.next().unwrap().unwrap().parse::<u16>().unwrap();
    let mut denied = vec![];
    for (code, expected) in [
        (401, "Access revoked. Pair this device again"),
        (403, "Access revoked. Pair this device again"),
        (503, "Host at capacity"),
    ] {
        let mut ui = open(port, code);
        if code == 403 {
            // Two tabs race for a rejected credential. Only the first
            // handshake may reach the gateway.
            let host = ui.desk.borrow().tab().host.clone();
            ui.desk
                .borrow_mut()
                .select(host, None, false, true)
                .unwrap();
            check(&mut ui, expected);
            assert!(ui.app.host.run_command("close"));
            ui.settle(|d| d.tab().target.as_deref() == Some("existing"));
        }
        ui.settle(|d| d.tab().harness.view.error.is_some());
        // Keep polling beyond the first local bridge retry. A repeated
        // connection here would also fail the peer's per-request token check.
        let rejected = Instant::now();
        ui.settle(|_| rejected.elapsed() >= Duration::from_millis(350));
        let d = ui.desk.borrow();
        let tab = d.tab();
        assert_eq!(tab.host.name, "North");
        let view = &tab.harness.view;
        assert!(!view.online && view.catalog.is_empty() && view.rows.is_empty());
        assert!(tab.recovery.is_none());
        assert!(
            view.error.as_deref().unwrap().contains(expected),
            "{code}: {:?}",
            view.error
        );
        let tree = ui.app.tree();
        assert!(tree.contains(expected), "{tree}");
        assert!(!tree.contains(&format!("{code:064}")));
        let generation = view.generation;
        drop(d);
        ui.app.click("#connect");
        ui.settle(|d| {
            let v = &d.tab().harness.view;
            v.generation > generation && v.error.is_some()
        });
        check(&mut ui, expected);
        if code != 503 {
            // A distinct draft and a fresh Desktop must also stay offline.
            let host = ui.desk.borrow().tab().host.clone();
            denied.push(host.profile.clone());
            ui.desk
                .borrow_mut()
                .select(host, None, false, true)
                .unwrap();
            check(&mut ui, expected);
            assert!(ui.app.host.run_command("close"));
            ui.settle(|d| d.tab().target.as_deref() == Some("existing"));
            drop(ui);
            if code == 401 {
                // A clean process with the equivalent trailing-slash URL.
                let result = Process::new(env::current_exe().unwrap())
                    .args(["--exact", thread::current().name().unwrap()])
                    .env("ASTRA_PAIRED_REOPEN", port.to_string())
                    .output()
                    .unwrap();
                let report = String::from_utf8_lossy(&result.stdout);
                assert!(
                    result.status.success() && report.contains("1 passed"),
                    "{report}"
                );
                // The same test credential at a distinct origin must still dial.
                check(&mut open(other, 401), expected);
            } else {
                check(&mut open(port, code), expected);
            }
        }
    }
    let mut ui = open(port, 200);
    ui.settle(|d| d.tab().harness.view.prompt_tokens == Some(1000));
    {
        let active = ui.desk.borrow().tab().harness.client().unwrap();
        for old in denied {
            let result = old.desktop_snapshot(&active);
            assert!(result.is_err_and(|e| e.contains("Access revoked")));
        }
    }
    let assert_waiting = |d: &Desktop| {
        let v = &d.tab().harness.view;
        assert_eq!(d.tab().host.name, "North");
        assert_eq!(v.server, "paired-fixture");
        assert_eq!(v.status, "Waiting for available capacity");
        assert_eq!(v.session_id.as_deref(), Some("existing"));
        assert_eq!(v.account.as_deref(), Some("serving"));
        assert_eq!((v.prompt_tokens, v.budget), (Some(1000), Some(8000)));
        assert!(v.online && !v.rows.is_empty() && v.error.is_none());
    };
    assert_waiting(&ui.desk.borrow());
    ui.app.click(r#"role:button "Choose host""#);
    ui.app.frames(42);
    let tree = ui.app.tree();
    assert!(
        tree.contains("North") && tree.contains("Waiting for available capacity"),
        "{tree}"
    );
    assert!(!tree.contains(&format!("{:064}", 200)));
    for (command, label) in [
        ("models", "Serving · serving"),
        ("context", "1000 / 8000 tokens"),
    ] {
        assert!(ui.app.host.run_command(command));
        ui.settle(|d| {
            let view = &d.tab().harness.view;
            if command == "models" {
                view.models == ["model"]
            } else {
                view.details["total_tokens"] == 1000
            }
        });
        ui.app.frames(34);
        assert!(ui.app.tree().contains(label), "{}", ui.app.tree());
        assert_waiting(&ui.desk.borrow());
    }
    let input = gateway.0.stdin.as_mut().unwrap();
    writeln!(input, "resume").unwrap();
    ui.settle(|d| d.tab().harness.view.status == "streaming");
    assert!(ui.desk.borrow().tab().harness.view.online);
    writeln!(input, "close").unwrap();
    ui.settle(|d| !d.tab().harness.view.online);
    let ended = Instant::now();
    ui.settle(|_| ended.elapsed() >= Duration::from_millis(350));
    let d = ui.desk.borrow();
    let tab = d.tab();
    assert_eq!(tab.host.name, "North");
    assert!(tab.recovery.is_none());
    assert!(tab.harness.view.rows.is_empty() && tab.harness.view.catalog.is_empty());
    assert!(tab.harness.view.account.is_none() && tab.harness.view.prompt_tokens.is_none());
    drop(d);
    // A plain socket EOF is not a revocation. An explicit retry may dial.
    ui.app.click("#connect");
    ui.settle(|d| d.tab().harness.view.prompt_tokens == Some(1000));
    assert_waiting(&ui.desk.borrow());
    writeln!(input, "close").unwrap();
    ui.settle(|d| !d.tab().harness.view.online);
    assert_eq!(out.next().unwrap().unwrap(), "no retries or submissions");
    for entry in fs::read_dir(&profile).unwrap().flatten() {
        if entry.file_name().to_string_lossy().starts_with("paired-") {
            let path = entry.path();
            assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o077, 0);
            assert!(matches!(fs::read(path).unwrap().as_slice(), b"" | b"1"));
        }
    }
}

// One request per revoked credential, two for transient capacity and
// a final upgrade with a fresh grant on the very same origin. Accept only
// small, masked SDK text frames and the listed read-only Harness calls.
const GATEWAY: &str = r#"
import base64, hashlib, json, select, struct, sys, time
from http.server import HTTPServer, BaseHTTPRequestHandler

class Gateway(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass
    def do_GET(self):
        assert self.path == '/harness/v1'
        assert self.headers['Authorization'] == 'Bearer ' + str(code).zfill(64)
        if code==403:
            time.sleep(0.15)
        if code != 200:
            text = b'Harness connection limit reached' if code==503 else b'Unknown or revoked auth token'
            status = self.responses[code][0]
            header = f'HTTP/1.1 {code} {status}\r\nConnection: close\r\nContent-Length: {len(text)}\r\n\r\n'
            self.wfile.write(header.encode() + text)
            return
        key = self.headers['Sec-WebSocket-Key'] + '258EAFA5-E914-47DA-95CA-C5AB0DC85B11'
        accept = base64.b64encode(hashlib.sha1(key.encode()).digest()).decode()
        self.wfile.write(('HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\n'
            'Connection: Upgrade\r\nSec-WebSocket-Accept: '+accept+'\r\n\r\n').encode())
        def send(ev, **data):
            msg = json.dumps(dict(v=1, ev=ev, **data)).encode()
            self.wfile.write(struct.pack('!BBH',129,126,len(msg)) + msg if len(msg)>=126 else bytes([129,len(msg)])+msg)
        session = dict(session_id='existing',title='Paired session',status='running',working_dir='/project')
        capabilities = ['sessions', 'streaming', 'session_context_breakdown', 'desktop_state_v1']
        responses = dict(hello=('hello_ok',dict(server='paired-fixture',version=1,capabilities=capabilities)),
            ping=('pong',{}),list_sessions=('sessions',dict(sessions=[session])),
            attach_session=('attached',dict(session=session,pending_ask_ids=[])),
            get_history=('history',dict(session_id='existing',messages=[dict(role='user',content='Earlier question')])),
            list_models=('models',dict(session_id='existing',current='model',models=['model'])),
            session_context_breakdown=('context_breakdown',dict(session_id='existing',estimated=False,
                total_tokens=1000,limit_tokens=8000,categories=[dict(kind='conversation',tokens=1000)])))
        attached = False
        while True:
            ready,_,_=select.select([self.connection,sys.stdin],[],[],15)
            if sys.stdin in ready:
                if input()=='close':
                    return
                send('connection_phase',session_id='existing',phase='streaming')
                continue
            assert ready
            first,size=self.rfile.read(2)
            assert first==129 and 128<=size<255
            n=struct.unpack('!H',self.rfile.read(2))[0] if size==254 else size-128
            mask=self.rfile.read(4)
            req=json.loads(bytes(x ^ mask[i%4] for i,x in enumerate(self.rfile.read(n))))
            if req['req']=='attach_session':
                assert not attached and req['session_id']=='existing'
                attached = True
            ev,data=responses[req['req']]
            send(ev,reply_to=req['id'],**data)
            if req['req']=='get_history':
                send('model_info',session_id='existing',model='model',provider='lab',account_label='serving')
                send('connection_phase',session_id='existing',phase='Waiting for available capacity')
                send('connection_phase',session_id='other',phase='offline')
                send('token_usage',session_id='existing',input=1000,output=0,prompt_tokens=1000,effective_budget=8000)

with HTTPServer(('127.0.0.1',0),Gateway) as server, HTTPServer(('127.0.0.1',0),Gateway) as other:
    server.handle_error=other.handle_error=lambda *args: sys.exit(1)
    print(server.server_port)
    print(other.server_port)
    for code in (401,403,503,503,200,200):
        server.handle_request()
        if code==401:
            assert select.select([server,other],[],[],10)[0]==[other]
            other.handle_request()
    assert not select.select([server,other],[],[],0.4)[0]
    print('no retries or submissions')
"#;
