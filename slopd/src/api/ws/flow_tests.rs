use std::time::Duration;

use super::*;

#[tokio::test]
async fn a_client_that_never_acknowledges_is_never_paced() {
    let window = SendWindow::default();
    window.sent(10 * WINDOW_BYTES);
    tokio::time::timeout(Duration::from_millis(50), window.wait_open())
        .await
        .expect("an unpaced window stays open")
        .expect("not stalled");
}

#[tokio::test]
async fn a_full_window_waits_for_the_acknowledgement_that_drains_it() {
    let window = std::sync::Arc::new(SendWindow::default());
    window.ack(0);
    window.sent(WINDOW_BYTES / 2);
    window.sent(WINDOW_BYTES / 2);
    let waiting = tokio::spawn({
        let window = window.clone();
        async move { window.wait_open().await }
    });
    tokio::time::sleep(Duration::from_millis(20)).await;
    assert!(!waiting.is_finished(), "a full window must wait");

    window.ack(1);
    tokio::time::timeout(Duration::from_secs(20), waiting)
        .await
        .expect("the acknowledgement opens the window")
        .expect("task")
        .expect("not stalled");
}

#[tokio::test]
async fn one_message_larger_than_the_window_still_goes_out() {
    let window = SendWindow::default();
    window.ack(0);
    window.wait_open().await.expect("an empty window is open");
    window.sent(4 * WINDOW_BYTES);
    window.ack(1);
    window.wait_open().await.expect("acknowledged");
}

#[tokio::test]
async fn repeated_and_excessive_acknowledgements_settle_without_underflow() {
    let window = SendWindow::default();
    window.sent(WINDOW_BYTES);
    window.ack(1);
    window.ack(1);
    window.ack(0);
    window.ack(5);
    window.sent(WINDOW_BYTES - 1);
    window.wait_open().await.expect("below the window");
    window.sent(1);
    // Five were acknowledged against one written: later writes count from the true total.
    window.ack(3);
    window.wait_open().await.expect("all acknowledged");
}

#[tokio::test]
async fn a_client_that_stops_acknowledging_stalls_the_window() {
    let window = SendWindow::default();
    window.ack(0);
    window.sent(WINDOW_BYTES);
    let deadline = tokio::time::Instant::now() + Duration::from_millis(30);
    let result = window.wait_open_until(deadline).await;
    assert!(result.is_err(), "the deadline must end the wait");
}
