//! The board edits a client can request: their wire names, what each acts on, the access
//! it needs and the card activity it records. `edits` performs them.
use crate::config::BoardAccess;
use anyhow::{Result, bail};

macro_rules! actions {
    ($($action:ident = $name:literal,)*) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub(crate) enum Action {
            $($action,)*
        }

        impl Action {
            pub(crate) fn parse(name: &str) -> Result<Self> {
                Ok(match name {
                    $($name => Self::$action,)*
                    _ => bail!("unknown board action"),
                })
            }
        }
    };
}

actions! {
    EnableBoard = "enable-board",
    DisableBoard = "disable-board",
    DeleteArchive = "delete-archive",
    SetPrefix = "set-prefix",
    AddColumn = "add-column",
    RenameColumn = "rename-column",
    MoveColumn = "move-column",
    RemoveColumn = "remove-column",
    ArchiveColumn = "archive-column",
    SetColumnRole = "set-column-role",
    AddCard = "add-card",
    MoveCard = "move-card",
    RemoveCard = "remove-card",
    ArchiveCard = "archive-card",
    RestoreCard = "restore-card",
    Title = "title",
    Describe = "describe",
    Assign = "assign",
    Comment = "comment",
    EditComment = "edit-comment",
    RemoveComment = "remove-comment",
    RemoveActivity = "remove-activity",
    Link = "link",
    Unlink = "unlink",
    Priority = "priority",
    Label = "label",
    Unlabel = "unlabel",
    AddCheck = "add-check",
    Check = "check",
    Uncheck = "uncheck",
    EditCheck = "edit-check",
    RemoveCheck = "remove-check",
    Attach = "attach",
    Detach = "detach",
}

impl Action {
    /// Enabling and disabling a board are administrative, whatever an agent's board access.
    pub(crate) fn host_only(self) -> bool {
        matches!(self, Self::EnableBoard | Self::DisableBoard)
    }

    /// The access an agent needs. New actions are listed here on purpose: there is no
    /// default to inherit.
    pub(crate) fn access(self) -> BoardAccess {
        match self {
            Self::EnableBoard
            | Self::DisableBoard
            | Self::DeleteArchive
            | Self::SetPrefix
            | Self::RemoveColumn
            // Roles change what land and prime do, so plain writers cannot set them.
            | Self::SetColumnRole
            | Self::RemoveCard
            | Self::EditComment
            | Self::RemoveComment
            | Self::RemoveActivity => BoardAccess::Admin,
            Self::AddColumn
            | Self::RenameColumn
            | Self::MoveColumn
            | Self::ArchiveColumn
            | Self::AddCard
            | Self::MoveCard
            | Self::ArchiveCard
            | Self::RestoreCard
            | Self::Title
            | Self::Describe
            | Self::Assign
            | Self::Comment
            | Self::Link
            | Self::Unlink
            | Self::Priority
            | Self::Label
            | Self::Unlabel
            | Self::AddCheck
            | Self::Check
            | Self::Uncheck
            | Self::EditCheck
            | Self::RemoveCheck
            | Self::Attach
            | Self::Detach => BoardAccess::Write,
        }
    }

    /// Whether the edit names an existing card to act on.
    pub(super) fn targets_card(self) -> bool {
        !matches!(
            self,
            Self::EnableBoard
                | Self::DisableBoard
                | Self::DeleteArchive
                | Self::SetPrefix
                | Self::AddColumn
                | Self::RenameColumn
                | Self::MoveColumn
                | Self::RemoveColumn
                | Self::ArchiveColumn
                | Self::SetColumnRole
                | Self::AddCard
        )
    }

    /// The activity recorded when the edit changes the card. Moves, archiving and
    /// restoring name their columns, so they record their own.
    pub(super) fn activity(self, text: &str) -> Option<&'static str> {
        Some(match self {
            Self::Title => "Changed the title",
            Self::Describe => "Edited the description",
            Self::Assign => "Updated the assignment",
            Self::Link => "Attached a link",
            Self::Unlink => "Removed a link",
            Self::Priority if text.trim().is_empty() => "Cleared the priority",
            Self::Priority => "Changed the priority",
            Self::Label => "Added a label",
            Self::Unlabel => "Removed a label",
            Self::Check => "Completed a checklist item",
            Self::Attach => "Attached a picture",
            Self::Detach => "Removed a picture",
            _ => return None,
        })
    }
}
