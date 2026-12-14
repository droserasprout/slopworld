//! tmux's private `ESC k title ESC \` sequence, filtered out of the byte stream before the VT
//! parser sees it. zsh's terminal-title hook uses it rather than OSC 0/2, and `vte` leaves it
//! unhandled, which would print the title into the screen before the command's output.
//! The title ends where tmux ends it (ST, any other ESC, CAN or SUB), so the mirror and a tmux
//! recapture show the same screen.

use super::{SessionEmu, clean_title};

pub(super) const TMUX_TITLE_MAX: usize = 512;

pub(super) enum TmuxTitleState {
    Ground,
    Escape,
    Body(Vec<u8>),
    ControlString { escape: bool },
}

impl SessionEmu {
    pub(super) fn feed_tmux_titles(&mut self, bytes: &[u8]) {
        let mut plain = Vec::with_capacity(bytes.len());
        for &byte in bytes {
            let state = std::mem::replace(&mut self.tmux_title, TmuxTitleState::Ground);
            self.tmux_title = self.step_tmux_title(state, byte, &mut plain);
        }
        self.feed_plain(&plain);
    }

    fn step_tmux_title(
        &mut self,
        state: TmuxTitleState,
        byte: u8,
        plain: &mut Vec<u8>,
    ) -> TmuxTitleState {
        match state {
            TmuxTitleState::Ground if byte == 0x1b => TmuxTitleState::Escape,
            TmuxTitleState::Ground => {
                plain.push(byte);
                TmuxTitleState::Ground
            }
            TmuxTitleState::Escape if byte == b'k' => {
                self.feed_plain(plain);
                plain.clear();
                TmuxTitleState::Body(Vec::new())
            }
            TmuxTitleState::Escape if matches!(byte, b'_' | b'^' | b'X') => {
                TmuxTitleState::ControlString { escape: false }
            }
            TmuxTitleState::Escape if byte == 0x1b => {
                plain.push(0x1b);
                TmuxTitleState::Escape
            }
            TmuxTitleState::Escape => {
                plain.extend_from_slice(&[0x1b, byte]);
                TmuxTitleState::Ground
            }
            // Like tmux's rename string: any ESC ends the title, and the byte after it starts the
            // next sequence (`ESC \` is then a plain ST). CAN and SUB end it too.
            TmuxTitleState::Body(title) if byte == 0x1b => {
                self.finish_tmux_title(&title);
                TmuxTitleState::Escape
            }
            TmuxTitleState::Body(title) if matches!(byte, 0x18 | 0x1a) => {
                self.finish_tmux_title(&title);
                TmuxTitleState::Ground
            }
            TmuxTitleState::Body(mut title) => {
                if title.len() < TMUX_TITLE_MAX {
                    title.push(byte);
                    TmuxTitleState::Body(title)
                } else {
                    recover_tmux_title(plain, &title, byte);
                    TmuxTitleState::Ground
                }
            }
            TmuxTitleState::ControlString { escape }
                if (escape && byte == b'\\') || matches!(byte, 0x18 | 0x1a) =>
            {
                TmuxTitleState::Ground
            }
            // Like tmux, any ESC ends an APC/PM/SOS string and starts the next sequence.
            TmuxTitleState::ControlString { escape: true } => {
                self.step_tmux_title(TmuxTitleState::Escape, byte, plain)
            }
            TmuxTitleState::ControlString { .. } => TmuxTitleState::ControlString {
                escape: byte == 0x1b,
            },
        }
    }

    fn finish_tmux_title(&mut self, bytes: &[u8]) {
        let title = clean_title(&String::from_utf8_lossy(bytes), TMUX_TITLE_MAX);
        if let Ok(mut side) = self.side.lock() {
            side.title = if title.is_empty() { None } else { Some(title) };
        }
    }
}

fn recover_tmux_title(plain: &mut Vec<u8>, title: &[u8], next: u8) {
    // A malformed private title must not turn into a permanent output sink. Give the bytes
    // back to the ordinary VT parser, matching the behavior before ESC-k support was added.
    plain.extend_from_slice(b"\x1bk");
    plain.extend_from_slice(title);
    plain.push(next);
}
