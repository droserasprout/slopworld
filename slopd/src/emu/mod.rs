//! Each running session has one `SessionEmu` with an `alacritty_terminal` VT engine.
//! It processes raw bytes from tmux control mode and produces lines with SGR colors for the client.

use std::sync::{Arc, Mutex};

use alacritty_terminal::event::{Event, EventListener};
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::term::cell::{Cell, Flags, Hyperlink};
use alacritty_terminal::term::{ClipboardType, Config, Term, TermMode};
use alacritty_terminal::vte::ansi::{Color, CursorShape, CursorStyle, Processor};

mod text;
pub(crate) use text::{clean_title, strip_sgr};
mod handler;
mod mouse;
mod render;
mod serialize;
mod titles;

pub use mouse::{MouseAction, MouseInput};
use render::RenderCache;
pub(crate) use render::{benchmark_content_hash, serialize_grid_rows};
use titles::{TMUX_TITLE_MAX, TmuxTitleState};

/// Our own `Dimensions`, so we don't depend on the test-gated `TermSize`.
struct Dims {
    cols: usize,
    rows: usize,
}

impl Dimensions for Dims {
    fn total_lines(&self) -> usize {
        self.rows
    }
    fn screen_lines(&self) -> usize {
        self.rows
    }
    fn columns(&self) -> usize {
        self.cols
    }
}

/// `cy == rows` hides the cursor. Rows carry `\x1b[<n>G` (CHA) immediately after wide
/// glyphs, including at the trimmed tail, to preserve their occupied end for the client.
#[derive(Clone)]
pub struct Frame {
    pub lines: Vec<Arc<str>>,
    /// Equality accelerator for the complete visible content. It is derived from cached row
    /// hashes, rather than by scanning the serialized rows in the manager.
    pub content_hash: u64,
    /// Content with faint decorative particles normalized to their background.
    pub activity_hash: u64,
    /// Number of rows currently available above the primary live viewport.
    pub history: u32,
    /// Rows scrolled into primary history so far; see `Scrolled`.
    pub scrolled: u64,
    pub cx: u16,
    pub cy: u16,
    /// 0 = block, 1 = underline, 2 = beam.
    pub cursor_shape: u8,
    pub cursor_blink: bool,
    pub app_mouse: bool,
    /// Whether the application requests mouse drag reports.
    /// Otherwise, the terminal uses drags to select text without Shift.
    pub app_drag: bool,
    /// The app is on the alternate screen (no scrollback of its own).
    pub alt_screen: bool,
    /// The application title from OSC 0/2 or the tmux `ESC k` sequence.
    /// Empty before the application sets a title and after a reset.
    pub title: String,
    /// Whether the application sent BEL since the last live render.
    /// True for one frame. The session table preserves the notification after that frame.
    pub bell: bool,
}

/// VT engine events that do not draw screen content.
#[derive(Default)]
struct Side {
    /// The latest OSC 52 clipboard write. Each write replaces the previous value.
    clip: Option<String>,
    title: Option<String>,
    /// Whether BEL occurred since the last render. Multiple events set the same flag.
    bell: bool,
}

/// Handles side effects from the mirrored screen: title, clipboard store, and BEL. tmux is the
/// pane's terminal and answers terminal queries itself, so `PtyWrite` must not be sent back.
/// OSC 52 remains copy-only so apps cannot read the operator's clipboard.
#[derive(Clone)]
struct SideSink {
    side: Arc<Mutex<Side>>,
}

impl EventListener for SideSink {
    fn send_event(&self, event: Event) {
        let Ok(mut s) = self.side.lock() else { return };
        match event {
            Event::ClipboardStore(ClipboardType::Clipboard, text) => s.clip = Some(text),
            Event::Title(t) => s.title = Some(clean_title(&t, TMUX_TITLE_MAX)),
            Event::ResetTitle => s.title = None,
            Event::Bell => s.bell = true,
            _ => {}
        }
    }
}

/// Scrollback rows captured at one emulator state.
pub struct ScrollSnapshot {
    pub grid: Vec<Vec<Slot>>,
    /// The offset reached, limited to the available history.
    pub off: u32,
    pub history: u32,
    /// `Frame::scrolled` at the capture; it locates the rows without the live sequence.
    pub scrolled: u64,
    pub title: String,
}

pub struct SessionEmu {
    term: Term<SideSink>,
    parser: Processor,
    tmux_title: TmuxTitleState,
    cols: u16,
    rows: u16,
    side: Arc<Mutex<Side>>,
    render_cache: RenderCache,
    history_extent_cache: Option<u32>,
    scrolled: Scrolled,
    redraw_clear: bool,
    overflow_tail: Option<handler::OverflowTail>,
}

/// Scrollback offered to clients, matching tmux's pane history.
const SCROLLBACK: usize = crate::tmux::SCROLLBACK_LINES as usize;
/// Rows the grid may hold above `SCROLLBACK` while one feed is parsed. Each feed
/// is measured, then trimmed back to `SCROLLBACK`. Alacritty keeps up to 1000 spare
/// rows allocated, so trimming within that never reallocates.
const SCROLL_HEADROOM: usize = 1_000;

/// An exact, monotonic count of rows that scrolled into primary history.
///
/// Clients place history rows by how far the screen moved between two snapshots.
/// The history extent stops growing at the scrollback limit, and a scrollback reply
/// can capture a later screen than the live sequence it carries. The difference of
/// two counts, read from the same emulator state as each snapshot's rows, is the
/// distance without either problem. A burst the grid could not measure, or history
/// that was discarded rather than scrolled, or reflowed by a resize, advances it by
/// `UNMEASURED`, which is more than any client keeps: clients restart their history rows.
#[derive(Default)]
struct Scrolled(u64);

/// Whether rows captured at count `captured` are gone by count `now`: history was
/// discarded, or more than the whole scrollback scrolled past them.
pub fn history_retired(captured: u64, now: u64) -> bool {
    now.saturating_sub(captured) > SCROLLBACK as u64
}

impl Scrolled {
    const UNMEASURED: u64 = (SCROLLBACK + SCROLL_HEADROOM + u16::MAX as usize) as u64;

    /// Account for one parsed feed from the primary grid's history before and after.
    /// `None` is the alternate screen, which has no history of its own.
    fn feed(&mut self, before: Option<usize>, after: Option<usize>, reset: bool) {
        let grown = match (before, after) {
            _ if reset => Self::UNMEASURED,
            // The grid stopped growing: rows beyond the headroom were dropped uncounted.
            (Some(_), Some(after)) if after >= SCROLLBACK + SCROLL_HEADROOM => Self::UNMEASURED,
            (Some(before), Some(after)) => after.saturating_sub(before) as u64,
            // Entering or leaving the alternate screen restarts client history anyway.
            _ => 0,
        };
        self.0 = self.0.saturating_add(grown);
    }

    /// History rows were rewritten in place: no earlier count locates them.
    fn discard(&mut self) {
        self.0 = self.0.saturating_add(Self::UNMEASURED);
    }
}

impl SessionEmu {
    pub fn new(cols: u16, rows: u16) -> Self {
        let dims = Dims {
            cols: cols as usize,
            rows: rows as usize,
        };
        // Use a blinking block cursor by default. DECSCUSR can override this style.
        let config = Config {
            default_cursor_style: CursorStyle {
                shape: CursorShape::Block,
                blinking: true,
            },
            scrolling_history: SCROLLBACK + SCROLL_HEADROOM,
            ..Config::default()
        };
        let side = Arc::new(Mutex::new(Side::default()));
        let term = Term::new(config, &dims, SideSink { side: side.clone() });
        Self {
            term,
            parser: Processor::new(),
            tmux_title: TmuxTitleState::Ground,
            cols,
            rows,
            side,
            render_cache: RenderCache::new(),
            history_extent_cache: None,
            scrolled: Scrolled::default(),
            redraw_clear: false,
            overflow_tail: None,
        }
    }

    pub fn feed(&mut self, bytes: &[u8]) {
        // Only ESC can begin a private tmux title. Preserve the filtered path while a
        // prior chunk's title/escape is pending; the VT parser keeps its own partial state.
        if matches!(self.tmux_title, TmuxTitleState::Ground) && !bytes.contains(&0x1b) {
            self.feed_plain(bytes);
        } else {
            self.feed_tmux_titles(bytes);
        }
    }

    /// A full-screen program can clear the viewport before tmux has delivered its replacement rows.
    /// The reader uses this hint to avoid publishing that intermediate screen.
    pub fn take_redraw_clear(&mut self) -> bool {
        std::mem::take(&mut self.redraw_clear)
    }

    fn feed_plain(&mut self, bytes: &[u8]) {
        if !bytes.is_empty() {
            let mut history_dirty = false;
            let mut history_reset = false;
            let before = self.primary_history();
            self.parser.advance(
                &mut handler::Mirror {
                    term: &mut self.term,
                    cache: &mut self.render_cache,
                    history_dirty: &mut history_dirty,
                    history_reset: &mut history_reset,
                    redraw_clear: &mut self.redraw_clear,
                    overflow_tail: &mut self.overflow_tail,
                },
                bytes,
            );
            self.scrolled
                .feed(before, self.primary_history(), history_reset);
            self.trim_history();
            if history_dirty {
                self.history_extent_cache = None;
            }
        }
    }

    /// Primary-screen history rows; `None` while the alternate grid is active.
    fn primary_history(&self) -> Option<usize> {
        (!self.term.mode().contains(TermMode::ALT_SCREEN)).then(|| self.history_lines())
    }

    /// Drop the oldest rows beyond `SCROLLBACK`, restoring the headroom for the next feed.
    fn trim_history(&mut self) {
        if self.primary_history().is_some_and(|rows| rows > SCROLLBACK) {
            let grid = self.term.grid_mut();
            grid.update_history(SCROLLBACK);
            grid.update_history(SCROLLBACK + SCROLL_HEADROOM);
            self.history_extent_cache = None;
        }
    }

    /// Take the latest clipboard write. Keep it until the caller requests it.
    /// This preserves a new copy while an earlier write is in progress.
    pub fn take_clip(&mut self) -> Option<String> {
        self.side.lock().ok().and_then(|mut s| s.clip.take())
    }

    /// Take the BEL event for the next live frame.
    /// The session table preserves the notification until the user views the pane.
    fn take_bell(&self) -> bool {
        self.side
            .lock()
            .map(|mut s| std::mem::take(&mut s.bell))
            .unwrap_or(false)
    }

    fn title(&self) -> String {
        self.side
            .lock()
            .ok()
            .and_then(|s| s.title.clone())
            .unwrap_or_default()
    }

    fn history_lines(&self) -> usize {
        self.term
            .total_lines()
            .saturating_sub(self.term.screen_lines())
    }

    fn history_extent(&mut self) -> u32 {
        if let Some(extent) = self.history_extent_cache {
            return extent;
        }
        // Inline TUIs can scroll untouched top padding into history while inserting
        // their first header (Codex uses a short DECSTBM region plus a leading LF).
        // Keep the VT grid intact, but don't offer that empty prefix as scrollback.
        // Blank separators after actual text and styled cells remain accessible.
        let blank = Cell::default();
        let mut extent = self.history_lines();
        while extent > 0
            && (0..self.cols as usize).all(|col| {
                self.term.grid()[Line(-(i32::try_from(extent).unwrap_or(i32::MAX)))][Column(col)]
                    == blank
            })
        {
            extent -= 1;
        }
        let extent = u32::try_from(extent).unwrap_or(u32::MAX);
        self.history_extent_cache = Some(extent);
        extent
    }

    pub fn resize(&mut self, cols: u16, rows: u16) {
        if cols == self.cols && rows == self.rows {
            return;
        }
        let history_before = self.history_lines();
        self.cols = cols;
        self.rows = rows;
        self.render_cache.invalidate();
        self.history_extent_cache = None;
        self.term.resize(Dims {
            cols: cols as usize,
            rows: rows as usize,
        });
        // A bottom-positioned prompt can push blank top padding into history on each
        // shrink, not just the first boot-size negotiation. Discard only an entirely
        // blank history created by this resize. Existing history and displaced text stay.
        let history_after = self.history_lines();
        let blank = Cell::default();
        if history_before == 0
            && history_after > 0
            && (1..=history_after).all(|row| {
                (0..cols as usize).all(|col| {
                    self.term.grid()[Line(-(i32::try_from(row).unwrap_or(i32::MAX)))][Column(col)]
                        == blank
                })
            })
        {
            self.term.grid_mut().clear_history();
        }
        // Reflow rewrites history rows. A client that saw the size change restarts on
        // it, but one whose frames skipped a size and back (another client resized the
        // session meanwhile) would keep rows that no longer line up.
        self.scrolled.discard();
        self.trim_history();
    }

    pub fn render(&mut self) -> Frame {
        let _perf = crate::perf::timer("emulator-render");
        let mut frame = self.render_frame(false);
        // Take BEL here because render_frame also serves scrollback requests.
        // A scrollback request must not consume the notification before it reaches the column.
        frame.bell = self.take_bell();
        frame
    }

    /// Input-mode handshake for managed agent startup; text alone is not readiness.
    pub(crate) fn bracketed_paste_enabled(&self) -> bool {
        self.term.mode().contains(TermMode::BRACKETED_PASTE)
    }

    /// Capture history with a hidden cursor, then restore the live view.
    /// The offset is limited to the available history.
    pub fn scroll_snapshot(&mut self, off: u32) -> ScrollSnapshot {
        // The protocol offset is u32, but the alacritty grid uses signed offsets.
        // Limit the offset to i32::MAX lines before conversion.
        let history = self.history_extent();
        let off = i32::try_from(off.min(history)).unwrap_or(i32::MAX);
        let cur = i32::try_from(self.term.grid().display_offset()).unwrap_or(i32::MAX);
        self.term.scroll_display(Scroll::Delta(off - cur));
        let achieved = u32::try_from(self.term.grid().display_offset()).unwrap_or(u32::MAX);
        let grid = self.capture_visible_grid();
        let title = self.title();
        self.term.scroll_display(Scroll::Bottom);
        self.render_cache.invalidate();
        ScrollSnapshot {
            grid,
            off: achieved,
            history,
            scrolled: self.scrolled.0,
            title,
        }
    }
}
#[derive(Clone, PartialEq, Eq)]
pub(crate) enum Slot {
    /// Never-touched cell: a default-attribute space.
    Blank,
    /// The second half of a wide character. It produces no output.
    Spacer,
    Ch(
        char,
        Option<Arc<[char]>>,
        Color,
        Color,
        Flags,
        Option<Hyperlink>,
    ),
}

#[cfg(test)]
mod tests;
