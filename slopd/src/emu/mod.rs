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
mod history;
mod mouse;
mod render;
mod serialize;
mod titles;

use history::History;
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
#[cfg_attr(test, derive(Default))]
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
    /// Primary history older than the grid's `LIVE_HISTORY` rows.
    history: History,
    scrolled: Scrolled,
    redraw_clear: bool,
    overflow_tail: Option<handler::OverflowTail>,
}

/// Scrollback offered to clients, matching tmux's pane history.
const SCROLLBACK: usize = crate::tmux::SCROLLBACK_LINES as usize;
/// History rows kept in the VT grid as full-width cells. Older rows move to the
/// compact `History` after each feed. The grid can still pull these back when the
/// screen grows taller, up to the largest client height.
const LIVE_HISTORY: usize = crate::shared::protocol::TERMINAL_MAX_ROWS as usize;
/// Rows the grid may hold above `LIVE_HISTORY` while one feed is parsed. Each feed
/// is measured, then its oldest rows move out. Alacritty grows its row buffer in
/// 1000-row steps, so keeping `LIVE_HISTORY + SCROLL_HEADROOM` under 1000 keeps one step.
const SCROLL_HEADROOM: usize = 600;
/// Most row-advancing bytes (LF, VT, FF, ESC) parsed between two measurements, so a
/// burst scrolls fewer rows than the headroom holds.
const FEED_CHUNK_ADVANCES: usize = 256;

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
    const UNMEASURED: u64 =
        (SCROLLBACK + LIVE_HISTORY + SCROLL_HEADROOM + u16::MAX as usize) as u64;

    /// Account for one parsed feed from the primary grid's history before and after.
    /// `None` is the alternate screen, which has no history of its own.
    fn feed(&mut self, before: Option<usize>, after: Option<usize>, reset: bool) {
        let grown = match (before, after) {
            _ if reset => Self::UNMEASURED,
            // The grid stopped growing: rows beyond the headroom were dropped uncounted.
            (Some(_), Some(after)) if after >= LIVE_HISTORY + SCROLL_HEADROOM => Self::UNMEASURED,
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
            scrolling_history: LIVE_HISTORY + SCROLL_HEADROOM,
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
            history: History::new(cols as usize),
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

    fn feed_plain(&mut self, mut bytes: &[u8]) {
        while let Some((chunk, rest)) = bytes.split_at_checked(chunk_end(bytes, self.cols))
            && !chunk.is_empty()
        {
            self.feed_chunk(chunk);
            bytes = rest;
        }
    }

    fn feed_chunk(&mut self, bytes: &[u8]) {
        let mut history_dirty = false;
        let mut history_reset = false;
        let mut history_cleared = false;
        let before = self.primary_history();
        self.parser.advance(
            &mut handler::Mirror {
                term: &mut self.term,
                cache: &mut self.render_cache,
                history_dirty: &mut history_dirty,
                history_reset: &mut history_reset,
                history_cleared: &mut history_cleared,
                redraw_clear: &mut self.redraw_clear,
                overflow_tail: &mut self.overflow_tail,
            },
            bytes,
        );
        self.scrolled
            .feed(before, self.primary_history(), history_reset);
        // Rows that scrolled after the clear are still in the grid; older ones are gone.
        if history_cleared {
            self.history.clear();
        }
        self.trim_history();
        if history_dirty || history_cleared {
            self.history_extent_cache = None;
        }
    }

    /// Primary-screen history rows in the grid; `None` while the alternate grid is active.
    fn primary_history(&self) -> Option<usize> {
        (!self.term.mode().contains(TermMode::ALT_SCREEN)).then(|| self.grid_history())
    }

    /// Move grid history beyond `LIVE_HISTORY` into `history`, restoring the headroom for
    /// the next feed, then hold the whole history at `SCROLLBACK`.
    fn trim_history(&mut self) {
        let Some(rows) = self.primary_history() else {
            return;
        };
        if rows > LIVE_HISTORY {
            self.spill_grid_history(rows, LIVE_HISTORY);
        }
        let before = self.history.rows();
        self.history
            .trim(SCROLLBACK.saturating_sub(rows.min(LIVE_HISTORY)));
        if self.history.rows() != before {
            self.history_extent_cache = None;
        }
    }

    /// Move the oldest of the grid's `rows` history rows into `history`, keeping `keep`.
    fn spill_grid_history(&mut self, rows: usize, keep: usize) {
        // Oldest first: line `-rows` is the top of the grid's history.
        let grid = self.term.grid();
        for row in (keep + 1..=rows).rev() {
            let line = Line(-(i32::try_from(row).unwrap_or(i32::MAX)));
            self.history.push_row(&grid[line][..]);
        }
        let grid = self.term.grid_mut();
        grid.update_history(keep);
        grid.update_history(LIVE_HISTORY + SCROLL_HEADROOM);
        self.history_extent_cache = None;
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

    /// History rows held by the active grid, full width.
    fn grid_history(&self) -> usize {
        self.term
            .total_lines()
            .saturating_sub(self.term.screen_lines())
    }

    /// History rows above the active screen: the grid's plus, on the primary screen,
    /// the compact store's.
    fn history_lines(&self) -> usize {
        self.primary_history()
            .map_or(0, |grid| grid + self.history.rows())
    }

    fn history_extent(&mut self) -> u32 {
        if let Some(extent) = self.history_extent_cache {
            return extent;
        }
        // Inline TUIs can scroll untouched top padding into history while inserting
        // their first header (Codex uses a short DECSTBM region plus a leading LF).
        // Keep the VT grid intact, but don't offer that empty prefix as scrollback.
        // Blank separators after actual text and styled cells remain accessible.
        if self.primary_history().is_some() && self.history.rows() > 0 {
            // The store drops blank rows with nothing older, so its top is never padding.
            let extent = u32::try_from(self.history_lines()).unwrap_or(u32::MAX);
            self.history_extent_cache = Some(extent);
            return extent;
        }
        let blank = Cell::default();
        let mut extent = self.grid_history();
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
        // Alacritty changes the height first, at the old width, pulling grid history down
        // into a taller screen as tmux does; then it reflows the width over history and
        // screen together, and widening merges rows the same way. Both need the grid's
        // history in place, so it stays there. Narrowing can push up to a factor of
        // `old / new` more rows into history: lift the limit for the reflow, so no row is
        // dropped before the spill below moves the excess to the store.
        if cols != self.cols
            && let Some(grid_rows) = self.primary_history()
        {
            let factor = usize::from(self.cols).div_ceil(usize::from(cols.max(1)));
            let reflowed = (grid_rows + usize::from(self.rows.max(rows))) * factor;
            self.term
                .grid_mut()
                .update_history(reflowed + LIVE_HISTORY + SCROLL_HEADROOM);
        }
        self.cols = cols;
        self.rows = rows;
        self.render_cache.invalidate();
        self.history_extent_cache = None;
        self.term.resize(Dims {
            cols: cols as usize,
            rows: rows as usize,
        });
        self.history.set_cols(cols as usize);
        // A bottom-positioned prompt can push blank top padding into history on each
        // shrink, not just the first boot-size negotiation. Discard only an entirely
        // blank history created by this resize. Existing history and displaced text stay.
        let history_after = self.grid_history();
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
        if self.primary_history().is_some() {
            self.term
                .grid_mut()
                .update_history(LIVE_HISTORY + SCROLL_HEADROOM);
        }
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
        let off = off.min(history);
        let (grid, achieved) = if off as usize > self.grid_history() {
            (self.capture_stored_view(off as usize), off)
        } else {
            let off = i32::try_from(off).unwrap_or(i32::MAX);
            let cur = i32::try_from(self.term.grid().display_offset()).unwrap_or(i32::MAX);
            self.term.scroll_display(Scroll::Delta(off - cur));
            let achieved = u32::try_from(self.term.grid().display_offset()).unwrap_or(u32::MAX);
            let grid = self.capture_visible_grid();
            self.term.scroll_display(Scroll::Bottom);
            self.render_cache.invalidate();
            (grid, achieved)
        };
        let title = self.title();
        ScrollSnapshot {
            grid,
            off: achieved,
            history,
            scrolled: self.scrolled.0,
            title,
        }
    }
}
/// The end of the next feed chunk. A chunk grows history by at most one row per
/// row-advancing byte plus one per `cols` bytes of autowrapped text (a byte fills at
/// most one cell), so bounding both keeps the growth inside `SCROLL_HEADROOM`. A cut may
/// split a UTF-8 sequence or an escape: the parser keeps partial state across chunks.
fn chunk_end(bytes: &[u8], cols: u16) -> usize {
    let max_bytes = (SCROLL_HEADROOM - FEED_CHUNK_ADVANCES - 1) * usize::from(cols.max(1));
    let bytes = bytes.get(..max_bytes).unwrap_or(bytes);
    bytes
        .iter()
        .enumerate()
        .filter(|(_, b)| matches!(b, b'\n' | 0x0b | 0x0c | 0x1b))
        .nth(FEED_CHUNK_ADVANCES)
        .map_or(bytes.len(), |(i, _)| i)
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
mod history_tests;
#[cfg(test)]
mod tests;
