//! Templates are valid flows: they pass the whole check pipeline with their own tests,
//! declare their limits and ship tests.

use super::*;
use crate::flows::engine::check::{CheckRequest, NoWorkspaceChecks, check};
use crate::flows::engine::evaluate::Sources;

#[test]
fn deliver_comes_first_and_every_template_has_a_valid_name_and_tests() {
    assert_eq!(all().first().map(|t| t.name), Some("deliver"));
    for template in all() {
        let mut chars = template.name.chars();
        assert!(
            chars.next().is_some_and(|c| c.is_ascii_lowercase())
                && chars
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-'),
            "{}",
            template.name
        );
        assert!(!template.description.is_empty());
        assert!(
            template.test_text.contains("def test_"),
            "{}",
            template.name
        );
    }
}

#[test]
fn every_template_passes_the_check_pipeline_and_all_its_tests() {
    for template in all() {
        let path = format!("{}.star", template.name);
        let report = check(
            &CheckRequest {
                path: &path,
                text: template.text,
                test_text: Some(template.test_text),
                run_tests: true,
                others: &Sources::new(),
            },
            &NoWorkspaceChecks,
        );
        // Not even a warning: a user copies this text as the start of their own flow.
        let diagnostics: Vec<String> = report
            .diagnostics
            .iter()
            .map(|d| {
                format!(
                    "{}:{} {} {}: {}",
                    path,
                    d.range.line,
                    d.stage.as_str(),
                    d.code,
                    d.message
                )
            })
            .collect();
        assert_eq!(diagnostics, Vec::<String>::new());
        assert!(report.summary.valid, "{}", template.name);

        let declared = template.test_text.matches("\ndef test_").count();
        assert!(declared > 0, "{}", template.name);
        assert_eq!(
            report.tests.len(),
            declared,
            "{}: every test_* runs",
            template.name
        );
        let failed: Vec<String> = report
            .tests
            .iter()
            .filter(|t| !t.passed)
            .map(|t| format!("{} (line {:?}): {}", t.name, t.line, t.message))
            .collect();
        assert_eq!(failed, Vec::<String>::new(), "{}", template.name);
    }
}

#[test]
fn deliver_allows_only_the_demo_vm_command_and_reviews_with_a_library_prompt() {
    let deliver = all().first().expect("deliver").text;
    assert!(deliver.contains("limits=limits(host_commands=[\"vm-live\"])"));
    assert!(deliver.contains("prompt(\"review-worktree\""));
    assert!(deliver.contains("key=\"worktree\""));
}

#[test]
fn the_wire_list_carries_text_and_tests_unchanged() {
    let wire = wire_templates();
    assert_eq!(wire.len(), all().len());
    let deliver = wire.first().expect("deliver");
    assert_eq!(deliver.name, "deliver");
    assert_eq!(deliver.text, include_str!("templates/deliver.star"));
    assert_eq!(
        deliver.test_text,
        include_str!("templates/deliver_test.star")
    );
}
