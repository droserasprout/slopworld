use super::warning;

#[test]
fn plain_http_to_another_machine_warns_without_refusing() {
    // TEST-NET addresses are never assigned to this machine.
    for url in [
        "http://192.0.2.10:7717",
        "http://203.0.113.5:7717/slopd",
        "http://[2001:db8::1]:7717",
        "http://[::ffff:192.0.2.10]:7717",
    ] {
        let message = warning(url).unwrap_or_else(|| panic!("{url} should warn"));
        assert!(
            message.contains(url) && message.contains("SSH tunnel"),
            "{message}"
        );
    }
}

#[test]
fn encrypted_loopback_overlay_and_local_transports_stay_quiet() {
    for url in [
        "https://192.0.2.10:7717",
        "https://example.test/slopd",
        "http://127.0.0.1:7717",
        "http://127.0.0.2:7717",
        "http://[::1]:7717",
        "http://localhost:7717",
        "http://0.0.0.0:7717",
        // Tailscale: CGNAT range edges and its IPv6 ULA prefix.
        "http://100.64.0.1:7717",
        "http://100.127.255.254:7717",
        "http://[fd7a:115c:a1e0::1]:7717",
        // Unresolvable names fail the request; the warning does not guess.
        "http://unresolvable.invalid:7717",
        "not a url",
    ] {
        assert_eq!(warning(url), None, "{url}");
    }
}

#[test]
fn neighbours_of_the_overlay_range_still_warn() {
    for url in ["http://100.63.255.254:7717", "http://100.128.0.1:7717"] {
        assert!(warning(url).is_some(), "{url}");
    }
}
