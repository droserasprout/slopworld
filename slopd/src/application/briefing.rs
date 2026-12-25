//! Which rules one agent's briefing prints: the user's or the built-in text of each enabled
//! rule, or a fixed line where the agent lacks the permission. A pure choice over settings,
//! permissions and project; `shared/briefing.rs` holds the texts, and `slopctl prime` fills
//! the column placeholders and lays the briefing out.

use crate::config::{
    AgentPermissions, BoardAccess, InstructionBlock, InstructionsCfg, ProjectCfg, WorkerPolicy,
};
use crate::shared::briefing::{ASKING, BOARD, DELEGATION, Rule, WORKTREES};
use crate::shared::wire;

/// Whose briefing it is.
pub(crate) enum Reader<'a> {
    /// The user: root, or a host terminal.
    Host,
    Agent {
        worker: bool,
        permissions: &'a AgentPermissions,
        workers: &'a WorkerPolicy,
        /// The agent's project, when it has one.
        project: Option<&'a ProjectCfg>,
    },
}

/// What a rule prints for one reader.
enum Access {
    Granted,
    /// The rule's fixed line replaces its text.
    Without,
    LeftOut,
}

impl Reader<'_> {
    fn worktrees(&self) -> Access {
        match self {
            Self::Agent { permissions, .. } if !permissions.worktrees.allowed() => Access::Without,
            _ => Access::Granted,
        }
    }

    fn delegation(&self) -> Access {
        match self {
            Self::Agent { workers, .. }
                if !(workers.enabled
                    && (workers.all_templates || !workers.templates.is_empty())) =>
            {
                Access::Without
            }
            _ => Access::Granted,
        }
    }

    fn board(&self) -> Access {
        let Self::Agent {
            permissions,
            project,
            ..
        } = self
        else {
            return Access::Granted;
        };
        let project = project.map(|project| project.id.as_str());
        if permissions.seen_boards(project).is_empty() {
            return Access::LeftOut;
        }
        match permissions.board_access {
            BoardAccess::Off => Access::LeftOut,
            BoardAccess::Read => Access::Without,
            BoardAccess::Write | BoardAccess::Admin => Access::Granted,
        }
    }

    fn asking(&self) -> Access {
        match self {
            Self::Agent { project: None, .. } => Access::LeftOut,
            _ => Access::Granted,
        }
    }
}

pub(crate) fn briefing(settings: &InstructionsCfg, reader: &Reader<'_>) -> wire::BriefingReply {
    let rules = [
        (WORKTREES, &settings.worktrees, reader.worktrees()),
        (DELEGATION, &settings.delegation, reader.delegation()),
        (BOARD, &settings.board, reader.board()),
        (ASKING, &settings.asking, reader.asking()),
    ]
    .into_iter()
    .filter_map(|(rule, block, access)| {
        Some(wire::BriefingRule {
            id: rule.id.into(),
            title: rule.title.into(),
            text: text(&rule, block, &access)?.into(),
        })
    })
    .collect();
    let (worker, project) = match reader {
        Reader::Host => (false, None),
        Reader::Agent {
            worker, project, ..
        } => (*worker, *project),
    };
    wire::BriefingReply {
        worker,
        rules,
        project: project.map_or_else(String::new, |p| p.instructions.trim().to_owned()),
    }
}

/// A rule switched off prints nothing, not even its fixed line.
fn text<'a>(rule: &Rule, block: &'a InstructionBlock, access: &Access) -> Option<&'a str> {
    if !block.enabled {
        return None;
    }
    match access {
        Access::LeftOut => None,
        Access::Without => rule.without,
        Access::Granted => Some(match block.text.trim() {
            "" => rule.text,
            custom => custom,
        }),
    }
}

/// The built-in texts in the shape of the settings they stand in for.
pub(crate) fn builtin() -> wire::Instructions {
    let block = |rule: Rule| {
        Some(wire::InstructionBlock {
            enabled: true,
            text: rule.text.into(),
        })
    };
    wire::Instructions {
        worktrees: block(WORKTREES),
        delegation: block(DELEGATION),
        board: block(BOARD),
        asking: block(ASKING),
    }
}

#[cfg(test)]
#[path = "briefing_tests.rs"]
mod tests;
