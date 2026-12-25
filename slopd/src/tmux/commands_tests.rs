use std::sync::atomic::Ordering::SeqCst;
use std::time::Duration;

use super::{Delivery, command_line};
use crate::tmux::Tmux;

fn server() -> (crate::test_support::TmuxSocket, Tmux) {
    let socket = crate::test_support::TmuxSocket::new();
    start_server(&socket.path);
    let tmux = Tmux::new(&socket.path);
    (socket, tmux)
}

fn start_server(path: &str) {
    let output = try_start_server(path);
    assert!(output.status.success(), "{output:?}");
}

fn try_start_server(path: &str) -> std::process::Output {
    std::process::Command::new("tmux")
        .args(["-S", path, "-f", "/dev/null"])
        .args(["new-session", "-d", "-s", "input", "cat"])
        .output()
        .unwrap()
}

async fn run(tmux: &Tmux, session: &str, args: &[&str]) -> Delivery {
    let command: Vec<&[u8]> = args.iter().map(|arg| arg.as_bytes()).collect();
    tmux.commands
        .run(&tmux.socket_args(), session, &[&command])
        .await
}

fn output(delivery: Delivery) -> String {
    match delivery {
        Delivery::Replied(result) => result.unwrap(),
        Delivery::NotSent => panic!("the control client did not take the request"),
    }
}

async fn pane_text(tmux: &Tmux, expected: &str) {
    let found = tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            let text = tmux
                .run(&["capture-pane", "-p", "-t", "=input:.0"])
                .await
                .unwrap();
            if text.trim_end() == expected {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await;
    assert!(found.is_ok(), "pane never showed exactly {expected:?}");
}

#[test]
fn command_lines_quote_every_byte_the_parser_could_interpret() {
    assert_eq!(
        command_line(&[b"send-keys", b"-t", b"=a:.0", b"x;$\"'\\#{y}~\n\xff"]).unwrap(),
        "\"send-keys\" \"-t\" \"=a:.0\" \"x\\073\\044\\042\\047\\134\\043\\173y\\175\\176\\012\\377\"\n"
    );
    assert!(command_line(&[b"set-buffer", b"a\0b"]).is_none());
}

#[tokio::test]
async fn every_byte_but_nul_reaches_tmux_unchanged() {
    let (_socket, tmux) = server();
    let data: Vec<u8> = (1..=255).collect();
    let set: &[&[u8]] = &[b"set-buffer", b"-b", b"probe", b"--", &data];
    let Delivery::Replied(result) = tmux
        .commands
        .run(&tmux.socket_args(), "input", &[set])
        .await
    else {
        panic!("the control client did not take the request");
    };
    result.unwrap();
    let shown = tokio::process::Command::new("tmux")
        .args(tmux.socket_args())
        .args(["show-buffer", "-b", "probe"])
        .output()
        .await
        .unwrap();
    assert_eq!(shown.stdout, data);
}

#[tokio::test]
async fn replies_reach_their_own_callers_under_concurrent_senders() {
    let (_socket, tmux) = server();
    // Hook blocks are not ours, and output may imitate a block guard.
    tmux.run(&[
        "set-hook",
        "-g",
        "after-display-message",
        "display-message -p '%%end 0 0 1'",
    ])
    .await
    .unwrap();
    let callers = (0..64).map(|caller| {
        let tmux = tmux.clone();
        tokio::spawn(async move {
            // display-message expands strftime, so `%%` prints one `%`.
            let message = format!("%%end 0 0 1 caller {caller}");
            let reply = output(run(&tmux, "input", &["display-message", "-p", &message]).await);
            assert_eq!(reply, format!("%end 0 0 1 caller {caller}\n"));
        })
    });
    for caller in futures::future::join_all(callers).await {
        caller.unwrap();
    }
    let failed = run(&tmux, "input", &["no-such-command"]).await;
    let Delivery::Replied(Err(error)) = failed else {
        panic!("a tmux error must be the caller's reply");
    };
    assert!(
        error.to_string().starts_with("tmux command failed"),
        "{error:#}"
    );
    assert_eq!(
        output(run(&tmux, "input", &["display-message", "-p", "after"]).await),
        "after\n"
    );
    assert_eq!(tmux.commands.test.connects.load(SeqCst), 1);
}

#[tokio::test]
async fn a_cancelled_caller_does_not_receive_or_steal_a_later_reply() {
    let (_socket, tmux) = server();
    // The scripted client answers only after both requests arrive, so the first
    // caller is cancelled while its reply is still owed.
    *tmux.commands.test.fake_next.lock().unwrap() = Some(
        "read -r a; read -r b; printf '%%begin 1 1 1\\nfirst\\n%%end 1 1 1\\n%%begin 1 2 1\\nsecond\\n%%end 1 2 1\\n'; exec sleep 5"
            .into(),
    );
    let first = run(&tmux, "input", &["display-message", "-p", "first"]);
    // The first poll queues the request before the caller gives up.
    assert!(
        tokio::time::timeout(Duration::from_millis(50), first)
            .await
            .is_err()
    );
    assert_eq!(
        output(run(&tmux, "input", &["display-message", "-p", "second"]).await),
        "second\n"
    );
    assert_eq!(tmux.commands.test.connects.load(SeqCst), 1);
}

#[tokio::test]
async fn a_client_that_never_starts_a_command_falls_back_backs_off_and_is_replaced() {
    for script in ["exit 0", "read -r line; exit 0"] {
        let (_socket, tmux) = server();
        *tmux.commands.test.fake_next.lock().unwrap() = Some(script.into());
        tmux.send_bytes("input", b"a").await.unwrap();
        assert_eq!(tmux.commands.test.fallbacks.load(SeqCst), 1, "{script}");
        // A failed start is not retried on every keystroke.
        tmux.send_bytes("input", b"b").await.unwrap();
        tmux.send_bytes("input", b"c").await.unwrap();
        assert_eq!(tmux.commands.test.fallbacks.load(SeqCst), 3, "{script}");
        assert_eq!(tmux.commands.test.connects.load(SeqCst), 1, "{script}");
        tmux.commands.expire_backoff_for_test();
        tmux.send_bytes("input", b"d").await.unwrap();
        tmux.send_keys("input", &["e".into()], true).await.unwrap();
        assert_eq!(tmux.commands.test.fallbacks.load(SeqCst), 3, "{script}");
        assert_eq!(tmux.commands.test.connects.load(SeqCst), 2, "{script}");
        pane_text(&tmux, "abcde").await;
    }
}

#[tokio::test]
async fn a_client_that_exits_during_a_command_fails_without_resending() {
    let (_socket, tmux) = server();
    *tmux.commands.test.fake_next.lock().unwrap() =
        Some("read -r line; echo '%begin 1 2 1'; exit 0".into());
    tmux.send_bytes("input", b"a").await.unwrap_err();
    assert_eq!(tmux.commands.test.fallbacks.load(SeqCst), 0);
    tmux.send_bytes("input", b"b").await.unwrap();
    pane_text(&tmux, "b").await;
}

#[tokio::test]
async fn input_reaches_a_restarted_server() {
    let (socket, tmux) = server();
    tmux.send_bytes("input", b"a").await.unwrap();
    pane_text(&tmux, "a").await;
    tmux.run(&["kill-server"]).await.unwrap();
    // The old server may still hold its socket for a moment after kill-server.
    tokio::time::timeout(Duration::from_secs(20), async {
        while !try_start_server(&socket.path).status.success() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("tmux server did not restart");
    // The old client may not have noticed yet; either path must deliver once.
    tmux.send_bytes("input", b"b").await.unwrap();
    let fallbacks = tmux.commands.test.fallbacks.load(SeqCst);
    tmux.send_bytes("input", b"c").await.unwrap();
    assert_eq!(tmux.commands.test.fallbacks.load(SeqCst), fallbacks);
    assert_eq!(tmux.commands.test.connects.load(SeqCst), 2);
    pane_text(&tmux, "bc").await;
}
