//! A peer which forwards a single authorized Jcode Harness stream to its
//! disposable Unix bridge. All addresses and the client key are test-local.
use super::*;
use ::iroh::{Endpoint, EndpointAddr, RelayMode, endpoint::presets};
use iroh_tickets::endpoint::EndpointTicket;
use jcode_sdk::IROH_HARNESS_ALPN;

pub(super) fn verify(ui: &mut Window, alpha: &Path, beta: &Path) {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let node = runtime.block_on(async {
        Endpoint::builder(presets::Minimal)
            .clear_ip_transports()
            .clear_address_lookup()
            .bind_addr("127.0.0.1:0")
            .unwrap()
            .alpns(vec![IROH_HARNESS_ALPN.to_vec()])
            .relay_mode(RelayMode::Disabled)
            .bind()
            .await
            .unwrap()
    });
    let addr = node.bound_sockets()[0];
    assert!(addr.ip().is_loopback());
    let target = EndpointTicket::new(EndpointAddr::new(node.id()).with_ip_addr(addr)).to_string();
    // Explicit private configuration disables public discovery. No relay server is used.
    let unused = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let relay = format!("https://{}/", unused.local_addr().unwrap());
    ui.desk.borrow_mut().hosts.push(Host {
        name: "Disposable beta".into(),
        profile: Profile::Iroh {
            target,
            relay_urls: vec![relay],
        },
        self_host_id: Some("lab-beta".into()),
    });
    let (revoke, mut revoked) = tokio::sync::oneshot::channel::<()>();
    let (disconnect, mut disconnected) = tokio::sync::mpsc::channel::<()>(1);
    let sockets = [
        alpha.join("runtime/verified.sock"),
        beta.join("runtime/verified.sock"),
    ];
    let server = runtime.spawn(async move {
        let mut client = None;
        for (n, socket) in sockets.into_iter().enumerate() {
            let peer = node.accept().await.unwrap().await.unwrap();
            let id = peer.remote_id();
            assert_eq!(id, *client.get_or_insert(id));
            let (mut tx, mut rx) = peer.accept_bi().await.unwrap();
            let server = tokio::net::UnixStream::connect(socket).await.unwrap();
            let (mut r, mut w) = server.into_split();
            tokio::select! {
                _=tokio::io::copy(&mut rx,&mut w)=>assert_eq!(n,0),
                _=tokio::io::copy(&mut r,&mut tx)=>assert_eq!(n,0),
                _=disconnected.recv(), if n==0 => {
                    peer.close(1u32.into(),b"identity mismatch");
                }
                _=&mut revoked=>{
                    assert_eq!(n,1);
                    peer.close(2u32.into(),b"test permission withdrawn");
                    tokio::time::sleep(Duration::from_millis(300)).await;
                }
            }
        }
    });
    let b = peer_data(beta);
    let sid = b["sessions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["name"] == "advisor-lead@kernel")
        .unwrap()["sid"]
        .as_str()
        .unwrap();
    for pass in 0..3 {
        show(ui, "Fleet");
        let choices = buttons(ui, "Open Jcode");
        let second = choices
            .iter()
            .rposition(|(label, _)| label == "advisor.lead")
            .unwrap();
        let before = ui.desk.borrow().jump;
        selected(ui, "Open Jcode", second);
        if pass == 0 {
            // A valid Iroh endpoint is insufficient when the Harness reports a different host.
            ui.settle(|d| d.jump > before && d.tab().harness.view.error.is_some());
            let d = ui.desk.borrow();
            let h = &d.tab().harness;
            assert!(
                h.view
                    .error
                    .as_deref()
                    .unwrap()
                    .contains("identity changed"),
                "{:?}",
                h.view.error
            );
            assert!(!h.view.online && h.view.catalog.is_empty() && h.view.rows.is_empty());
            assert!(h.client().is_none());
            disconnect.try_send(()).unwrap();
        } else {
            ui.settle(|d| {
                d.jump > before
                    && d.tab().harness.view.online
                    && d.tab().harness.view.session_id.is_some()
            });
            let d = ui.desk.borrow();
            assert_eq!(d.tabs.len(), 2);
            let t = d.tab();
            assert!(matches!(&t.host.profile, Profile::Iroh { .. }));
            assert!(t.managed && t.harness.view.read_only && t.harness.client().is_none());
            assert_eq!(t.harness.view.host_id.as_deref(), Some("lab-beta"));
            assert_eq!(t.harness.view.session_id.as_deref(), Some(sid));
        }
    }
    revoke.send(()).unwrap();
    ui.settle(|d| !d.tab().harness.view.online);
    assert!(ui.desk.borrow().tab().harness.view.rows.is_empty());
    assert!(event(ui, "send", json!({"text":"blocked"})).is_err());
    runtime.block_on(server).unwrap();
    assert!(ui.app.host.run_command("close"));
    ui.settle(|d| d.tabs.len() == 1 && d.tab().harness.view.online);
}
