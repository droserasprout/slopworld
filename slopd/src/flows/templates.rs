//! Built-in flow templates (Deliver first). A template is text compiled into the daemon: the
//! Flows view and `slopctl flow new` copy it into a project with an ordinary flow save, so a
//! project's copy never changes when the daemon's template does. `GET /api/flows` lists them in
//! `FlowsReply.templates`; the flow store, the check pipeline and the engine treat a copy like
//! any other flow.
#![cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "GET /api/flows lists templates once the flow store (SW-692 wave 2a) lands"
    )
)]

use crate::shared::wire;

/// One built-in flow: its name is the file stem a copy gets by default.
pub(crate) struct Template {
    pub(crate) name: &'static str,
    pub(crate) description: &'static str,
    pub(crate) text: &'static str,
    pub(crate) test_text: &'static str,
}

const TEMPLATES: &[Template] = &[Template {
    name: "deliver",
    description: "Rebase a worktree on main, run the project checks and an AI review, then ask \
                  you: deploy to a demo VM, request changes, or land. Fixes go back to the \
                  worktree's agent; gives up after 6 rounds.",
    text: include_str!("templates/deliver.star"),
    test_text: include_str!("templates/deliver_test.star"),
}];

/// Every built-in template, Deliver first.
pub(crate) fn all() -> &'static [Template] {
    TEMPLATES
}

/// The templates as `FlowsReply.templates` carries them.
pub(crate) fn wire_templates() -> Vec<wire::FlowTemplate> {
    all()
        .iter()
        .map(|template| wire::FlowTemplate {
            name: template.name.to_owned(),
            description: template.description.to_owned(),
            text: template.text.to_owned(),
            test_text: template.test_text.to_owned(),
        })
        .collect()
}

#[cfg(test)]
#[path = "templates_tests.rs"]
mod tests;
