//! Session settings for library-item and errand commands.

use super::{LibraryItemKind, SessionCfg};

impl super::Config {
    /// A prompt without a command uses the `[defaults] agent` preset.
    /// Explicit presets and command lines keep their own command. The project may be empty.
    pub(crate) fn session_for_command(
        &self,
        kind: LibraryItemKind,
        command: Option<&str>,
        name: String,
        project: String,
    ) -> SessionCfg {
        let t = crate::presets::table();
        let own = command.map(str::trim).filter(|c| !c.is_empty());
        let known = own.filter(|c| t.command(c).is_some());

        let (command, cmd) = match (kind, known, own) {
            (_, Some(preset), _) => (preset.to_string(), None),
            (LibraryItemKind::Prompt, None, Some(line)) => (String::new(), Some(line.to_string())),
            (LibraryItemKind::Prompt, None, None) => {
                (self.command_name(&SessionCfg::default()), None)
            }
            // Use the shell preset to run the errand command in a shell.
            (LibraryItemKind::Shell, None, line) => (
                self.defaults.shell.trim().to_string(),
                line.map(str::to_string),
            ),
            (LibraryItemKind::FileAction | LibraryItemKind::Timer, _, _) => (String::new(), None),
        };
        SessionCfg {
            name,
            project,
            command,
            cmd,
            ..Default::default()
        }
    }
}
