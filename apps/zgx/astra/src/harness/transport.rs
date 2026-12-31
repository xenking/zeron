use super::*;
use jcode_build_support::runtime_generation as generation;
use sdk::{ConnectOptions, Transport};
use std::io::{self, BufRead, BufReader, Read, Write};

mod local_start;

#[derive(Clone, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Profile {
    /// Only the program's default Mac route may discover a bundle bridge.
    #[serde(skip)]
    ThisMac {
        socket: PathBuf,
    },
    Local {
        socket: PathBuf,
    },
    #[serde(skip)]
    Private {
        socket: PathBuf,
        device: u64,
        inode: u64,
    },
    Ssh {
        alias: String,
    },
    Iroh {
        target: String,
        #[serde(default)]
        relay_urls: Vec<String>,
    },
    Paired {
        origin: String,
        token: String,
        // Derived only by the private Store. Never trust a path from JSON.
        #[serde(skip)]
        revocation: PathBuf,
    },
}

impl Profile {
    pub(crate) fn validate_remote(&self) -> Result {
        match self {
            Self::Ssh { alias } => {
                if validate_host(alias)? != *alias {
                    return Err("Unexpected whitespace in SSH host".into());
                }
            }
            Self::Iroh { target, relay_urls } => {
                RelayPolicy::parse(Network::default(), relay_urls)?.address(target)?;
            }
            _ => return Err("Only SSH and Iroh profiles can be saved here".into()),
        }
        Ok(())
    }

    pub fn local() -> Self {
        Self::ThisMac {
            socket: sdk::api_socket_path(),
        }
    }

    pub fn is_local(&self) -> bool {
        matches!(
            self,
            Self::ThisMac { .. } | Self::Local { .. } | Self::Private { .. }
        )
    }

    #[cfg(test)]
    pub(super) fn dial(&self) -> Result<JcodeClient> {
        self.dial_with_applets(false)
    }

    pub(super) fn can_verify_peer(active: &JcodeClient) -> bool {
        !active.is_closed()
            && (active.local_session_daemon().is_some() || active.openrig_self_host_id().is_some())
    }

    // Always open additional SSH channels through the tab's authenticated
    // connection. Re-resolving the alias could silently change the target.
    fn secondary(&self, active: &JcodeClient) -> Result<JcodeClient> {
        if matches!(self, Self::Ssh { .. }) {
            return active
                .shared_ssh_transport()
                .ok_or("SSH disconnected. Reconnect first.")?
                .connect_companion()
                .map_err(reason);
        }
        self.open_transport(false)
    }

    // A bridge can stay alive across daemon restarts. Check both identities.
    fn matches_host(&self, active: &JcodeClient, peer: &JcodeClient) -> bool {
        !active.is_closed()
            && !peer.is_closed()
            && peer.server == active.server
            && peer.openrig_self_host_id() == active.openrig_self_host_id()
            && peer.local_session_daemon() == active.local_session_daemon()
            && peer.runtime_identity.as_ref().map(|i| &i.git_hash)
                == active.runtime_identity.as_ref().map(|i| &i.git_hash)
            && (!self.is_local() || peer.runtime_identity == active.runtime_identity)
    }

    pub(super) fn session_channel(&self, active: &JcodeClient) -> Result<JcodeClient> {
        let peer = Self::ping(self.secondary(active)?)?;
        // Each new SSH channel runs its own jcode api --stdio process.
        let mut expected = active.runtime_identity.clone();
        if matches!(self, Self::Ssh { .. })
            && let (Some(current), Some(next)) = (&mut expected, &peer.runtime_identity)
        {
            current.pid = next.pid;
        }
        if !self.matches_host(active, &peer) || peer.runtime_identity != expected {
            return Err("The selected server changed. Reconnect first.".into());
        }
        Ok(peer)
    }

    /// Open a separate request channel, without attaching the active session.
    /// The same socket path can name a different server after a restart.
    pub(crate) fn same_host_connection(&self, active: &JcodeClient) -> Result<JcodeClient> {
        if !Self::can_verify_peer(active) {
            return Err("Reconnect to the selected Jcode host.".into());
        }
        let peer = self
            .secondary(active)
            .and_then(Self::ping)
            .map_err(|_| "Could not reach this Jcode host.")?;
        if !self.matches_host(active, &peer) {
            return Err("Jcode connection changed. Reconnect before continuing.".into());
        }
        Ok(peer)
    }

    pub(super) fn dial_with_applets(&self, enabled: bool) -> Result<JcodeClient> {
        Self::ping(self.open_transport(enabled && !matches!(self, Self::Private { .. }))?)
    }

    fn ping(client: JcodeClient) -> Result<JcodeClient> {
        let frame = client.request(ApiRequest::Ping).map_err(reason)?;
        if frame.v != api::API_VERSION_MAJOR {
            return Err(UNSUPPORTED_PROTOCOL.into());
        }
        if !matches!(frame.event, ApiEvent::Pong) {
            return Err("Expected a Harness v1 pong".into());
        }
        Ok(client)
    }

    /// A Desktop state connection must never attach a session. Its first
    /// request after Hello is the requested read, even when using SSH/Iroh.
    pub(crate) fn desktop_snapshot(
        &self,
        active: &JcodeClient,
    ) -> Result<sdk::desktop_state::DesktopStateSnapshot> {
        self.desktop_connection(active)?
            .get("desktop")
            .map_err(|_| "Could not read Desktop tabs from this machine.".into())
    }

    pub(crate) fn desktop_connection(
        &self,
        active: &JcodeClient,
    ) -> Result<sdk::desktop_state::DesktopStateClient> {
        if active.is_closed()
            || matches!(self, Self::Private { .. })
            || !active.supports(api::DESKTOP_STATE_CAPABILITY)
        {
            return Err("This connection cannot restore Desktop tabs.".into());
        }
        let peer = self.secondary(active).map_err(|error| {
            if error == PAIR_REVOKED {
                PAIR_REVOKED
            } else {
                "Could not reach the selected machine."
            }
        })?;
        if !self.matches_host(active, &peer) {
            return Err("Machine identity changed. Reconnect before restoring tabs.".into());
        }
        sdk::desktop_state::DesktopStateClient::new(peer)
            .map_err(|_| "Could not access tabs on this machine.".into())
    }

    fn open_transport(&self, supports_applets: bool) -> Result<JcodeClient> {
        let mut options = ConnectOptions {
            client_name: format!("astra-zgx/{}", env!("CARGO_PKG_VERSION")),
            ensure_runtime: false,
            supports_user_response: supports_applets,
            supports_inline_html: supports_applets,
            supports_applets,
            request_timeout: Some(Duration::from_secs(15)),
            ..ConnectOptions::default()
        };
        let client = match self {
            Self::ThisMac { socket } | Self::Local { socket } => {
                let bundle = if matches!(self, Self::ThisMac { .. }) && can_discover(socket) {
                    Some(local_start::endpoint(socket)?)
                } else {
                    None
                };
                let socket = bundle.as_ref().map_or(socket, |endpoint| &endpoint.socket);
                let identity = owned_socket(socket)?;
                if let Some(endpoint) = &bundle {
                    if endpoint.owner.is_some_and(|(_, inode)| inode != identity) {
                        return Err("Local bridge socket changed.".into());
                    }
                    // SDK verifies the OS peer PID, required capabilities and bridge identity.
                    sdk::bundle_bridge::verify_bundle_bridge(
                        socket,
                        &endpoint.target,
                        Duration::from_secs(2),
                    )
                    .map_err(|_| "Could not verify the Jcode API bridge.")?;
                    if owned_socket(socket)? != identity {
                        return Err("Harness socket changed".into());
                    }
                }
                options.socket_path = Some(socket.clone());
                let stream = sdk::UnixTransport::connect(socket).map_err(reason)?;
                let peer = stream.local_socket().and_then(generation::socket_peer_pid);
                if let Some((pid, _)) = bundle.as_ref().and_then(|endpoint| endpoint.owner)
                    && peer != Some(pid)
                {
                    return Err("Local bridge process changed.".into());
                }
                let c = JcodeClient::connect_with(Box::new(Versioned(stream)), options)
                    .map_err(reason)?;
                if owned_socket(socket)? != identity {
                    return Err("Harness socket changed".into());
                }
                if let Some(endpoint) = &bundle {
                    // The SDK probe uses its own connection. Validate the actual Hello too.
                    if !matches!(
                        generation::assess_serving_target(&endpoint.target, c.runtime_identity.as_ref()),
                        generation::GenerationVerdict::Ready(id) if peer.is_none_or(|pid| id.pid == pid)
                    ) || !sdk::bundle_bridge::BUNDLE_BRIDGE_CAPABILITIES
                        .iter()
                        .all(|capability| c.supports(capability))
                    {
                        return Err("Jcode Desktop bridge identity or capabilities changed".into());
                    }
                }
                Ok(c)
            }
            Self::Private {
                socket,
                device,
                inode,
            } => {
                let identity = (*device, *inode);
                if owned_socket(socket)? != identity {
                    return Err("Native socket changed".into());
                }
                let c = JcodeClient::connect_to_daemon(socket, options).map_err(reason)?;
                if owned_socket(socket)? != identity {
                    return Err("Native socket changed".into());
                }
                Ok(c)
            }
            Self::Ssh { alias } => {
                self.validate_remote()?;
                // The SDK opens the remote Harness stdio bridge over system SSH.
                // No local runtime, password prompts, installation or host-key enrollment.
                sdk::SharedSshTransport::connect_primary(sdk::SshConnectOptions {
                    owner_workspaces: true,
                    client_name: options.client_name,
                    supports_user_response: options.supports_user_response,
                    supports_inline_html: options.supports_inline_html,
                    supports_applets,
                    request_timeout: options.request_timeout,
                    connect_timeout: Duration::from_secs(15),
                    ..sdk::SshConnectOptions::new(alias)
                })
            }
            Self::Iroh { target, relay_urls } => {
                options.socket_path = Some(PathBuf::new());
                let home = sdk::user_jcode_home();
                let policy = RelayPolicy::read(&home.join("config.toml"), relay_urls)?;
                let connection = policy.connect(target, &home)?;
                let stream = sdk::IrohTransport::open(connection).map_err(reason)?;
                JcodeClient::connect_with(Box::new(Versioned(stream)), options)
            }
            Self::Paired { origin, token, revocation } => {
                let debug = std::env::var("ASTRA_DEBUG_LOOPBACK").as_deref() == Ok("1");
                if !paired_origin(origin, debug) || token.trim().is_empty() {
                    return Err("Expected a paired HTTPS origin and its credential".into());
                }
                // All handshakes, including one-shot requests, share this
                // check. Release the lock before using the established client.
                let (mut marker, revoked) = crate::profile::lock_pairing(revocation)
                    .map_err(|_| "Cannot verify the device pairing. Check profile permissions.")?;
                if revoked {
                    return Err(PAIR_REVOKED.into());
                }
                let result = JcodeClient::connect_paired_harness(origin, token, options);
                if let Err(error) = &result
                    && matches!(error.kind, sdk::ErrorKind::Paired(sdk::PairedFailure::Revoked))
                {
                    marker.write_all(b"1").and_then(|_| marker.sync_all())
                        .map_err(|_| "Access revoked. Could not save this status. Replace the pairing before reconnecting.")?;
                }
                result
            }
        }
        .map_err(reason)?;
        Ok(client)
    }
}

// From jcode-desktop-harness 33acbbb2, remote_targets.rs.
// Copyright (c) 2026 Jeremy Huang, MIT (vendor/jcode-desktop-openrig/LICENSE).
/// Validate a single SSH destination, not an SSH command or URL.
///
/// Surrounding spaces are trimmed. Control characters, non-ASCII characters,
/// options, whitespace within the target, and shell metacharacters are rejected.
/// Supports aliases, DNS names, IPv4, IPv6 (including brackets and scope IDs),
/// and an optional `user@` prefix. Returned spelling and case are preserved.
fn validate_host(value: &str) -> Result<String> {
    if value.chars().any(char::is_control) {
        return Err("SSH host must not contain control characters".into());
    }
    let value = value.trim();
    if value.is_empty() {
        return Err("Enter an SSH host or alias".into());
    }
    if value.len() > 1024 || !value.is_ascii() || value.bytes().any(|c| c.is_ascii_whitespace()) {
        return Err("SSH host must be a single ASCII destination".into());
    }
    let host = if let Some((user, host)) = value.split_once('@') {
        if !safe_name(user) || host.contains('@') {
            return Err("Invalid SSH username".into());
        }
        host
    } else {
        value
    };
    if host.contains(':') || host.starts_with('[') {
        let address = if host.starts_with('[') {
            host.strip_prefix('[')
                .and_then(|h| h.strip_suffix(']'))
                .ok_or_else(|| "Invalid bracketed IPv6 address".to_string())?
        } else {
            host
        };
        let ip = if let Some((ip, scope)) = address.split_once('%') {
            if !safe_name(scope) {
                return Err("Invalid IPv6 scope ID".into());
            }
            ip
        } else {
            address
        };
        if ip.parse::<std::net::Ipv6Addr>().is_err() {
            return Err("Invalid IPv6 address".into());
        }
    } else if !safe_name(host) {
        return Err(
            "Use an SSH alias, hostname, or IP address, without options or shell characters".into(),
        );
    }
    Ok(value.into())
}

fn safe_name(value: &str) -> bool {
    !value.is_empty()
        && !value.starts_with('-')
        && value
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
}

fn paired_origin(origin: &str, debug: bool) -> bool {
    let Ok(parsed) = url::Url::parse(origin) else {
        return false;
    };
    let loopback = match parsed.host() {
        Some(url::Host::Ipv4(addr)) => addr.is_loopback(),
        Some(url::Host::Ipv6(addr)) => addr.is_loopback(),
        _ => false,
    };
    parsed.host().is_some()
        && parsed.username().is_empty()
        && parsed.password().is_none()
        && parsed.query().is_none()
        && parsed.fragment().is_none()
        && parsed.path() == "/"
        && (parsed.scheme() == "https" || (debug && parsed.scheme() == "http" && loopback))
}

fn default_route(socket: &Path) -> bool {
    #[cfg(test)]
    if local_start::fixture_route(socket) {
        return true;
    }
    cfg!(target_os = "macos")
        && socket == sdk::api_socket_path()
        && [
            "JCODE_HOME",
            "JCODE_API_SOCKET",
            "JCODE_SOCKET",
            "JCODE_RUNTIME_DIR",
            "XDG_RUNTIME_DIR",
        ]
        .iter()
        .all(|key| std::env::var_os(key).is_none())
}

fn can_discover(socket: &Path) -> bool {
    // Never bypass a stale socket, a dangling symlink or a permission failure.
    default_route(socket) && local_start::missing(socket)
}

pub(crate) const SDK_REVISION: &str = "d39f9b35abb5b10903096e9fa41469406d7d37d2";
const BUNDLE_081: &str = "6780266a4450b95a8d0620dd5127005662460425";
const BUNDLE_080: &str = "a5b18b39d09d0f78476257462837d23091e8395d";
const BUNDLE_075: &str = "cd555c0c089eacd5fac80b7bc21821fe98412150";
const BUNDLE_074: &str = "3227174fa150bbedc6533988b0b3926a3af5ccee";
const BUNDLE_073: &str = "0d3dd9499e3a1b3fb4adc9bcc37e1cb31f4169fc";
const BUNDLE_072: &str = "afa5f7eba24842544d9e2c4dc6f5dbff34ec4be2";
const BUNDLE_061: &str = "5dbd6da36bf4ca3e3449ced9a0a3e810a24b7f65";
const BUNDLE_050: &str = "92b23c83b0ca637c6d556f76c9341bf808218b78";
const BUNDLE_042: &str = "c839a0e6183a184eed8d0fe4c7481f1c72220aa5";
const PREVIOUS_BUNDLE: &str = "e8f1d4c4436a2ee5a9d5822a08016c7c74eba261";
fn bundle_revisions() -> impl Iterator<Item = &'static str> {
    // Packaged companions stamp the whole commit. Git may lengthen a dev
    // build's short ID as the repository grows (9 and 10 are both in use).
    [
        SDK_REVISION,
        BUNDLE_081,
        BUNDLE_080,
        BUNDLE_075,
        BUNDLE_074,
        BUNDLE_073,
        BUNDLE_072,
        BUNDLE_061,
        BUNDLE_050,
        BUNDLE_042,
        PREVIOUS_BUNDLE,
    ]
    .into_iter()
    .flat_map(|rev| [rev, &rev[..10], &rev[..9]])
}

fn bundle_endpoint(
    base: &Path,
    companion: &Path,
) -> Result<(PathBuf, generation::ImmutableTarget)> {
    // Keep this revision aligned with jcode-sdk. Pin by file identity without
    // executing another app, searching PATH or enumerating local sockets.
    let mut target = generation::pin_path(companion)
        .map_err(|_| "No local Harness socket or installed Jcode Desktop companion")?;
    if target.binary_path != companion {
        return Err("Unexpected Jcode Desktop companion path".into());
    }
    // A hardened bundle stamps the full revision; a normal dev build uses
    // its short form. A previous Zeron client can still have its bridge up.
    // Only try the next known name when the first path does not exist. Never
    // bypass a stale, untrusted or unverifiable endpoint. open_transport checks
    // the file, the peer process and Hello against the selected exact target.
    for hash in bundle_revisions() {
        target.git_hash = Some(hash.into());
        let socket = sdk::bundle_bridge::bundle_bridge_socket(base, &target);
        match socket.symlink_metadata() {
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            _ => return Ok((socket, target)),
        }
    }
    target.git_hash = Some(SDK_REVISION.into());
    let socket = sdk::bundle_bridge::bundle_bridge_socket(base, &target);
    Ok((socket, target))
}

// The pinned SDK negotiates v1 but drops hello_ok.version from its public result.
struct Versioned<T>(T);

impl<T: Transport> Transport for Versioned<T> {
    #[cfg(unix)]
    fn local_socket(&self) -> Option<&std::os::unix::net::UnixStream> {
        self.0.local_socket()
    }

    fn shutdown_handle(&self) -> Option<Arc<dyn Fn() + Send + Sync>> {
        self.0.shutdown_handle()
    }

    fn split(self: Box<Self>) -> sdk::Result<(Box<dyn BufRead + Send>, Box<dyn Write + Send>)> {
        let (reader, writer) = Box::new(self.0).split()?;
        Ok((
            Box::new(BufReader::new(HelloReader {
                reader,
                first: None,
            })),
            writer,
        ))
    }
}

struct HelloReader<R> {
    reader: R,
    first: Option<io::Cursor<Vec<u8>>>,
}

impl<R: BufRead> Read for HelloReader<R> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if self.first.is_none() {
            let mut line = Vec::new();
            self.reader
                .by_ref()
                .take(1024 * 1024)
                .read_until(b'\n', &mut line)?;
            let hello: api::ServerFrame = serde_json::from_slice(&line)?;
            if hello.v != api::API_VERSION_MAJOR
                || matches!(&hello.event, ApiEvent::HelloOk { version, .. } if *version != api::API_VERSION_MAJOR)
            {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    UNSUPPORTED_PROTOCOL,
                ));
            }
            if !line.ends_with(b"\n")
                || !matches!(
                    hello.event,
                    ApiEvent::HelloOk { .. } | ApiEvent::Error { .. }
                )
            {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "Incompatible Harness hello",
                ));
            }
            self.first = Some(io::Cursor::new(line));
        }
        if let Some(first) = &mut self.first {
            let count = first.read(out)?;
            if count > 0 {
                return Ok(count);
            }
        }
        self.reader.read(out)
    }
}

fn owned_socket(path: &Path) -> Result<(u64, u64)> {
    use std::os::unix::fs::{FileTypeExt, MetadataExt};
    if !path.is_absolute() {
        return Err("An absolute Harness socket is required".into());
    }
    let meta =
        std::fs::symlink_metadata(path).map_err(|e| format!("Harness socket unavailable: {e}"))?;
    if !meta.file_type().is_socket() || meta.uid() != rustix::process::geteuid().as_raw() {
        return Err("Expected an owned Harness socket".into());
    }
    Ok((meta.dev(), meta.ino()))
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Settings {
    iroh: Network,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Network {
    relay_urls: Vec<String>,
    relay_only: bool,
}

#[derive(PartialEq)]
struct RelayPolicy {
    relays: Vec<iroh::RelayUrl>,
    relay_only: bool,
}

impl RelayPolicy {
    fn read(path: &Path, overrides: &[String]) -> Result<Self> {
        let settings: Settings = match std::fs::read_to_string(path) {
            Ok(text) => toml::from_str(&text)
                .map_err(|_| "Invalid Jcode config.toml. Check the Iroh settings.")?,
            Err(e) if e.kind() == io::ErrorKind::NotFound => Settings::default(),
            Err(_) => return Err("Cannot read Jcode relay policy".into()),
        };
        Self::parse(settings.iroh, overrides)
    }

    fn parse(config: Network, overrides: &[String]) -> Result<Self> {
        let urls = if overrides.is_empty() {
            &config.relay_urls
        } else {
            overrides
        };
        let mut relays = Vec::new();
        for raw in urls {
            let url = url::Url::parse(raw).map_err(|_| "Invalid Iroh relay URL")?;
            if url.scheme() != "https"
                || !url.has_host()
                || !url.username().is_empty()
                || url.password().is_some()
                || url.fragment().is_some()
                || url.query().is_some()
            {
                return Err(
                    "Iroh relays must be HTTPS URLs without credentials, queries or fragments"
                        .into(),
                );
            }
            let relay = url
                .as_str()
                .parse::<iroh::RelayUrl>()
                .map_err(|_| "Invalid Iroh relay URL")?;
            if relays.contains(&relay) {
                return Err("Duplicate Iroh relay URL".into());
            }
            relays.push(relay);
        }
        Ok(Self {
            relays,
            relay_only: config.relay_only,
        })
    }

    fn address(&self, target: &str) -> Result<iroh::EndpointAddr> {
        use iroh::{EndpointAddr, EndpointId};
        use iroh_tickets::endpoint::EndpointTicket;
        let mut address = target
            .parse::<EndpointId>()
            .map(EndpointAddr::new)
            .or_else(|_| target.parse::<EndpointTicket>().map(EndpointAddr::from))
            .map_err(|_| "Enter a Jcode endpoint ID or ticket")?;
        if self.relay_only {
            address.addrs.retain(|a| !a.is_ip());
        }
        if !self.relays.is_empty() {
            address.addrs.retain(|a| !a.is_relay());
            for url in &self.relays {
                address = address.with_relay_url(url.clone());
            }
        }
        Ok(address)
    }

    fn connect(self, target: &str, home: &Path) -> Result<sdk::IrohConnection> {
        let address = self.address(target)?;
        self.endpoint(home)?.dial(address).map_err(reason)
    }

    fn endpoint(self, home: &Path) -> Result<Arc<sdk::IrohEndpoint>> {
        use iroh::{Endpoint, RelayMode, endpoint::presets};
        // A relay routes an identity to its latest connection. Binding a
        // fresh endpoint per tab would strand the older tabs on that relay.
        struct Bound {
            home: PathBuf,
            id: iroh::EndpointId,
            policy: RelayPolicy,
            endpoint: std::sync::Weak<sdk::IrohEndpoint>,
        }
        static ACTIVE: std::sync::Mutex<Vec<Bound>> = std::sync::Mutex::new(Vec::new());
        let identity = sdk::IrohIdentity::load_or_create(home)
            .map_err(|_| "Check the Jcode Iroh identity and file permissions")?;
        let id = identity.endpoint_id();
        let mut active = ACTIVE.lock().map_err(|_| "Iroh endpoint unavailable")?;
        active.retain(|entry| entry.endpoint.strong_count() > 0);
        if let Some(entry) = active
            .iter()
            .find(|e| e.id == id && e.home == home && e.policy == self)
            && let Some(endpoint) = entry.endpoint.upgrade()
        {
            return Ok(endpoint);
        }
        // A private relay list must not publish the local endpoint to public discovery.
        let mut builder = if self.relays.is_empty() {
            Endpoint::builder(presets::N0)
        } else {
            Endpoint::builder(presets::Minimal).relay_mode(RelayMode::custom(self.relays.clone()))
        };
        if self.relay_only {
            builder = builder.clear_ip_transports();
        }
        #[cfg(test)]
        if let Some(roots) = super::peer_tests::loopback_roots(home) {
            builder = builder.ca_tls_config(roots);
        }
        let endpoint = sdk::IrohEndpoint::bind(builder.secret_key(identity.into_secret_key()))
            .map_err(reason)?;
        active.push(Bound {
            home: home.to_owned(),
            id,
            policy: self,
            endpoint: Arc::downgrade(&endpoint),
        });
        Ok(endpoint)
    }
}

#[cfg(test)]
mod policy_tests {
    use super::*;
    use iroh_tickets::endpoint::EndpointTicket;

    #[test]
    fn save_in_connections_never_submits_a_connect_action_on_blur() {
        use super::super::decisions::tests::native::{publish, window};
        window(|app, state, trace| {
            state["machine_list"] = json!([
                {"key":"local","name":"This Mac","current":true,"default":true,"saved":false},
                {"key":"second","name":"Other machine","current":false,"default":false,"saved":true}
            ]);
            publish(app, state);
            app.click(r#"role:button "Choose host""#);
            app.frames(30);
            app.click("#ssh-settings");
            app.frames(20);
            app.type_text("#ssh-alias", "user@host.invalid");
            app.frames(8);
            app.click(r#"role:button "Save profile""#);
            app.frames(12);
            app.click("#ssh-settings");
            app.click("#machine-default");
            app.frames(18);
            app.click(r#"role:button "Set default""#);
            app.frames(10);
            assert_eq!(app.error(), None);
            let trace = trace.borrow();
            let saves: Vec<_> = trace.iter().filter(|r| r["op"] == "ssh").collect();
            assert_eq!(saves.len(), 1);
            assert_eq!(
                saves[0]["arg"],
                json!({"alias":"user@host.invalid","save":true})
            );
            assert!(
                trace
                    .iter()
                    .any(|r| r["op"] == "default_host" && r["arg"]["key"] == "second")
            );
            assert!(
                !trace
                    .iter()
                    .any(|r| r["op"] == "host" || r["op"] == "connect")
            );
        });
    }

    #[test]
    fn ssh_rejects_options_commands_and_ambiguous_targets_before_dial() {
        for alias in ["dev", "user@build-dev", "user@[::1]", "fe80::1%en0"] {
            let profile = Profile::Ssh {
                alias: alias.into(),
            };
            assert!(!profile.is_local());
            profile.validate_remote().unwrap();
        }
        for alias in [
            "-Fconfig",
            "dev -A",
            "-E@dev",
            "dev\n",
            "a@b@c",
            "host:22",
            "ssh://dev",
            "iroh:invalid",
            "host;echo",
            "$(hostname)",
        ] {
            assert!(
                Profile::Ssh {
                    alias: alias.into()
                }
                .validate_remote()
                .is_err()
            );
        }
    }

    #[test]
    fn ssh_diagnostics_explain_the_failure_without_showing_stderr() {
        use sdk::{Error, ErrorKind};
        for (detail, expected) in [
            ("REMOTE HOST IDENTIFICATION HAS CHANGED!", "host key"),
            ("Host key verification failed.", "host key"),
            ("Permission denied (publickey).", "authentication"),
            ("exec request failed on channel 0", "remote Jcode"),
            ("jcode: command not found", "remote Jcode"),
            ("unknown diagnostic", "SSH connection"),
        ] {
            let message = format!(
                "SSH harness connection closed (exit status: 255). SSH stderr: private-data\n{detail}"
            );
            let text = reason(Error::new(ErrorKind::Disconnected, message));
            assert!(text.contains(expected), "{text}");
            assert!(!text.contains("private-data"));
        }
        let local = Error::new(ErrorKind::Disconnected, "Local fixture closed");
        assert_eq!(reason(local.clone()), local.to_string());
    }

    #[test]
    fn ssh_uses_system_alias_and_verified_noninteractive_sdk_bridge() {
        use std::{env, fs, os::unix::fs::PermissionsExt};
        const STUB: &str = r#"#!/usr/bin/python3
import json, os, socket, sys
assert 'StrictHostKeyChecking=yes' in sys.argv and 'BatchMode=yes' in sys.argv
assert 'ForwardAgent=no' in sys.argv and 'PermitLocalCommand=no' in sys.argv
control = sys.argv[sys.argv.index('-S') + 1]
assert 'SessionType=default' in sys.argv and 'ControlPersist=no' in sys.argv
assert 'StdinNull=no' in sys.argv and 'ForkAfterAuthentication=no' in sys.argv
if 'ControlMaster=yes' in sys.argv:
    if sys.argv[-2] == 'missing.invalid':
        sys.exit(1)
    listener = socket.socket(socket.AF_UNIX)
    listener.bind(control)
    listener.listen()
else:
    assert 'ControlMaster=no' in sys.argv and 'ProxyCommand=/bin/false' in sys.argv
    assert 'ProxyJump=none' in sys.argv
    with socket.socket(socket.AF_UNIX) as channel:
        channel.connect(control)
assert '-F' not in sys.argv and sys.argv[-3] == '--'
assert 'export JCODE_HARNESS_OWNER_STDIO=1;' in sys.argv[-1]
assert sys.argv[-1].endswith(' --no-update api --stdio')
assert sys.argv[-2] == 'user@build-dev'
with open(os.path.join(os.environ['HOME'], 'channels'), 'a') as f:
    print(control, file=f)
for line in sys.stdin:
    req = json.loads(line)
    if req['req'] == 'hello':
        with open(os.path.join(os.environ['HOME'], 'capabilities'), 'a') as f:
            print(*(int(req.get(k,False)) for k in ('supports_user_response','supports_applets','supports_inline_html')), file=f)
        identity = dict(pid=os.getpid(), binary_path='/test/jcode', git_hash='abcdef', generation=1)
        reply = dict(ev='hello_ok',version=1,server='synthetic',capabilities=['sessions'],
                     runtime_identity=identity)
    elif req['req'] == 'list_sessions':
        reply = dict(ev='sessions',sessions=[dict(session_id='lab', title='Lab', status='idle')],workers={})
    elif req['req'] == 'attach_session':
        reply = dict(ev='attached',session=dict(session_id='lab', title='Lab', status='idle'),pending_ask_ids=[])
    elif req['req'] in ('rename_session','detach_session'):
        assert req['session_id'] == 'lab'
        with open(os.path.join(os.environ['HOME'], 'operations'), 'a') as f:
            print(req['req'], file=f)
        reply = dict(ev='ok')
    else:
        assert req['req'] == 'ping'
        reply = dict(ev='pong')
    print(json.dumps(dict(reply, v=1,reply_to=req['id'])),flush=True)
"#;
        const KEY: &str = "ASTRA_SYNTHETIC_SSH";
        if let Some(path) = env::var_os(KEY) {
            assert_eq!(env::var_os("PATH").as_ref(), Some(&path));
            assert_eq!(
                fs::read_to_string(Path::new(&path).join("ssh")).unwrap(),
                STUB
            );
            let profile = Profile::Ssh {
                alias: "user@build-dev".into(),
            };
            let active = profile.dial_with_applets(true).unwrap();
            assert_eq!(active.server, "synthetic");
            let mut worker = Worker::new(active, 1, Arc::new(AtomicU64::new(1)), false, false);
            worker.catalog().unwrap();
            worker
                .command(Command::Rename {
                    profile,
                    id: "lab".into(),
                    title: "Updated".into(),
                })
                .unwrap();
            assert_eq!(
                fs::read_to_string(Path::new(&path).join("operations")).unwrap(),
                "rename_session\ndetach_session\n"
            );
            let channels = fs::read_to_string(Path::new(&path).join("channels")).unwrap();
            let paths = channels.lines().collect::<Vec<_>>();
            assert_eq!(paths.len(), 2);
            assert_eq!(paths[0], paths[1]);
            assert_eq!(
                fs::read_to_string(Path::new(&path).join("capabilities")).unwrap(),
                "1 1 1\n0 0 0\n"
            );
            assert!(
                Profile::Ssh {
                    alias: "missing.invalid".into()
                }
                .dial()
                .is_err()
            );
            return;
        }
        // Limit PATH to the synthetic peer in a fresh process, never in parallel tests.
        let temp = tempfile::tempdir().unwrap();
        let peer = temp.path().join("ssh");
        fs::write(&peer, STUB).unwrap();
        fs::set_permissions(&peer, fs::Permissions::from_mode(0o700)).unwrap();
        let output = std::process::Command::new(env::current_exe().unwrap())
            .args(["--exact", thread::current().name().unwrap()])
            .env_clear()
            .env("HOME", temp.path())
            .env("PATH", temp.path())
            .env(KEY, temp.path())
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&output.stdout);
        assert!(
            output.status.success() && text.contains("1 passed"),
            "{text}"
        );
    }

    #[test]
    fn automatic_route_is_internal_and_never_follows_a_custom_endpoint() {
        let explicit = json!({"kind":"local", "socket":"/private/tmp/explicit-astra.sock"});
        let profile = serde_json::from_value::<Profile>(explicit).unwrap();
        assert!(matches!(profile, Profile::Local { .. }));
        assert!(
            serde_json::from_value::<Profile>(json!({
                "kind":"this_mac", "socket":"/private/tmp/explicit-astra.sock"
            }))
            .is_err()
        );
        assert!(!can_discover(Path::new("relative.sock")));
        assert!(Profile::local().is_local());
    }

    #[test]
    fn pairing_is_restricted_before_any_credential_leaves_the_client() {
        for origin in ["http://127.0.0.1:1234", "http://[::1]:8080"] {
            assert!(!paired_origin(origin, false));
            assert!(paired_origin(origin, true));
        }
        for origin in [
            "http://100.64.0.1",
            "http://10.0.0.1",
            "http://localhost",
            "http://127.0.0.1@host.example",
            "https://example.invalid/path",
            "https://peer.example?x=1",
        ] {
            assert!(!paired_origin(origin, true));
        }
        assert!(paired_origin("https://peer.example", false));
    }

    #[test]
    #[ignore = "explicitly selected, already-running Mac bridge only"]
    fn local_hello_and_ping_without_catalog() {
        assert_eq!(std::env::var("ASTRA_VERIFY_HELLO").as_deref(), Ok("1"));
        let client = Profile::local().dial().unwrap();
        assert!(client.supports("sessions"));
        assert!(
            client
                .runtime_identity
                .as_ref()
                .is_some_and(|r| bundle_revisions().any(|hash| hash == r.git_hash))
        );
    }

    #[test]
    fn previous_bundle_is_used_only_when_the_new_endpoint_is_absent() {
        use std::os::unix::{fs::symlink, net::UnixListener};
        let temp = tempfile::tempdir().unwrap();
        let base = temp.path().join("api.sock");
        let executable = std::env::current_exe().unwrap().canonicalize().unwrap();
        let (current, mut old) = bundle_endpoint(&base, &executable).unwrap();
        old.git_hash = Some(PREVIOUS_BUNDLE.to_owned());
        let previous = sdk::bundle_bridge::bundle_bridge_socket(&base, &old);
        let _listener = UnixListener::bind(&previous).unwrap();
        let (endpoint, identity) = bundle_endpoint(&base, &executable).unwrap();
        assert_eq!(endpoint, previous);
        assert_eq!(identity.git_hash.as_deref(), Some(PREVIOUS_BUNDLE));
        old.git_hash = Some(BUNDLE_042.to_owned());
        let recent = sdk::bundle_bridge::bundle_bridge_socket(&base, &old);
        let _recent_listener = UnixListener::bind(&recent).unwrap();
        let (endpoint, identity) = bundle_endpoint(&base, &executable).unwrap();
        assert_eq!(endpoint, recent);
        assert_eq!(identity.git_hash.as_deref(), Some(BUNDLE_042));
        for hash in [
            &BUNDLE_075[..9],
            BUNDLE_075,
            &BUNDLE_080[..9],
            BUNDLE_080,
            &SDK_REVISION[..9],
            &SDK_REVISION[..10],
        ] {
            old.git_hash = Some(hash.to_owned());
            let path = sdk::bundle_bridge::bundle_bridge_socket(&base, &old);
            let _current = UnixListener::bind(&path).unwrap();
            let (endpoint, identity) = bundle_endpoint(&base, &executable).unwrap();
            assert_eq!(endpoint, path);
            assert_eq!(identity.git_hash.as_deref(), Some(hash));
        }
        symlink(temp.path().join("missing"), &current).unwrap();
        let (invalid, _) = bundle_endpoint(&base, &executable).unwrap();
        assert_eq!(invalid, current);
        assert!(owned_socket(&invalid).is_err());
    }

    #[test]
    fn bundle_discovery_is_scoped_to_the_pinned_image() {
        let executable = std::env::current_exe().unwrap().canonicalize().unwrap();
        let base = Path::new("/private/tmp/example/jcode-api.sock");
        let (path, mut target) = bundle_endpoint(base, &executable).unwrap();
        assert_eq!(path.parent(), base.parent());
        assert_ne!(path, base);
        assert_eq!(
            path,
            sdk::bundle_bridge::bundle_bridge_socket(base, &target)
        );
        target.git_hash = Some("0000000".into());
        assert_ne!(
            path,
            sdk::bundle_bridge::bundle_bridge_socket(base, &target)
        );
        assert!(bundle_endpoint(base, Path::new("missing/companion")).is_err());
    }

    #[test]
    fn policy_honors_relay_only_and_ignores_foreign_ticket_hints() {
        let id = iroh::SecretKey::generate().public();
        let address = iroh::EndpointAddr::new(id)
            .with_ip_addr("127.0.0.1:4242".parse().unwrap())
            .with_relay_url("https://foreign.example/".parse().unwrap());
        let ticket = EndpointTicket::new(address).to_string();
        let config: Settings = toml::from_str(
            "[iroh]\nrelay_only = true\nrelay_urls = [\"https://relay.example/prefix\"]",
        )
        .unwrap();
        let policy = RelayPolicy::parse(config.iroh, &[]).unwrap();
        let selected = policy.address(&ticket).unwrap();
        assert_eq!(selected.id, id);
        assert_eq!(selected.ip_addrs().count(), 0);
        assert_eq!(selected.relay_urls().count(), 1);
        assert_eq!(
            selected.relay_urls().next().unwrap().as_str(),
            "https://relay.example/prefix/"
        );
        assert_eq!(selected, policy.address(&id.to_string()).unwrap());
    }

    #[test]
    fn invalid_configuration_never_falls_back_to_public_relays() {
        for urls in [
            vec!["http://example.invalid"],
            vec!["https://peer.example", "https://peer.example/"],
            vec!["https://test@peer.example/"],
        ] {
            let urls: Vec<_> = urls.iter().map(|s| s.to_string()).collect();
            assert!(RelayPolicy::parse(Network::default(), &urls).is_err());
        }
        let settings: Settings = toml::from_str("").unwrap();
        assert!(
            RelayPolicy::parse(settings.iroh, &[])
                .unwrap()
                .relays
                .is_empty()
        );
    }
}
