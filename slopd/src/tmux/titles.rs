//! Persistent title ordering: hooks installed by `server`, format used by capture.

use super::Tmux;
use anyhow::{Context, Result};

// Unmarked panes use automatic-rename until the next title update.
// A title mark that still matches tmux's title state wins (see `mark_title`).
// CaptureMetadata expects the title last.
pub(super) const CAPTURE_FORMAT: &str = concat!(
    "#{bracket_paste_flag} #{cursor_x} #{cursor_y} #{alternate_on} #{mouse_standard_flag} ",
    "#{mouse_button_flag} #{mouse_all_flag} #{mouse_utf8_flag} #{mouse_sgr_flag} ",
    "#{cursor_flag} #{cursor_shape} #{cursor_blinking} #{scroll_region_upper} ",
    "#{scroll_region_lower} #{wrap_flag} #{insert_flag} #{origin_flag} ",
    "#{?#{&&:#{@slopworld_title_marked},",
    "#{&&:#{==:#{@slopworld_marked_source},#{@slopworld_title_source}},",
    "#{&&:#{==:#{@slopworld_marked_pane},#{pane_title}},",
    "#{==:#{@slopworld_marked_window},#{window_name}}}}},",
    "#{@slopworld_title_mark},",
    "#{?#{==:#{@slopworld_title_source},pane},#{pane_title},",
    "#{?automatic-rename,#{pane_title},#{window_name}}}}",
);

impl Tmux {
    pub(super) async fn configure_application_titles(&self) -> Result<()> {
        // ESC k disables automatic-rename even after a later OSC title.
        // Hooks retain source order without embedding title text in commands.
        // Omit -t to use the notification's window context.
        for (hook, command) in [
            (
                "pane-title-changed",
                "set-option -w @slopworld_title_source pane",
            ),
            (
                "window-renamed",
                "set-option -wF @slopworld_title_source '#{?automatic-rename,#{@slopworld_title_source},window}'",
            ),
        ] {
            self.run(&["set-hook", "-g", hook, command])
                .await
                .context("retaining application title order on the private tmux server")?;
        }
        // Retain ESC k titles (used by zsh) while readers are absent.
        self.run(&["set-option", "-g", "-w", "allow-rename", "on"])
            .await
            .context("enabling application titles on the private tmux server")?;
        Ok(())
    }

    /// Whether tmux 3.7 can hold this title itself. It ignores an empty OSC 0/2 title or
    /// `ESC k` name, and replaces `#` in either with `_`; tmux 3.8 keeps both.
    pub(crate) fn title_needs_mark(title: &str) -> bool {
        title.is_empty() || title.contains('#')
    }

    /// Record the mirror's title for recovery when tmux may hold a different one. The
    /// mark snapshots tmux's own title state; capture reports the marked title while
    /// that state is unchanged, and any later title event tmux sees makes it stale.
    pub(crate) async fn mark_title(&self, name: &str, title: &str) -> Result<()> {
        let target = super::window_target(name);
        let mut args = Vec::new();
        for (option, format) in [
            ("@slopworld_marked_source", "#{@slopworld_title_source}"),
            ("@slopworld_marked_pane", "#{pane_title}"),
            ("@slopworld_marked_window", "#{window_name}"),
        ] {
            args.extend(["set-option", "-wF", "-t", &target, option, format, ";"]);
        }
        // Without -F: the title is stored as text, never expanded.
        let title = super::literal(title);
        for (option, value) in [
            ("@slopworld_title_mark", title.as_ref()),
            ("@slopworld_title_marked", "1"),
        ] {
            args.extend(["set-option", "-w", "-t", &target, option, value, ";"]);
        }
        args.pop();
        self.run(&args)
            .await
            .context("marking the application title")?;
        Ok(())
    }

    /// tmux holds the application's title again: drop the mark.
    pub(crate) async fn unmark_title(&self, name: &str) -> Result<()> {
        let target = super::window_target(name);
        self.run(&[
            "set-option",
            "-wqu",
            "-t",
            &target,
            "@slopworld_title_marked",
        ])
        .await
        .context("removing the application title mark")?;
        Ok(())
    }
}

#[cfg(test)]
#[path = "titles_tests.rs"]
mod tests;
