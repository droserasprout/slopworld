//! Which rules one agent's briefing prints: the user's or the built-in text of each enabled
//! rule, or a fixed line where the agent lacks the permission. A pure choice over settings,
//! permissions and project; `shared/briefing.rs` holds the texts, and `slopctl prime` fills
//! the column placeholders and lays the briefing out.

use crate::config::{AgentPermissions, BoardAccess, InstructionBlock, InstructionsCfg, ProjectCfg};
use crate::shared::briefing::{
    ASKING, BOARD, CHECKS, DELEGATION, FINISHING, LANDING, Rule, TASK_CARD, WORKTREES,
};
use crate::shared::wire;

/// Whose briefing it is.
pub(crate) enum Reader<'a> {
    /// The user: root, or a host terminal.
    Host,
    Agent {
        worker: bool,
        /// It works in a worktree, not in the main checkout.
        attached: bool,
        permissions: &'a AgentPermissions,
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
            Self::Agent { permissions, .. } if !permissions.spawn.allowed() => Access::Without,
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
        if permissions
            .seen_boards(project)
            .is_some_and(|boards| boards.is_empty())
        {
            return Access::LeftOut;
        }
        match permissions.board_access {
            BoardAccess::Off => Access::LeftOut,
            BoardAccess::Read => Access::Without,
            BoardAccess::Write | BoardAccess::Admin => Access::Granted,
        }
    }

    /// Finishing means committing in a worktree of a project; the rest is about the card.
    fn finishing(&self) -> Access {
        match (self, self.worktrees(), self.board()) {
            (Self::Agent { project: None, .. }, ..) => Access::LeftOut,
            (_, Access::Granted, Access::Granted) => Access::Granted,
            (_, Access::Granted, _) => Access::Without,
            _ => Access::LeftOut,
        }
    }

    /// The project has checks, and this agent may run them: a worker only on the worktree it
    /// is attached to.
    fn runs_checks(&self) -> bool {
        match self {
            Self::Host => true,
            Self::Agent {
                worker,
                attached,
                project,
                ..
            } => {
                (!worker || *attached) && project.is_some_and(|project| !project.checks.is_empty())
            }
        }
    }

    fn may_land(&self) -> bool {
        match self {
            Self::Host => true,
            Self::Agent { permissions, .. } => permissions.landing().allowed(),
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
        (FINISHING, &settings.finishing, reader.finishing()),
        (ASKING, &settings.asking, reader.asking()),
    ]
    .into_iter()
    .filter_map(|(rule, block, access)| {
        Some(wire::BriefingRule {
            id: rule.id.into(),
            title: rule.title.into(),
            text: text(&rule, block, &access, reader)?,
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
        checkout: None,
    }
}

/// A rule switched off prints nothing, not even its fixed line. The user's own text prints as
/// written; the built-in ones leave out what the reader cannot do.
fn text(
    rule: &Rule,
    block: &InstructionBlock,
    access: &Access,
    reader: &Reader<'_>,
) -> Option<String> {
    if !block.enabled {
        return None;
    }
    let granted = matches!(access, Access::Granted);
    let mut text = match access {
        Access::LeftOut => return None,
        Access::Without => rule.without?.to_owned(),
        Access::Granted => match block.text.trim() {
            "" => rule.text.to_owned(),
            custom => return Some(custom.to_owned()),
        },
    };
    if rule.id == FINISHING.id && !reader.runs_checks() {
        text = text.replace(CHECKS, "");
    }
    if rule.id == FINISHING.id && granted && reader.may_land() {
        text.push_str(LANDING);
    }
    if rule.id == DELEGATION.id && granted && matches!(reader.board(), Access::Granted) {
        text.push_str(TASK_CARD);
    }
    Some(text)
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
        finishing: block(FINISHING),
        asking: block(ASKING),
    }
}

#[cfg(test)]
#[path = "briefing_tests.rs"]
mod tests;
