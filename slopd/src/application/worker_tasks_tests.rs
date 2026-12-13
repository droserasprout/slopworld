use super::*;

#[test]
fn operation_errors_keep_the_whole_anyhow_chain() {
    let error = err(
        Failure::Internal,
        anyhow::anyhow!("No space left on device (os error 28)").context("saving task store"),
    );
    assert!(matches!(error.failure, Failure::Internal));
    assert_eq!(
        error.message,
        "saving task store: No space left on device (os error 28)"
    );
}
