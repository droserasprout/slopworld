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

#[test]
fn a_reopening_followup_points_at_accept_for_its_task() {
    assert_eq!(
        reopened_followup_text("Fix the test too.", "t-7"),
        "Fix the test too.\n\n(This follow-up reopened task t-7. Run `slopctl task accept --id \
         t-7` and follow what it prints.)"
    );
}
