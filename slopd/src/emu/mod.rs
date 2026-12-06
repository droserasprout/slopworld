//! Each running session has one `SessionEmu` with an `alacritty_terminal` VT engine.
//! It processes raw bytes from tmux control mode and produces lines with SGR colors for the client.

use std::hash::{Hash, Hasher};
use std::sync::{Arc, Mutex};

use alacritty_terminal::event::{Event, EventListener};
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Column, Line, Point};
use alacritty_terminal::term::cell::{Cell, Flags, Hyperlink};
use alacritty_terminal::term::{
    ClipboardType, Config, LineDamageBounds, Term, TermDamage, TermMode,
};
use alacritty_terminal::vte::ansi::{Color, CursorShape, CursorStyle, Processor};

mod text;
pub(crate) use text::{clean_title, strip_sgr};
mod handler;
mod serialize;

use serialize::serialize_row;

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

struct RenderCache {
    cols: u16,
    rows: u16,
    cells: Vec<Vec<Slot>>,
    lines: Vec<Arc<str>>,
    row_hashes: Vec<u64>,
    activity_row_hashes: Vec<u64>,
    content_hash: u64,
    activity_hash: u64,
    display_offset: usize,
    alt_screen: Option<bool>,
    /// `SessionEmu::scrolled` when the rows were read: where they moved by the next one.
    scrolled: u64,
    valid: bool,
}

impl RenderCache {
    fn new() -> Self {
        Self {
            cols: 0,
            rows: 0,
            cells: Vec::new(),
            lines: Vec::new(),
            row_hashes: Vec::new(),
            activity_row_hashes: Vec::new(),
            content_hash: 0,
            activity_hash: 0,
            display_offset: 0,
            alt_screen: None,
            scrolled: 0,
            valid: false,
        }
    }

    fn invalidate(&mut self) {
        self.valid = false;
    }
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

// zsh's terminal-title hook uses tmux's private `ESC k title ESC \` sequence rather than
// OSC 0/2. `vte` deliberately leaves that sequence unhandled, which would otherwise print the
// title into the screen immediately before the command's output.
enum TmuxTitleState {
    Ground,
    Escape,
    Body(Vec<u8>),
    BodyEscape(Vec<u8>),
    ControlString {
        title: Option<Vec<u8>>,
        escape: bool,
    },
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
    pager_prompt: bool,
    overflow_tail: Option<handler::OverflowTail>,
}

const TMUX_TITLE_MAX: usize = 512;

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
            pager_prompt: false,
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

    fn feed_tmux_titles(&mut self, bytes: &[u8]) {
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
                TmuxTitleState::ControlString {
                    title: None,
                    escape: false,
                }
            }
            TmuxTitleState::Escape if byte == 0x1b => {
                plain.push(0x1b);
                TmuxTitleState::Escape
            }
            TmuxTitleState::Escape => {
                plain.extend_from_slice(&[0x1b, byte]);
                TmuxTitleState::Ground
            }
            TmuxTitleState::Body(title) if byte == 0x1b => TmuxTitleState::BodyEscape(title),
            TmuxTitleState::Body(_) if matches!(byte, 0x18 | 0x1a) => TmuxTitleState::Ground,
            TmuxTitleState::Body(mut title) => {
                if title.len() < TMUX_TITLE_MAX {
                    title.push(byte);
                    TmuxTitleState::Body(title)
                } else {
                    recover_tmux_title(plain, &title, &[byte]);
                    TmuxTitleState::Ground
                }
            }
            TmuxTitleState::BodyEscape(title) if byte == b'\\' => {
                self.finish_tmux_title(&title);
                TmuxTitleState::Ground
            }
            TmuxTitleState::BodyEscape(title) if matches!(byte, b'_' | b'^' | b'X' | b'P') => {
                TmuxTitleState::ControlString {
                    title: Some(title),
                    escape: false,
                }
            }
            TmuxTitleState::BodyEscape(_) if matches!(byte, 0x18 | 0x1a) => TmuxTitleState::Ground,
            TmuxTitleState::BodyEscape(mut title) if byte == 0x1b => {
                if title.len() < TMUX_TITLE_MAX {
                    title.push(0x1b);
                    TmuxTitleState::BodyEscape(title)
                } else {
                    recover_tmux_title(plain, &title, &[0x1b, 0x1b]);
                    TmuxTitleState::Ground
                }
            }
            TmuxTitleState::BodyEscape(mut title) => {
                if title.len().saturating_add(2) <= TMUX_TITLE_MAX {
                    title.extend_from_slice(&[0x1b, byte]);
                    TmuxTitleState::Body(title)
                } else {
                    recover_tmux_title(plain, &title, &[0x1b, byte]);
                    TmuxTitleState::Ground
                }
            }
            TmuxTitleState::ControlString { title, escape }
                if (escape && byte == b'\\') || matches!(byte, 0x18 | 0x1a) =>
            {
                title.map_or(TmuxTitleState::Ground, TmuxTitleState::Body)
            }
            // Like tmux, any ESC ends an APC/PM/SOS string: the byte after it starts
            // the next sequence instead of extending a string nothing will terminate.
            TmuxTitleState::ControlString {
                title,
                escape: true,
            } => {
                let resumed = title.map_or(TmuxTitleState::Escape, TmuxTitleState::BodyEscape);
                self.step_tmux_title(resumed, byte, plain)
            }
            TmuxTitleState::ControlString { title, .. } => TmuxTitleState::ControlString {
                title,
                escape: byte == 0x1b,
            },
        }
    }

    /// A pager can clear the viewport before tmux has delivered its replacement rows.
    /// The reader uses this hint to avoid publishing that intermediate screen.
    pub fn take_redraw_clear(&mut self) -> bool {
        std::mem::take(&mut self.redraw_clear)
    }

    /// less finishes a page by clearing the tail of its bottom prompt row.
    /// Only managed pager readers may use this hint to bypass redraw settling.
    pub(crate) fn pager_prompt(&self) -> bool {
        self.pager_prompt
    }

    fn feed_plain(&mut self, bytes: &[u8]) {
        if !bytes.is_empty() {
            self.pager_prompt = false;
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
                    pager_prompt: &mut self.pager_prompt,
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

    fn finish_tmux_title(&mut self, bytes: &[u8]) {
        let title = clean_title(&String::from_utf8_lossy(bytes), TMUX_TITLE_MAX);
        if let Ok(mut side) = self.side.lock() {
            side.title = if title.is_empty() { None } else { Some(title) };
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

    /// Return `None` if the application does not request mouse reports or the requested drag type.
    /// The caller then uses local scrolling or selection.
    pub fn mouse_report(&self, m: &MouseInput) -> Option<Vec<u8>> {
        let mode = self.term.mode();
        if !mode.intersects(TermMode::MOUSE_MODE) {
            return None;
        }
        if matches!(m.action, MouseAction::Drag)
            && !mode.intersects(TermMode::MOUSE_MOTION | TermMode::MOUSE_DRAG)
        {
            return None;
        }

        let sgr = mode.contains(TermMode::SGR_MOUSE);
        let utf8 = mode.contains(TermMode::UTF8_MOUSE);
        let release = matches!(m.action, MouseAction::Release);
        let button = m.button as u32 & 3;
        // The lowest two bits select the button. Bit 5 (32) indicates motion. Wheel codes start at 64.
        let cb: u32 = match m.action {
            MouseAction::WheelUp => 64,
            MouseAction::WheelDown => 65,
            MouseAction::Drag => button + 32,
            MouseAction::Press => button,
            // Legacy can't say which button released, so it reports 3.
            MouseAction::Release => {
                if sgr {
                    button
                } else {
                    3
                }
            }
        };

        let x = m.col as u32 + 1;
        let y = m.row as u32 + 1;
        let mut out = Vec::new();
        if sgr {
            out.extend_from_slice(b"\x1b[<");
            out.extend_from_slice(format!("{cb};{x};{y}").as_bytes());
            out.push(if release { b'm' } else { b'M' });
        } else {
            out.extend_from_slice(b"\x1b[M");
            push_coord(&mut out, cb + 32, utf8);
            push_coord(&mut out, x + 32, utf8);
            push_coord(&mut out, y + 32, utf8);
        }
        Some(out)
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

    fn capture_visible_grid(&self) -> Vec<Vec<Slot>> {
        let cols = self.cols as usize;
        let rows = self.rows as usize;
        let content = self.term.renderable_content();
        let offset = i32::try_from(content.display_offset).unwrap_or(i32::MAX);

        let mut grid: Vec<Vec<Slot>> = (0..rows)
            .map(|_| (0..cols).map(|_| Slot::Blank).collect())
            .collect();

        for ind in content.display_iter {
            let row = ind.point.line.0 + offset;
            let col = ind.point.column.0;
            if row < 0 || col >= cols {
                continue;
            }
            let Ok(row) = usize::try_from(row) else {
                continue;
            };
            if row >= rows {
                continue;
            }
            let cell = ind.cell;
            if let Some(slot) = grid.get_mut(row).and_then(|line| line.get_mut(col)) {
                *slot = slot_from_cell(cell);
            }
        }
        grid
    }

    fn render_frame(&mut self, hide_cursor: bool) -> Frame {
        let damage = match self.term.damage() {
            TermDamage::Full => Damage::Full,
            TermDamage::Partial(bounds) => Damage::Partial(bounds.collect()),
        };
        let rows = self.rows as usize;
        let (offset, display_offset, mode, cursor, alt_screen) = {
            let content = self.term.renderable_content();
            let display_offset = content.display_offset;
            let offset = i32::try_from(display_offset).unwrap_or(i32::MAX);
            let mode = content.mode;
            let cursor = content.cursor;
            let alt_screen = mode.contains(TermMode::ALT_SCREEN);
            (offset, display_offset, mode, cursor, alt_screen)
        };
        let full = matches!(&damage, Damage::Full)
            || !self.render_cache.valid
            || self.render_cache.cols != self.cols
            || self.render_cache.rows != self.rows
            || self.render_cache.display_offset != display_offset
            || self.render_cache.alt_screen != Some(alt_screen)
            || display_offset != 0;

        let (serialized_rows, cells_inspected) = if full {
            crate::perf::count("frame-full-renders", 1);
            (self.rebuild_render_cache(display_offset, alt_screen), 0)
        } else if let Damage::Partial(bounds) = damage {
            self.update_partial_render_cache(bounds, display_offset, alt_screen)
        } else {
            (0, 0)
        };
        if serialized_rows > 0 {
            crate::perf::count("frame-rows-serialized", serialized_rows);
        }
        if cells_inspected > 0 {
            crate::perf::count("frame-cells-inspected", cells_inspected);
        }
        self.term.reset_damage();

        let crow = cursor.point.line.0 + offset;
        let hidden = hide_cursor
            || cursor.shape == CursorShape::Hidden
            || !mode.contains(TermMode::SHOW_CURSOR)
            || crow < 0
            || usize::try_from(crow).map_or(true, |crow| crow >= rows);
        let (cx, cy) = if hidden {
            (0u16, self.rows)
        } else {
            (
                u16::try_from(cursor.point.column.0).unwrap_or(self.cols),
                u16::try_from(crow).unwrap_or_default(),
            )
        };

        let cursor_shape = match cursor.shape {
            CursorShape::Underline => 1,
            CursorShape::Beam => 2,
            _ => 0,
        };

        Frame {
            content_hash: self.render_cache.content_hash,
            activity_hash: self.render_cache.activity_hash,
            lines: self.render_cache.lines.clone(),
            history: self.history_extent(),
            scrolled: self.scrolled.0,
            cx,
            cy,
            cursor_shape,
            cursor_blink: self.term.cursor_style().blinking,
            app_mouse: mode.intersects(TermMode::MOUSE_MODE),
            app_drag: mode.intersects(TermMode::MOUSE_MOTION | TermMode::MOUSE_DRAG),
            alt_screen,
            title: self.title(),
            bell: false,
        }
    }

    fn update_partial_render_cache(
        &mut self,
        bounds: Vec<LineDamageBounds>,
        display_offset: usize,
        alt_screen: bool,
    ) -> (u64, u64) {
        crate::perf::count("frame-partial-renders", 1);
        let rows = self.rows as usize;
        let cols = self.cols as usize;
        let mut serialized_rows = 0u64;
        let mut cells_inspected = 0u64;
        let mut changed = vec![false; rows];
        for bound in bounds {
            let Some(row) = bound.line.checked_sub(display_offset) else {
                self.render_cache.invalidate();
                break;
            };
            if row >= rows || bound.left >= cols || bound.right >= cols {
                self.render_cache.invalidate();
                break;
            }
            // A write over one half of a wide character updates the other half too,
            // while terminal damage may report only the cell under the cursor. Inspect
            // both neighbors so the cached leading glyph and spacer cannot diverge from
            // the terminal grid.
            let left = bound.left.saturating_sub(1);
            let right = bound.right.saturating_add(1).min(cols - 1);
            for col in left..=right {
                cells_inspected += 1;
                let point = Point::new(
                    Line(
                        i32::try_from(row).unwrap_or(i32::MAX)
                            - i32::try_from(display_offset).unwrap_or(i32::MAX),
                    ),
                    Column(col),
                );
                let current = slot_from_cell(&self.term.grid()[point]);
                let Some(cached_row) = self.render_cache.cells.get_mut(row) else {
                    self.render_cache.invalidate();
                    break;
                };
                let Some(cached_cell) = cached_row.get_mut(col) else {
                    self.render_cache.invalidate();
                    break;
                };
                if *cached_cell != current {
                    *cached_cell = current;
                    if let Some(row_changed) = changed.get_mut(row) {
                        *row_changed = true;
                    } else {
                        self.render_cache.invalidate();
                        break;
                    }
                }
                if !self.render_cache.valid {
                    break;
                }
            }
        }
        if !self.render_cache.valid {
            crate::perf::count("frame-full-renders", 1);
            serialized_rows += self.rebuild_render_cache(display_offset, alt_screen);
        } else {
            for (((row_changed, cells), row_hash), (activity_hash, cached_line)) in changed
                .into_iter()
                .zip(&self.render_cache.cells)
                .zip(&mut self.render_cache.row_hashes)
                .zip(
                    self.render_cache
                        .activity_row_hashes
                        .iter_mut()
                        .zip(&mut self.render_cache.lines),
                )
            {
                if row_changed {
                    let line: Arc<str> = Arc::from(serialize_row(cells));
                    serialized_rows += 1;
                    *row_hash = hash_row(&line);
                    *activity_hash = activity_row_hash(cells);
                    *cached_line = line;
                }
            }
            // Cursor damage can inspect cells without changing a serialized row.
            // Both aggregates still describe the retained rows in that case.
            if serialized_rows > 0 {
                self.render_cache.content_hash = hash_rows(&self.render_cache.row_hashes);
                self.render_cache.activity_hash = hash_rows(&self.render_cache.activity_row_hashes);
            }
            self.render_cache.scrolled = self.scrolled.0;
        }
        (serialized_rows, cells_inspected)
    }

    /// Read every visible row again. Any scroll fully damages the grid, so streaming
    /// output lands here every frame: a row whose cells match a row of the previous
    /// cache, where it moved by the scroll or in place, keeps that row's text, hashes
    /// and `Arc` (so socket deltas match it by pointer) instead of serializing again.
    /// Returns the rows serialized.
    fn rebuild_render_cache(&mut self, display_offset: usize, alt_screen: bool) -> u64 {
        let grid = self.capture_visible_grid();
        let rows = self.rows as usize;
        let previous = std::mem::replace(&mut self.render_cache, RenderCache::new());
        // An invalidated cache may hold cells its rows were not serialized from. Other
        // geometry, a history view or the other screen start afresh.
        let reusable = previous.valid
            && previous.cols == self.cols
            && previous.rows == self.rows
            && previous.display_offset == display_offset
            && previous.alt_screen == Some(alt_screen);
        let moved = usize::try_from(self.scrolled.0.saturating_sub(previous.scrolled))
            .unwrap_or(usize::MAX);
        let mut lines = Vec::with_capacity(rows);
        let mut row_hashes = Vec::with_capacity(rows);
        let mut activity_row_hashes = Vec::with_capacity(rows);
        let mut serialized = 0;
        for (row, cells) in grid.iter().enumerate() {
            let kept = reusable
                .then(|| {
                    [row.checked_add(moved), Some(row)]
                        .into_iter()
                        .flatten()
                        .find(|&old| previous.cells.get(old) == Some(cells))
                })
                .flatten();
            if let Some(old) = kept
                && let (Some(line), Some(&row_hash), Some(&activity)) = (
                    previous.lines.get(old),
                    previous.row_hashes.get(old),
                    previous.activity_row_hashes.get(old),
                )
            {
                lines.push(Arc::clone(line));
                row_hashes.push(row_hash);
                activity_row_hashes.push(activity);
                continue;
            }
            let line: Arc<str> = Arc::from(serialize_row(cells));
            row_hashes.push(hash_row(&line));
            activity_row_hashes.push(activity_row_hash(cells));
            lines.push(line);
            serialized += 1;
        }
        self.render_cache = RenderCache {
            cols: self.cols,
            rows: self.rows,
            activity_hash: hash_rows(&activity_row_hashes),
            activity_row_hashes,
            cells: grid,
            lines,
            content_hash: hash_rows(&row_hashes),
            row_hashes,
            display_offset,
            alt_screen: Some(alt_screen),
            scrolled: self.scrolled.0,
            valid: true,
        };
        serialized
    }
}

/// Serialize captured rows for a history reply without calculating live-frame hashes.
pub(crate) fn serialize_grid_rows(grid: &[Vec<Slot>]) -> Vec<Arc<str>> {
    grid.iter()
        .map(|row| Arc::from(serialize_row(row)))
        .collect()
}

enum Damage {
    Full,
    Partial(Vec<LineDamageBounds>),
}

fn slot_from_cell(cell: &Cell) -> Slot {
    if cell.flags.contains(Flags::WIDE_CHAR_SPACER) {
        Slot::Spacer
    } else {
        Slot::Ch(
            cell.c,
            cell.zerowidth()
                .filter(|marks| !marks.is_empty())
                .map(Arc::from),
            cell.fg,
            cell.bg,
            cell.flags,
            cell.hyperlink(),
        )
    }
}

// Codex's prompt particles are single-dot Braille glyphs in near-background gray.
// They arrive as ordinary cell writes, not cursor events. Normalize only that narrow
// decoration for activity. The presentation hash and rendered rows remain lossless.
fn activity_row_hash(row: &[Slot]) -> u64 {
    let normalized: Vec<Slot> = row
        .iter()
        .map(|slot| match slot {
            Slot::Ch(c, marks, fg, bg, flags, link)
                if link.is_none()
                    && marks.is_none()
                    && flags.difference(Flags::WRAPLINE).is_empty()
                    && (*c == ' ' || faint_particle(*c, *fg, *bg)) =>
            {
                Slot::Ch(
                    ' ',
                    None,
                    Color::Named(alacritty_terminal::vte::ansi::NamedColor::Foreground),
                    *bg,
                    Flags::empty(),
                    None,
                )
            }
            _ => slot.clone(),
        })
        .collect();
    hash_row(&Arc::from(serialize_row(&normalized)))
}

fn faint_particle(c: char, fg: Color, bg: Color) -> bool {
    // Live captures used gray 13..28 against gray 30. Keep the tolerance below
    // one tenth of the channel range. Normal high-contrast Braille remains text.
    let dot = (c as u32).wrapping_sub(0x2800);
    if dot > 0x80 || !dot.is_power_of_two() {
        return false;
    }
    match (fg, bg) {
        (Color::Spec(fg), Color::Spec(bg)) => {
            fg.r == fg.g
                && fg.g == fg.b
                && bg.r == bg.g
                && bg.g == bg.b
                && fg.r.abs_diff(bg.r) <= 24
        }
        _ => false,
    }
}

fn hash_row(row: &Arc<str>) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    row.hash(&mut h);
    h.finish()
}

fn hash_rows(rows: &[u64]) -> u64 {
    let _perf = crate::perf::timer("frame-hash");
    let mut h = std::collections::hash_map::DefaultHasher::new();
    rows.hash(&mut h);
    h.finish()
}

pub(crate) fn benchmark_content_hash(lines: &[Arc<str>]) -> u64 {
    let row_hashes = lines.iter().map(hash_row).collect::<Vec<_>>();
    hash_rows(&row_hashes)
}

fn recover_tmux_title(plain: &mut Vec<u8>, title: &[u8], suffix: &[u8]) {
    // A malformed private title must not turn into a permanent output sink. Give the bytes
    // back to the ordinary VT parser, matching the behavior before ESC-k support was added.
    plain.extend_from_slice(b"\x1bk");
    plain.extend_from_slice(title);
    plain.extend_from_slice(suffix);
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

/// `button` is 0/1/2 = left/mid/right for press/release/drag, ignored for the
/// wheel.
pub enum MouseAction {
    Press,
    Release,
    Drag,
    WheelUp,
    WheelDown,
}

impl MouseAction {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "press" => Some(Self::Press),
            "release" => Some(Self::Release),
            "drag" => Some(Self::Drag),
            "wheelup" => Some(Self::WheelUp),
            "wheeldown" => Some(Self::WheelDown),
            _ => None,
        }
    }
}

pub struct MouseInput {
    pub action: MouseAction,
    pub button: u8,
    pub col: u16,
    pub row: u16,
}

/// Legacy/UTF-8 coordinate byte: raw, or a UTF-8 char past 127 under 1005.
fn push_coord(out: &mut Vec<u8>, v: u32, utf8: bool) {
    if utf8
        && v > 127
        && let Some(c) = char::from_u32(v)
    {
        let mut buf = [0u8; 4];
        out.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
        return;
    }
    out.push(v.min(255) as u8);
}

#[cfg(test)]
mod tests;
