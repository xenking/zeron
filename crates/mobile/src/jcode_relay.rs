//! Only use routes supplied by the owner. No ambient discovery or n0 fallback.
use iroh::{
    Endpoint, EndpointAddr, EndpointId, RelayMode, RelayUrl,
    dns::{BoxIter, DnsError, DnsResolver, Resolver, TxtRecordData},
    endpoint::{Builder, presets},
};
use iroh_tickets::endpoint::EndpointTicket;
use std::{
    future::Future,
    net::{IpAddr, Ipv4Addr, Ipv6Addr},
    pin::Pin,
};

pub(crate) fn route(
    target: &str,
    relay: &str,
    only: bool,
) -> Result<(Builder, EndpointAddr), &'static str> {
    let target = target.trim();
    let mut addr = target
        .parse::<EndpointId>()
        .map(EndpointAddr::new)
        .or_else(|_| target.parse::<EndpointTicket>().map(EndpointAddr::from))
        .map_err(|_| "Enter a Jcode endpoint ID or Iroh ticket")?;
    // A ticket may have been generated before the relay changed. An explicit
    // URL wins. In direct mode a ticket must include an IP address.
    addr.addrs.retain(|a| !only && a.is_ip());
    let mut builder =
        Endpoint::builder(presets::Minimal).dns_resolver(DnsResolver::custom(SystemDns));
    let relay = relay.trim();
    if relay.is_empty() {
        if addr.addrs.is_empty() {
            return Err(
                "Enter the host's Iroh relay URL or use a direct ticket with Relay only off.",
            );
        }
        builder = builder.relay_mode(RelayMode::Disabled);
    } else {
        let url = relay
            .parse::<RelayUrl>()
            .map_err(|_| "Invalid Iroh relay URL")?;
        if !relay.to_ascii_lowercase().starts_with("https://")
            || relay.contains(['\\', ' ', '\r', '\n', '\t'])
            || url.scheme() != "https"
            || !url.has_host()
            || !url.username().is_empty()
            || url.password().is_some()
            || url.query().is_some()
            || url.fragment().is_some()
            || url.port() == Some(0)
        {
            return Err("Use an HTTPS relay URL without credentials, query or fragment.");
        }
        addr = addr.with_relay_url(url.clone());
        builder = builder.relay_mode(RelayMode::custom([url]));
    }
    if only {
        builder = builder.clear_ip_transports();
    }
    Ok((builder, addr))
}

// Android's getaddrinfo follows the active network, including split DNS for
// VPN names. UniFFI does not install the JNI context required by iroh's DNS
// backend. Don't send private names to its public fallback resolvers.
#[derive(Debug)]
struct SystemDns;
type Lookup<T> = Pin<Box<dyn Future<Output = Result<BoxIter<T>, DnsError>> + Send>>;
fn resolve<T: Send + 'static>(host: String, select: fn(IpAddr) -> Option<T>) -> Lookup<T> {
    Box::pin(async move {
        let ips = tokio::net::lookup_host((host.trim_end_matches('.'), 0))
            .await
            .map_err(|_| n0_error::e!(DnsError::NoResponse))?;
        let values: Vec<_> = ips.filter_map(|s| select(s.ip())).collect();
        Ok(Box::new(values.into_iter()) as BoxIter<T>)
    })
}
impl Resolver for SystemDns {
    fn lookup_ipv4(&self, host: String) -> Lookup<Ipv4Addr> {
        resolve(host, |ip| match ip {
            IpAddr::V4(a) => Some(a),
            _ => None,
        })
    }
    fn lookup_ipv6(&self, host: String) -> Lookup<Ipv6Addr> {
        resolve(host, |ip| match ip {
            IpAddr::V6(a) => Some(a),
            _ => None,
        })
    }
    fn lookup_txt(&self, _: String) -> Lookup<TxtRecordData> {
        Box::pin(async { Err(n0_error::e!(DnsError::NoResponse)) })
    }
    fn clear_cache(&self) {}
    fn reset(&self) -> Box<dyn Resolver> {
        Box::new(Self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_selected_relay_can_route_a_ticket() {
        let id = iroh::SecretKey::generate().public();
        let ticket = EndpointTicket::from(
            EndpointAddr::new(id)
                .with_ip_addr("127.0.0.1:5678".parse().unwrap())
                .with_relay_url("https://old.example/".parse().unwrap()),
        )
        .to_string();
        for only in [false, true] {
            let (_, addr) = route(&ticket, "https://new.example/iroh-relay", only).unwrap();
            assert_eq!(addr.id, id);
            assert_eq!(addr.ip_addrs().count(), usize::from(!only));
            assert_eq!(addr.relay_urls().count(), 1);
            assert_eq!(
                addr.relay_urls()
                    .next()
                    .unwrap()
                    .join("relay")
                    .unwrap()
                    .path(),
                "/iroh-relay/relay"
            );
        }
        let (_, direct) = route(&ticket, "", false).unwrap();
        assert_eq!(direct.ip_addrs().count(), 1);
        assert_eq!(direct.relay_urls().count(), 0);
        assert!(route(&ticket, "", true).is_err());
    }

    #[test]
    fn id_requires_a_secure_explicit_relay() {
        let id = iroh::SecretKey::generate().public().to_string();
        assert!(route(&id, "https://example.org", true).is_ok());
        for url in [
            "",
            "http://host",
            "https://user@host",
            "https://host?x",
            "https://host/#id",
            "https://host:0",
            "not a relay",
        ] {
            assert!(route(&id, url, false).is_err());
        }
        assert!(route("bad id", "https://host", true).is_err());
    }

    #[tokio::test]
    async fn relay_only_binds_no_ip_sockets_or_public_lookup() {
        let id = iroh::SecretKey::generate().public().to_string();
        let (builder, _) = route(&id, "https://127.0.0.1:443", true).unwrap();
        let endpoint = builder.bind().await.unwrap();
        assert!(endpoint.bound_sockets().is_empty());
        assert!(endpoint.address_lookup().unwrap().is_empty());
        endpoint.close().await;
    }

    #[tokio::test]
    async fn os_resolves_relay_hosts_without_discovery() {
        assert!(
            SystemDns
                .lookup_ipv4("localhost.".into())
                .await
                .unwrap()
                .any(|a| a.is_loopback())
        );
        assert!(SystemDns.lookup_txt("localhost".into()).await.is_err());
    }
}
