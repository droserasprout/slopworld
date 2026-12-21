//! Templates are valid flows: they parse, typecheck against the API, declare their limits and
//! ship tests.

use super::*;
use crate::flows::api::{dialect, globals};
use starlark::syntax::AstModule;
use starlark::typing::AstModuleTypecheck;

fn typecheck(path: &str, text: &str) -> Vec<String> {
    let ast = AstModule::parse(path, text.to_owned(), &dialect()).expect("parses");
    let (errors, ..) = ast.typecheck(&globals(), &Default::default());
    errors
        .into_iter()
        .map(|error| error.without_diagnostic().to_string())
        .collect()
}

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
fn every_template_typechecks_against_the_flow_api() {
    for template in all() {
        assert_eq!(
            typecheck(&format!("{}.star", template.name), template.text),
            Vec::<String>::new(),
            "{}",
            template.name
        );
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
