//! Exercise offline peer registration, listing, path queries and completions.
#![cfg(test)]
use std::fs;
use std::process::Command;

struct Client(std::path::PathBuf);
impl Client {
    fn new() -> Self {
        Self(std::env::temp_dir().join(format!("slopctl-endpoints-{}", uuid::Uuid::new_v4())))
    }
    fn command(&self, executable: &str) -> Command {
        let mut command = Command::new(executable);
        command
            .env("SLOPD_CONFIG_ROOT", self.0.join("config"))
            .env("SLOPD_DATA", self.0.join("data"))
            .env("SLOPD_CACHE", self.0.join("cache"))
            .env("XDG_RUNTIME_DIR", self.0.join("runtime"))
            .env_remove("SLOPD_ENDPOINT")
            .env_remove("SLOPD_URL")
            .env_remove("SLOPD_TOKEN");
        command
    }
    fn slopctl(&self, args: &[&str]) -> String {
        self.output(env!("CARGO_BIN_EXE_slopctl"), args)
    }
    fn output(&self, executable: &str, args: &[&str]) -> String {
        let output = self.command(executable).args(args).output().unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap()
    }
}
impl Drop for Client {
    fn drop(&mut self) {
        drop(fs::remove_dir_all(&self.0));
    }
}

#[test]
fn peer_dispatch_and_path_queries_do_not_create_state() {
    let client = Client::new();
    assert!(
        client
            .slopctl(&["endpoint", "add", "--help"])
            .contains("<NAME>")
    );
    assert!(
        client
            .slopctl(&["endpoint", "list"])
            .contains("No saved endpoints")
    );
    assert_eq!(
        client
            .slopctl(&["--endpoint", "tank", "paths", "endpoint"])
            .trim(),
        client
            .0
            .join("config/endpoints/tank.toml")
            .to_str()
            .unwrap()
    );
    assert!(!client.0.exists());
    for args in [
        vec!["endpoint", "add"],
        vec!["endpoint", "list", "extra"],
        vec!["--endpoint", "tank", "endpoint", "add", "other"],
        vec!["--endpoint", "tank", "endpoint", "list"],
    ] {
        assert!(
            !client
                .command(env!("CARGO_BIN_EXE_slopctl"))
                .args(args)
                .output()
                .unwrap()
                .status
                .success()
        );
    }
    assert!(!client.0.exists());
}

#[test]
fn listing_hides_keys_and_paths_default_to_the_local_endpoint() {
    let client = Client::new();
    let config = client.0.join("config");
    fs::create_dir_all(config.join("endpoints")).unwrap();
    fs::write(
        config.join("endpoints/tank.toml"),
        "url = 'http://tank:7717'\ntoken = 'secret'\n",
    )
    .unwrap();
    fs::write(config.join("client.toml"), "endpoint = 'tank'\n").unwrap();
    let listing = client.slopctl(&["endpoint", "list"]);
    assert_eq!(listing, "tank\thttp://tank:7717\n");
    assert!(!listing.contains("secret"));
    let endpoint = client.slopctl(&["paths", "endpoint"]);
    assert_eq!(
        endpoint.trim(),
        config.join("endpoints/local.toml").to_str().unwrap()
    );
    assert_eq!(
        client.slopctl(&["--sidecar", "paths", "endpoint"]).trim(),
        config
            .join("sidecar/endpoints/local.toml")
            .to_str()
            .unwrap()
    );
    assert_eq!(
        fs::read_to_string(config.join("client.toml")).unwrap(),
        "endpoint = 'tank'\n"
    );
}

#[expect(
    dead_code,
    reason = "test fixtures use the shared generated health message"
)]
mod wire {
    include!(concat!(env!("OUT_DIR"), "/slopworld.rs"));
}

#[test]
fn endpoint_add_registers_without_selecting_or_exposing_its_key() {
    use prost::Message;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::process::Stdio;
    use std::time::Duration;
    let client = Client::new();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/slopd-demo", listener.local_addr().unwrap());
    let server = std::thread::spawn(move || {
        for authenticated in [false, true] {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(20)))
                .unwrap();
            let mut request = Vec::new();
            while !request.ends_with(b"\r\n\r\n") {
                let mut byte = [0];
                stream.read_exact(&mut byte).unwrap();
                request.push(byte[0]);
            }
            let request = String::from_utf8(request).unwrap();
            assert!(request.starts_with("GET /slopd-demo/api/health HTTP/1.1\r\n"));
            assert_eq!(request.contains("cli-private-key"), authenticated);
            let body = if authenticated {
                wire::Health {
                    ok: true,
                    protocol_version: 2,
                    ..Default::default()
                }
                .encode_to_vec()
            } else {
                vec![]
            };
            let status = if authenticated { 200 } else { 401 };
            write!(stream, "HTTP/1.1 {status} Test\r\ncontent-type: application/x-protobuf\r\ncontent-length: {}\r\nconnection: close\r\n\r\n", body.len()).unwrap();
            stream.write_all(&body).unwrap();
        }
    });
    let mut child = client
        .command(env!("CARGO_BIN_EXE_slopctl"))
        .args(["endpoint", "add", "tank", &format!("{url}/")])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(b"cli-private-key\n")
        .unwrap();
    let output = child.wait_with_output().unwrap();
    server.join().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(String::from_utf8_lossy(&output.stdout).contains("Saved peer tank"));
    assert!(String::from_utf8_lossy(&output.stderr).contains("Peer key:"));
    assert!(!String::from_utf8_lossy(&output.stderr).contains("cli-private-key"));
    assert!(!String::from_utf8_lossy(&output.stdout).contains("cli-private-key"));
    assert_eq!(
        client.slopctl(&["endpoint", "list"]),
        format!("tank\t{url}\n")
    );
    assert!(!client.0.join("config/client.toml").exists());
    assert!(
        client
            .slopctl(&["paths", "endpoint"])
            .trim()
            .ends_with("endpoints/local.toml")
    );
    assert_eq!(
        client
            .output(
                env!("CARGO_BIN_EXE_slopctl"),
                &["--endpoint", "tank", "paths", "endpoint"]
            )
            .trim(),
        client
            .0
            .join("config/endpoints/tank.toml")
            .to_str()
            .unwrap()
    );
}

#[test]
fn completions_are_offline_and_match_packaged_scripts() {
    let client = Client::new();
    for (name, executable) in [("slopctl", env!("CARGO_BIN_EXE_slopctl"))] {
        for (shell, directory, filename) in [
            ("bash", "bash-completion/completions", name.to_string()),
            ("zsh", "zsh/site-functions", format!("_{name}")),
            ("fish", "fish/vendor_completions.d", format!("{name}.fish")),
        ] {
            let generated = client.output(executable, &["completions", shell]);
            let packaged = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../packaging/completions")
                .join(directory)
                .join(filename);
            assert_eq!(generated, fs::read_to_string(packaged).unwrap());
        }
    }
    assert!(!client.0.exists());
}
