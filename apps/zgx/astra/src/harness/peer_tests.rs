//! Disposable Iroh peers with an existing isolated Harness and an optional local relay.
use super::{Harness, Profile, View};
use iroh::{Endpoint, EndpointAddr, RelayMode, endpoint::presets};
use jcode_sdk::IROH_HARNESS_ALPN;
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    thread,
    time::Duration,
};
pub(super) fn loopback_roots(home: &Path) -> Option<iroh::tls::CaTlsConfig> {
    let tmp = std::env::var_os("ASTRA_TEST_PEER").map(PathBuf::from)?;
    if tmp.join("client") != home
        || std::fs::read_to_string(tmp.join("marker")).ok()?.trim() != "synthetic-only"
    {
        return None;
    }
    let cert = std::fs::read(tmp.join("cert.der")).ok()?;
    Some(iroh::tls::CaTlsConfig::embedded().with_extra_roots([cert.into()]))
}

#[derive(Default)]
pub(crate) struct StreamCounts {
    pub(crate) opened: AtomicUsize,
    pub(crate) live: AtomicUsize,
}

struct LiveStream(Arc<StreamCounts>);

impl Drop for LiveStream {
    fn drop(&mut self) {
        self.0.live.fetch_sub(1, Ordering::Relaxed);
    }
}

/// Mirror Jcode's one local API socket per bidirectional QUIC stream.
pub(crate) async fn forward(
    peer: iroh::endpoint::Connection,
    socket: PathBuf,
    mut access: tokio::sync::watch::Receiver<bool>,
    counts: Arc<StreamCounts>,
) {
    let mut streams = tokio::task::JoinSet::new();
    loop {
        tokio::select! {
            Some(done) = streams.join_next() => done.unwrap(),
            change = access.changed() => {
                if change.is_err() || !*access.borrow_and_update() {
                    peer.close(2u32.into(), b"revoked");
                    break;
                }
            }
            stream = peer.accept_bi() => {
                let Ok((mut tx, mut rx)) = stream else { break };
                counts.opened.fetch_add(1, Ordering::Relaxed);
                counts.live.fetch_add(1, Ordering::Relaxed);
                let stream = LiveStream(counts.clone());
                let socket = socket.clone();
                streams.spawn(async move {
                    let _stream = stream;
                    let server = tokio::net::UnixStream::connect(socket).await.unwrap();
                    let (mut r, mut w) = server.into_split();
                    tokio::select! {
                        _ = tokio::io::copy(&mut rx, &mut w) => (),
                        _ = tokio::io::copy(&mut r, &mut tx) => (),
                    }
                });
            }
        }
    }
}

fn wait(h: &mut Harness, f: impl Fn(&View) -> bool) {
    for _ in 0..550 {
        h.poll();
        if f(&h.view) {
            return;
        }
        thread::sleep(Duration::from_millis(40));
    }
    panic!("timeout {} {:?}", h.view.status, h.view.error)
}

#[test]
#[ignore = "needs a disposable test relay and a local synthetic Harness"]
fn isolated_iroh_direct_and_prefixed_relay() {
    let tmp = PathBuf::from(std::env::var_os("ASTRA_TEST_PEER").unwrap());
    let home = tmp.join("client");
    assert_eq!(jcode_sdk::user_jcode_home(), home);
    let roots = loopback_roots(&home).unwrap();
    let port: u16 = std::fs::read_to_string(tmp.join("port"))
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    let relay = format!("https://127.0.0.1:{port}/prefix");
    std::fs::create_dir(&home).unwrap();
    for indirect in [false, true] {
        let root = PathBuf::from(std::env::var_os("ASTRA_DISPOSABLE_SERVER").unwrap());
        assert_eq!(
            std::fs::read_to_string(root.join(".allow-astra-ui-test"))
                .unwrap()
                .trim(),
            "synthetic-only"
        );
        let url = if indirect {
            &relay
        } else {
            "https://127.0.0.1:9/"
        };
        std::fs::write(
            home.join("config.toml"),
            format!("[iroh]\nrelay_only = {indirect}\nrelay_urls = [\"{url}\"]\n"),
        )
        .unwrap();
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let endpoint = runtime.block_on(async {
            let builder = Endpoint::builder(presets::Minimal)
                .clear_ip_transports()
                .clear_address_lookup()
                .alpns(vec![IROH_HARNESS_ALPN.to_vec()]);
            let builder = if indirect {
                builder
                    .ca_tls_config(roots.clone())
                    .relay_mode(RelayMode::custom([relay
                        .parse::<iroh::RelayUrl>()
                        .unwrap()]))
            } else {
                builder
                    .bind_addr("127.0.0.1:0")
                    .unwrap()
                    .relay_mode(RelayMode::Disabled)
            };
            let node = builder.bind().await.unwrap();
            if indirect {
                tokio::time::timeout(Duration::from_secs(12), node.online())
                    .await
                    .unwrap();
            }
            node
        });
        let target = if indirect {
            assert!(endpoint.bound_sockets().is_empty());
            endpoint.id().to_string()
        } else {
            let addr = endpoint.bound_sockets()[0];
            assert!(addr.ip().is_loopback());
            iroh_tickets::endpoint::EndpointTicket::new(
                EndpointAddr::new(endpoint.id()).with_ip_addr(addr),
            )
            .to_string()
        };
        let profile = Profile::Iroh {
            target,
            relay_urls: vec![],
        };
        let (allowed, guard) = tokio::sync::watch::channel(false);
        let counts = Arc::new(StreamCounts::default());
        let stats = counts.clone();
        let remote = runtime.spawn(async move {
            let mut n = 0;
            let mut first = None;
            while let Some(incoming) = endpoint.accept().await {
                let Ok(peer) = incoming.await else { continue };
                if let Some(id) = first {
                    assert_eq!(peer.remote_id(), id);
                } else {
                    first = Some(peer.remote_id());
                }
                if !*guard.borrow() {
                    peer.close(1u32.into(), b"not authorized");
                    continue;
                }
                n += 1;
                forward(
                    peer,
                    root.join("runtime/api.sock"),
                    guard.clone(),
                    stats.clone(),
                )
                .await;
                if !*guard.borrow() {
                    break;
                }
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
            n
        });
        let mut h = Harness::default();
        h.connect(profile.clone());
        wait(&mut h, |v| !v.online && v.error.is_some());
        println!("denied, no catalog or session");
        assert!(h.view.catalog.is_empty());
        allowed.send(true).unwrap();
        h.connect(profile.clone());
        wait(&mut h, |v| v.online && !v.catalog.is_empty());
        let id = std::env::var("ASTRA_TEST_SESSION").expect("prepare a disposable stored turn");
        assert!(h.view.catalog.iter().any(|item| item.id == id));
        h.open(&id, false).unwrap();
        wait(&mut h, |v| v.online && !v.rows.is_empty());
        println!("profile recovered, selected catalog entry and loaded real session history");
        let second = profile.dial().unwrap();
        second.ping().unwrap();
        h.client().unwrap().ping().unwrap();
        drop(second);
        h.client().unwrap().ping().unwrap();
        let third = profile.dial().unwrap();
        third.ping().unwrap();
        assert_eq!(counts.opened.load(Ordering::Relaxed), 3);
        allowed.send(false).unwrap();
        wait(&mut h, |v| !v.online);
        assert!(h.view.rows.is_empty() && h.view.catalog.is_empty() && h.client().is_none());
        assert_eq!(runtime.block_on(remote).unwrap(), 1);
        assert!(third.is_closed());
        println!("revoked, all rows cleared");
    }
}
