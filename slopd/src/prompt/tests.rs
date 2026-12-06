use super::*;

fn vars() -> PromptVars<'static> {
    PromptVars {
        agent: "Ada",
        project: "slopworld",
        directory: "/src/slopworld",
        command: "codex",
    }
}

#[test]
fn prompt_context_variables_render_and_unknown_variables_survive() {
    assert_eq!(
        render_prompt(
            "{{ agent }} in {{ project }} at {{directory}} via {{ command }}; {{ later }}",
            &vars(),
        ),
        "Ada in slopworld at /src/slopworld via codex; {{ later }}"
    );
}

#[test]
fn unclosed_placeholders_are_left_alone() {
    assert_eq!(render_prompt("keep {{ agent", &vars()), "keep {{ agent");
}
