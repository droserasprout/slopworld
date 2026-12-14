//! Warn when a daemon URL would carry its token unencrypted across a network.
//!
//! The token clients (`endpoint add` and `SLOPD_URL`) share this rule; slopd's
//! `api::browser_auth` refuses the same transport for browser pairing. It only warns:
//! plain HTTP over a private overlay (Tailscale, WireGuard) is encrypted below HTTP,
//! and the daemon's own workers reach it at a local address.
use std::net::{IpAddr, SocketAddr, ToSocketAddrs, UdpSocket};

const GUIDE: &str = "https://slopworld.space/docs/installation/linux.html#remote-connection";

/// A warning for `http://` to a host whose traffic may leave this machine, else `None`.
pub(crate) fn warning(url: &str) -> Option<String> {
    let parsed = url::Url::parse(url).ok()?;
    if parsed.scheme() != "http" {
        return None;
    }
    let port = parsed.port_or_known_default()?;
    let exposed = match parsed.host()? {
        url::Host::Ipv4(ip) => exposed(IpAddr::V4(ip)),
        url::Host::Ipv6(ip) => exposed(IpAddr::V6(ip)),
        // A name that does not resolve fails the request anyway; do not guess.
        url::Host::Domain(name) => (name, port)
            .to_socket_addrs()
            .is_ok_and(|mut addresses| addresses.any(|address| exposed(address.ip()))),
    };
    exposed.then(|| {
        format!(
            "warning: {url} is plain HTTP to another machine; its token, which grants \
             command execution on the daemon host, travels unencrypted in every request. \
             Use an SSH tunnel, HTTPS, or a private overlay network such as Tailscale or \
             WireGuard: {GUIDE}"
        )
    })
}

fn exposed(ip: IpAddr) -> bool {
    let ip = ip.to_canonical();
    !(ip.is_loopback() || ip.is_unspecified() || overlay(ip) || local(ip))
}

/// Tailscale's address ranges: CGNAT 100.64.0.0/10 and its ULA fd7a:115c:a1e0::/48.
fn overlay(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => {
            let [first, second, ..] = ip.octets();
            first == 100 && second & 0xc0 == 64
        }
        IpAddr::V6(ip) => ip.segments()[..3] == [0xfd7a, 0x115c, 0xa1e0],
    }
}

/// An address this machine can bind is one of its own, so the traffic stays on it
/// (a worker reaching a daemon bound to the host's LAN address).
fn local(ip: IpAddr) -> bool {
    UdpSocket::bind(SocketAddr::new(ip, 0)).is_ok()
}

#[cfg(test)]
#[path = "cleartext_tests.rs"]
mod tests;
