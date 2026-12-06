//! Which network addresses a station fetch may connect to. The catalog URL is root's choice,
//! but redirects and remote playlist entries come from the upstream server, and the browser
//! relay returns what they fetch. `StationHttp` owns the HTTP agent; this module owns the
//! address policy and the resolver that enforces it after DNS resolution.

use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

use ureq::config::Config;
use ureq::http::Uri;
use ureq::unversioned::resolver::{DefaultResolver, ResolvedSocketAddrs, Resolver};
use ureq::unversioned::transport::NextTimeout;

/// Where a station's requests may connect, fixed by the catalog URL root configured.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Reach {
    /// Public addresses only, for every hop: redirects and playlist entries included.
    Public,
    /// Root named a station on this host or the local network, so its hops may stay there.
    Local,
}

impl Reach {
    /// The reach of a station whose catalog URL is `url`. Only the URL's own spelling counts:
    /// a public name that resolves to a private address is still `Public`, because the
    /// upstream's DNS, not root, chose that address.
    pub(crate) fn of_station(url: &str) -> Self {
        let Ok(url) = url::Url::parse(url) else {
            return Self::Public;
        };
        let local = match url.host() {
            Some(url::Host::Ipv4(ip)) => !is_public(IpAddr::V4(ip)),
            Some(url::Host::Ipv6(ip)) => !is_public(IpAddr::V6(ip)),
            Some(url::Host::Domain(name)) => is_local_name(name),
            None => false,
        };
        if local { Self::Local } else { Self::Public }
    }
}

/// Names that only a local resolver answers: `localhost`, single-label names (LAN and
/// MagicDNS short names), and the special-use local suffixes.
fn is_local_name(name: &str) -> bool {
    let name = name.trim_end_matches('.').to_ascii_lowercase();
    !name.contains('.')
        || [".localhost", ".local", ".lan", ".home.arpa", ".internal"]
            .iter()
            .any(|suffix| name.ends_with(suffix))
}

/// Whether `ip` is a globally routable unicast address. Loopback, unspecified, private,
/// shared (CGNAT and tailnets), link-local, unique-local, local-use NAT64, benchmarking,
/// protocol-assignment, multicast and reserved ranges are not, and IPv4 embedded in IPv6
/// (mapped, compatible, translated, NAT64, 6to4) is judged as IPv4.
pub(crate) fn is_public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => is_public_v4(ip),
        IpAddr::V6(ip) => is_public_v6(ip),
    }
}

fn is_public_v4(ip: Ipv4Addr) -> bool {
    let [a, b, c, d] = ip.octets();
    let shared = a == 100 && (64..128).contains(&b);
    let this_network = a == 0;
    let reserved = a >= 240;
    // IETF protocol assignments, except the two globally routable anycast addresses.
    let protocol = a == 192 && b == 0 && c == 0 && d != 9 && d != 10;
    let benchmarking = a == 198 && (b & 0xfe) == 18;
    !(this_network
        || reserved
        || shared
        || protocol
        || benchmarking
        || ip.is_loopback()
        || ip.is_private()
        || ip.is_link_local()
        || ip.is_multicast()
        || ip.is_broadcast())
}

fn is_public_v6(ip: Ipv6Addr) -> bool {
    if let Some(v4) = embedded_v4(ip) {
        return is_public_v4(v4);
    }
    let segments = ip.segments();
    let first = segments[0];
    // RFC 8215 local-use NAT64 embeds IPv4 at a prefix-dependent position.
    let local_nat64 = segments[..3] == [0x64, 0xff9b, 1];
    let unique_local = first & 0xfe00 == 0xfc00;
    let link_local = first & 0xffc0 == 0xfe80;
    let site_local = first & 0xffc0 == 0xfec0;
    !(ip.is_unspecified()
        || ip.is_loopback()
        || ip.is_multicast()
        || local_nat64
        || unique_local
        || link_local
        || site_local)
}

/// The IPv4 address a socket to `ip` would reach: IPv4-mapped (`::ffff:a.b.c.d`),
/// deprecated IPv4-compatible (`::a.b.c.d`, except `::` and `::1`), SIIT-translated
/// (`::ffff:0:a.b.c.d`), NAT64 (`64:ff9b::/96`) and 6to4 (`2002:a.b.c.d::/48`).
fn embedded_v4(ip: Ipv6Addr) -> Option<Ipv4Addr> {
    if let Some(v4) = ip.to_ipv4_mapped() {
        return Some(v4);
    }
    let s = ip.segments();
    let octets = ip.octets();
    if s[0] == 0x2002 {
        return Some(Ipv4Addr::new(octets[2], octets[3], octets[4], octets[5]));
    }
    let [.., a, b, c, d] = octets;
    let low = Ipv4Addr::new(a, b, c, d);
    let compatible = s[..6] == [0; 6] && !ip.is_unspecified() && !ip.is_loopback();
    let translated = s[..6] == [0, 0, 0, 0, 0xffff, 0];
    let nat64 = s[..6] == [0x64, 0xff9b, 0, 0, 0, 0];
    (compatible || translated || nat64).then_some(low)
}

/// Resolves like ureq's default resolver, then drops the addresses `reach` forbids. ureq
/// connects only to what the resolver returns and resolves again for each redirect hop,
/// so the check holds at connect time for every hop and cannot be rebound in between.
///
/// With an HTTP(S) proxy from the daemon environment, ureq asks the proxy to resolve the
/// target and never calls this for it. The proxy address itself is the daemon operator's
/// choice and is not filtered.
#[derive(Debug)]
pub(super) struct ReachResolver {
    reach: Reach,
    inner: DefaultResolver,
}

impl ReachResolver {
    pub(super) fn new(reach: Reach) -> Self {
        Self {
            reach,
            inner: DefaultResolver::default(),
        }
    }

    fn filter(
        &self,
        uri: &Uri,
        resolved: &ResolvedSocketAddrs,
    ) -> Result<ResolvedSocketAddrs, ureq::Error> {
        let mut allowed = self.empty();
        for address in resolved.iter().filter(|address| is_public(address.ip())) {
            allowed.push(*address);
        }
        if allowed.is_empty() {
            let host = uri.host().unwrap_or_default();
            let refused = resolved
                .iter()
                .map(|address| address.ip().to_string())
                .collect::<Vec<_>>()
                .join(", ");
            return Err(ureq::Error::Io(io::Error::new(
                io::ErrorKind::PermissionDenied,
                format!(
                    "refusing {host} ({refused}): a public station may only reach public addresses"
                ),
            )));
        }
        Ok(allowed)
    }
}

/// ureq resolves the proxy through this resolver with the proxy's own URI. Exempt only
/// a URI spelled with the same scheme, host and port, so a portless target on the
/// proxy's host (`http://localhost/` beside `HTTP_PROXY=http://localhost:3128`) is
/// still filtered.
fn is_configured_proxy(uri: &Uri, config: &Config) -> bool {
    config.proxy().is_some_and(|proxy| {
        let proxy = proxy.uri();
        uri.scheme() == proxy.scheme()
            && uri
                .host()
                .zip(proxy.host())
                .is_some_and(|(host, proxy)| host.eq_ignore_ascii_case(proxy))
            && uri.port_u16() == proxy.port_u16()
    })
}

impl Resolver for ReachResolver {
    fn resolve(
        &self,
        uri: &Uri,
        config: &Config,
        timeout: NextTimeout,
    ) -> Result<ResolvedSocketAddrs, ureq::Error> {
        let resolved = self.inner.resolve(uri, config, timeout)?;
        if self.reach == Reach::Local || is_configured_proxy(uri, config) {
            return Ok(resolved);
        }
        self.filter(uri, &resolved)
    }
}

#[cfg(test)]
#[path = "station_reach_tests.rs"]
mod tests;
