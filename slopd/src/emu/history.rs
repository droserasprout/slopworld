//! Compact primary-screen history: the rows that scrolled out of the VT grid's short live
//! history. `SessionEmu` owns the live grid and decides when rows spill here; this store
//! owns them afterwards.
//!
//! Alacritty keeps every history row as a full-width row of 24-byte cells, whatever its
//! content, so a 10,000-row scrollback costs tens of megabytes per session and keeps its
//! widest allocation after narrowing. Here a row costs its text plus one entry per style
//! change. Rows are joined back into logical lines at their wrap points and wrapped to
//! the current width when read, so a resize reflows them as the grid reflows its own.

use std::collections::VecDeque;
use std::sync::Arc;

use alacritty_terminal::term::cell::{Cell, Flags, Hyperlink};
use alacritty_terminal::vte::ansi::Color;

use super::Slot;

/// Cell flags that describe grid layout rather than the glyph; layout is rebuilt on read.
const LAYOUT_FLAGS: Flags = Flags::WRAPLINE
    .union(Flags::WIDE_CHAR_SPACER)
    .union(Flags::LEADING_WIDE_CHAR_SPACER);

pub(super) struct History {
    lines: VecDeque<HistoryLine>,
    cols: usize,
    /// Sum of every line's `rows` at `cols`.
    rows: usize,
}

/// The cells of a run share one style, from `start` to the next run's start.
struct Run {
    start: u32,
    fg: Color,
    bg: Color,
    flags: Flags,
    link: Option<Hyperlink>,
}

/// One logical line: its rows joined at their wrap points, trailing blanks dropped.
struct HistoryLine {
    /// One `char` per cell; a `WIDE_CHAR` cell takes two columns.
    text: String,
    runs: Vec<Run>,
    /// Combining marks by cell index, ascending.
    marks: Vec<(u32, Arc<[char]>)>,
    cells: u32,
    /// Whether any cell is wide, so wrapping must walk the cells.
    wide: bool,
    /// The last spilled row wrapped: the next spilled row continues this line.
    open: bool,
    /// Rows at the store's width.
    rows: u32,
    /// Columns used in the last row at the store's width, so an open line grows
    /// without rewalking its cells.
    col: u32,
}

impl History {
    pub(super) fn new(cols: usize) -> Self {
        Self {
            lines: VecDeque::new(),
            cols: cols.max(1),
            rows: 0,
        }
    }

    pub(super) fn rows(&self) -> usize {
        self.rows
    }

    pub(super) fn clear(&mut self) {
        self.lines.clear();
        self.rows = 0;
    }

    /// Append the oldest row that left the grid. Blank rows with nothing older are dropped:
    /// the history extent never offers that top padding anyway.
    pub(super) fn push_row(&mut self, cells: &[Cell]) {
        let wrapped = cells
            .last()
            .is_some_and(|cell| cell.flags.contains(Flags::WRAPLINE));
        let blank = Cell::default();
        let end = if wrapped {
            cells.len()
        } else {
            cells
                .iter()
                .rposition(|cell| *cell != blank)
                .map_or(0, |i| i + 1)
        };
        let open = self.lines.back().is_some_and(|line| line.open);
        if !open && end == 0 && self.lines.is_empty() {
            return;
        }
        if !open {
            self.lines.push_back(HistoryLine::default());
        }
        let Some(line) = self.lines.back_mut() else {
            return;
        };
        if open {
            self.rows -= line.rows as usize;
        }
        for cell in cells.iter().take(end) {
            if !cell
                .flags
                .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER)
            {
                line.push_cell(cell, self.cols);
            }
        }
        line.open = wrapped;
        // An open line keeps its spare capacity for the rows that continue it.
        if !wrapped {
            line.shrink();
        }
        self.rows += line.rows as usize;
    }

    /// Rewrap every line to a new width.
    pub(super) fn set_cols(&mut self, cols: usize) {
        let cols = cols.max(1);
        if cols == self.cols {
            return;
        }
        self.cols = cols;
        self.rows = 0;
        for line in &mut self.lines {
            line.relayout(cols);
            self.rows += line.rows as usize;
        }
    }

    /// Drop the oldest rows until at most `max_rows` remain.
    pub(super) fn trim(&mut self, max_rows: usize) {
        while self.rows > max_rows {
            let excess = self.rows - max_rows;
            let Some(front) = self.lines.front_mut() else {
                break;
            };
            if front.rows as usize <= excess {
                self.rows -= front.rows as usize;
                self.lines.pop_front();
            } else {
                front.drop_rows(excess, self.cols);
                self.rows -= excess;
            }
        }
    }

    /// `count` rows starting `skip` rows above the newest, oldest first, at the store's width.
    pub(super) fn rows_from_bottom(&self, skip: usize, count: usize) -> Vec<Vec<Slot>> {
        let end = skip + count;
        let mut out = Vec::with_capacity(count);
        let mut below = 0;
        for line in self.lines.iter().rev() {
            if below >= end {
                break;
            }
            let rows = line.rows as usize;
            if below + rows > skip {
                // Row `r` of the line is `below + rows - 1 - r` rows above the newest, so
                // the window `skip..end` covers the line's rows `first..=last`. Both are
                // indexes into this line; `below + rows > skip` keeps `last` in range.
                let first = (below + rows).saturating_sub(end);
                let last = rows - 1 - skip.saturating_sub(below);
                out.extend(line.render(self.cols, first..last + 1).into_iter().rev());
            }
            below += rows;
        }
        out.reverse();
        out
    }

    #[cfg(test)]
    pub(super) fn heap_bytes(&self) -> usize {
        self.lines.capacity() * std::mem::size_of::<HistoryLine>()
            + self
                .lines
                .iter()
                .map(|line| {
                    line.text.capacity()
                        + line.runs.capacity() * std::mem::size_of::<Run>()
                        + line.marks.capacity() * std::mem::size_of::<(u32, Arc<[char]>)>()
                })
                .sum::<usize>()
    }
}

impl Default for HistoryLine {
    fn default() -> Self {
        Self {
            text: String::new(),
            runs: Vec::new(),
            marks: Vec::new(),
            cells: 0,
            wide: false,
            open: false,
            rows: 1,
            col: 0,
        }
    }
}

impl HistoryLine {
    /// Append a cell and place it in the layout at `cols`.
    fn push_cell(&mut self, cell: &Cell, cols: usize) {
        let flags = cell.flags.difference(LAYOUT_FLAGS);
        let link = cell.hyperlink();
        let same_style = self.runs.last().is_some_and(|run| {
            run.fg == cell.fg && run.bg == cell.bg && run.flags == flags && run.link == link
        });
        if !same_style {
            self.runs.push(Run {
                start: self.cells,
                fg: cell.fg,
                bg: cell.bg,
                flags,
                link,
            });
        }
        if let Some(marks) = cell.zerowidth().filter(|marks| !marks.is_empty()) {
            self.marks.push((self.cells, Arc::from(marks)));
        }
        self.wide |= flags.contains(Flags::WIDE_CHAR);
        self.text.push(cell.c);
        self.cells += 1;
        let width = if flags.contains(Flags::WIDE_CHAR) {
            2
        } else {
            1
        };
        self.place(width, cols);
    }

    /// Advance the layout by one cell of `width` columns. A cell that would cross the right
    /// edge starts the next row, as the grid wraps it.
    fn place(&mut self, width: u32, cols: usize) {
        let cols = u32::try_from(cols).unwrap_or(u32::MAX);
        if self.col > 0 && self.col + width > cols {
            self.rows += 1;
            self.col = 0;
        }
        self.col += width;
    }

    /// Recompute `rows` and `col` at a new width.
    fn relayout(&mut self, cols: usize) {
        if self.wide {
            self.rows = 1;
            self.col = 0;
            let widths: Vec<u32> = self
                .cells()
                .map(|(_, _, run)| {
                    if run.flags.contains(Flags::WIDE_CHAR) {
                        2
                    } else {
                        1
                    }
                })
                .collect();
            for width in widths {
                self.place(width, cols);
            }
        } else {
            let cols = u32::try_from(cols).unwrap_or(u32::MAX);
            self.rows = self.cells.div_ceil(cols).max(1);
            self.col = self.cells - (self.rows - 1) * cols;
        }
    }

    fn shrink(&mut self) {
        self.text.shrink_to_fit();
        self.runs.shrink_to_fit();
        self.marks.shrink_to_fit();
    }

    /// Each cell with its index and style, in order.
    fn cells(&self) -> impl Iterator<Item = (u32, char, &Run)> {
        let mut run = 0;
        // Every cell is covered: the first run starts at cell zero.
        self.text.chars().zip(0u32..).filter_map(move |(c, i)| {
            while self.runs.get(run + 1).is_some_and(|next| next.start <= i) {
                run += 1;
            }
            self.runs.get(run).map(|style| (i, c, style))
        })
    }

    /// The first cell of each row at `cols`. A wide cell that would cross the right edge
    /// starts the next row, as the grid wraps it.
    fn row_starts(&self, cols: usize) -> Vec<u32> {
        let mut starts = vec![0];
        let mut col = 0;
        for (i, _, run) in self.cells() {
            let width = if run.flags.contains(Flags::WIDE_CHAR) {
                2
            } else {
                1
            };
            if col > 0 && col + width > cols {
                starts.push(i);
                col = 0;
            }
            col += width;
        }
        starts
    }

    /// The line's rows in `range` at `cols`, top first.
    fn render(&self, cols: usize, range: std::ops::Range<usize>) -> Vec<Vec<Slot>> {
        let starts = self.row_starts(cols);
        let range = range.start.min(starts.len())..range.end.min(starts.len());
        let mut rows: Vec<Vec<Slot>> = range.clone().map(|_| vec![Slot::Blank; cols]).collect();
        let mut row = 0;
        let mut col = 0;
        let mut marks = self.marks.iter().peekable();
        for (i, c, run) in self.cells() {
            if starts.get(row + 1) == Some(&i) {
                row += 1;
                col = 0;
            }
            let mark = marks
                .next_if(|(at, _)| *at == i)
                .map(|(_, marks)| marks.clone());
            let wide = run.flags.contains(Flags::WIDE_CHAR);
            if row >= range.end {
                break;
            }
            if let Some(cells) = row.checked_sub(range.start).and_then(|r| rows.get_mut(r)) {
                if let Some(slot) = cells.get_mut(col) {
                    *slot = Slot::Ch(c, mark, run.fg, run.bg, run.flags, run.link.clone());
                }
                if wide && let Some(slot) = cells.get_mut(col + 1) {
                    *slot = Slot::Spacer;
                }
            }
            col += if wide { 2 } else { 1 };
        }
        rows
    }

    /// Drop the first `count` rows at `cols`; fewer than the line holds. The last row,
    /// and so `col`, is unchanged.
    fn drop_rows(&mut self, count: usize, cols: usize) {
        let start = if self.wide {
            self.row_starts(cols).get(count).copied()
        } else {
            u32::try_from(count * cols).ok()
        };
        let Some(start) = start.filter(|start| *start < self.cells) else {
            return;
        };
        let keep_run = self
            .runs
            .iter()
            .rposition(|run| run.start <= start)
            .unwrap_or(0);
        self.runs.drain(..keep_run);
        for run in &mut self.runs {
            run.start = run.start.saturating_sub(start);
        }
        self.marks.retain(|(at, _)| *at >= start);
        for (at, _) in &mut self.marks {
            *at -= start;
        }
        let bytes = self
            .text
            .char_indices()
            .nth(start as usize)
            .map_or(self.text.len(), |(at, _)| at);
        self.text.drain(..bytes);
        self.cells -= start;
        self.rows = self
            .rows
            .saturating_sub(u32::try_from(count).unwrap_or(u32::MAX));
        if !self.open {
            self.shrink();
        }
    }
}
