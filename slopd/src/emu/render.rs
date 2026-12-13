//! Live frames from the VT grid. `RenderCache` keeps each visible row's cells, serialized
//! text and hashes, so a frame reserializes only damaged rows and keeps unchanged rows' `Arc`s.

use std::hash::{Hash, Hasher};
use std::sync::Arc;

use alacritty_terminal::index::{Column, Line, Point};
use alacritty_terminal::term::cell::{Cell, Flags};
use alacritty_terminal::term::{LineDamageBounds, TermDamage, TermMode};
use alacritty_terminal::vte::ansi::{Color, CursorShape};

use super::serialize::serialize_row;
use super::{Frame, SessionEmu, Slot};

pub(super) struct RenderCache {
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
    scrolled: u64,
    valid: bool,
}

impl RenderCache {
    pub(super) fn new() -> Self {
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

    pub(super) fn invalidate(&mut self) {
        self.valid = false;
    }
}

impl SessionEmu {
    pub(super) fn capture_visible_grid(&self) -> Vec<Vec<Slot>> {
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

    /// The screen `off` rows above the live bottom, reaching past the grid's history into
    /// the compact store. The grid stays at its live position.
    pub(super) fn capture_stored_view(&self, off: usize) -> Vec<Vec<Slot>> {
        let cols = self.cols as usize;
        let rows = self.rows as usize;
        let grid_history = self.grid_history();
        // Rows above the newest stored row: `off` less the grid's history, minus one per row
        // the screen shows below the store.
        let stored_bottom = off - grid_history;
        let stored = stored_bottom.min(rows);
        let mut view = self
            .history
            .rows_from_bottom(stored_bottom - stored, stored);
        // The grid rows below: its whole history, then the top of the screen.
        let grid = self.term.grid();
        let top = -(i32::try_from(grid_history).unwrap_or(i32::MAX));
        let shown = i32::try_from(rows - stored).unwrap_or(i32::MAX);
        for line in top..top + shown {
            let row = &grid[Line(line)];
            view.push(
                (0..cols)
                    .map(|col| slot_from_cell(&row[Column(col)]))
                    .collect(),
            );
        }
        view
    }

    pub(super) fn render_frame(&mut self, hide_cursor: bool) -> Frame {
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

    /// Rows matching their scrolled or unmoved predecessor keep its `Arc`, which socket
    /// deltas compare by pointer. Returns the rows serialized.
    fn rebuild_render_cache(&mut self, display_offset: usize, alt_screen: bool) -> u64 {
        let grid = self.capture_visible_grid();
        let rows = self.rows as usize;
        let previous = std::mem::replace(&mut self.render_cache, RenderCache::new());
        // An invalidated cache may hold cells its rows were not serialized from.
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
pub(super) fn activity_row_hash(row: &[Slot]) -> u64 {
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

pub(super) fn hash_rows(rows: &[u64]) -> u64 {
    let _perf = crate::perf::timer("frame-hash");
    let mut h = std::collections::hash_map::DefaultHasher::new();
    rows.hash(&mut h);
    h.finish()
}

pub(crate) fn benchmark_content_hash(lines: &[Arc<str>]) -> u64 {
    let row_hashes = lines.iter().map(hash_row).collect::<Vec<_>>();
    hash_rows(&row_hashes)
}
