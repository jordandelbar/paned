//! Draws the file's lines, with everything that is shown on or after them.

use std::{io, ops::Range};

use buffer_diff::{DiffHunkStatus, DiffHunkStatusKind};
use crossterm::{
    queue,
    style::{Attribute, Print, SetAttribute, SetForegroundColor, SetUnderlineColor},
};
use editor::{
    DisplayPoint, Editor,
    display_map::{DisplayRow, DisplaySnapshot, ToDisplayPoint},
};
use gpui::{Context, FontStyle, FontWeight, HighlightStyle, Hsla, Window, point};
use language::{LanguageAwareStyling, Point};
use multi_buffer::{MultiBufferRow, RowInfo};
use settings::IndentGuideColoring;
use theme::{ActiveTheme as _, StatusColors};
use unicode_width::{UnicodeWidthChar as _, UnicodeWidthStr as _};

use super::{
    canvas::{Canvas, Cell, color, fit, printable},
    view::{Problems, View},
};
use crate::{Root, lsp};

/// Below this many free cells, a diagnostic is not worth starting after the text.
const MIN_DIAGNOSTIC_WIDTH: usize = 24;
/// Room for a comment's icon and "…" after a long line.
const MIN_COMMENT_WIDTH: usize = 5;
const INDENT_GUIDE: char = '▏';

/// What zedlib and Zed add to the text on screen.
pub struct Marks {
    /// Changes since the last commit, by row in the multibuffer.
    hunks: Vec<(Range<u32>, DiffHunkStatus)>,
    guides: Vec<IndentGuide>,
    /// Search matches.
    found: Vec<Range<DisplayPoint>>,
    /// What the last followed change added.
    fresh: Vec<Range<DisplayPoint>>,
    /// With their lines in the file.
    pub comments: Vec<(Range<u32>, String)>,
    /// The lines of the symbol selected in the list.
    symbol: Option<Range<u32>>,
}

impl Marks {
    pub fn new(root: &mut Root, view: &View, window: &mut Window, cx: &mut Context<Root>) -> Self {
        let hunks = view.snapshot.buffer_snapshot().diff_hunks();
        let highlight = root.search.as_ref().is_some_and(|search| search.highlight);
        let found = if highlight {
            visible_matches(&root.matches(cx), view)
        } else {
            Vec::new()
        };
        let symbol = root.picker.as_ref().and_then(|picker| picker.symbol());
        Self {
            hunks: hunks
                .map(|hunk| (hunk.row_range.start.0..hunk.row_range.end.0, hunk.status()))
                .collect(),
            guides: root.tab().editor.clone().update(cx, |editor, cx| {
                indent_guides(editor, &view.snapshot, view.rows.clone(), window, cx)
            }),
            found,
            fresh: visible_matches(&root.fresh(cx), view),
            comments: root.shown_comments(cx),
            symbol: symbol.map(|(_, symbol)| symbol.rows.clone()),
        }
    }

    fn hunk(&self, row: MultiBufferRow) -> Option<DiffHunkStatus> {
        let on_row =
            |rows: &Range<u32>| rows.contains(&row.0) || (rows.is_empty() && rows.start == row.0);
        let found = self.hunks.iter().find(|(rows, _)| on_row(rows));
        found.map(|(_, status)| *status)
    }
}

/// What later parts of the frame need to know about the drawn rows.
#[derive(Default)]
pub struct Drawn {
    /// Where the cursor is in the text's cells, if that is on screen.
    pub cursor: Option<Cell>,
    /// The last row of the cursor's line, as long lines can wrap.
    pub line_end: Option<usize>,
    /// The cursor is on an old line of an open change.
    pub on_deleted: bool,
    /// Which comments did not fit.
    pub cut_comments: Vec<bool>,
    /// The problem on the cursor's line fit after it.
    pub showed_problem: bool,
}

pub fn draw_rows(
    canvas: &mut Canvas,
    view: &View,
    marks: &Marks,
    problems: &Problems,
) -> io::Result<Drawn> {
    let styling = LanguageAwareStyling {
        tree_sitter: true,
        diagnostics: true,
    };
    let rows = DisplayRow(view.rows.start)..DisplayRow(view.rows.end);
    let mut characters = view
        .snapshot
        .highlighted_chunks(rows.clone(), styling, &view.style)
        .flat_map(|chunk| {
            let highlight = chunk.style.unwrap_or_default();
            let characters = chunk.text.chars();
            characters.map(move |character| (character, highlight))
        });
    let mut infos = view.snapshot.row_infos(rows.start).peekable();
    let mut drawn = Drawn {
        cut_comments: vec![true; marks.comments.len()],
        ..Drawn::default()
    };
    for screen_row in 0..canvas.text_rows {
        let background = canvas.colors.editor_background;
        canvas.start(0, canvas.bar_rows + screen_row, background)?;
        let row = view.rows.start + screen_row as u32;
        if row >= view.rows.end {
            canvas.blank(canvas.columns)?;
            continue;
        }
        let info = infos.next().unwrap_or_default();
        let next = infos.peek();
        let wraps = next.is_some_and(|next| next.wrapped_buffer_row.is_some());
        RowPainter {
            row: Row::new(row, screen_row, info, wraps, marks, canvas),
            canvas,
            view,
            marks,
            problems,
            drawn: &mut drawn,
            painted: 0,
        }
        .draw(&mut characters)?;
    }
    Ok(drawn)
}

struct Row {
    /// In the editor, where the first one on screen depends on the scroll position.
    index: DisplayRow,
    on_screen: usize,
    info: RowInfo,
    status: Option<DiffHunkStatus>,
    /// An old line of an open change.
    deleted: bool,
    /// The line in the file whose last part this is, as long lines can wrap.
    ends_line: Option<u32>,
    background: Hsla,
    text_background: Hsla,
}

impl Row {
    fn new(
        index: u32,
        on_screen: usize,
        info: RowInfo,
        wraps: bool,
        marks: &Marks,
        canvas: &Canvas,
    ) -> Self {
        let line = info.buffer_row.or(info.wrapped_buffer_row);
        let deleted = info.diff_status.is_some_and(|status| status.is_deleted());
        let mut background = canvas.colors.editor_background;
        if let (Some(symbol), Some(line)) = (&marks.symbol, line)
            && symbol.contains(&line)
        {
            background = background.blend(canvas.colors.editor_highlighted_line_background);
        }
        Self {
            index: DisplayRow(index),
            on_screen,
            status: info
                .diff_status
                .or_else(|| info.multibuffer_row.and_then(|row| marks.hunk(row))),
            deleted,
            ends_line: line.filter(|_| !deleted && !wraps),
            background,
            text_background: info.diff_status.map_or(background, |status| {
                background.blend(hunk_color(status.kind, &canvas.status).opacity(0.18))
            }),
            info,
        }
    }
}

fn hunk_color(kind: DiffHunkStatusKind, colors: &StatusColors) -> Hsla {
    match kind {
        DiffHunkStatusKind::Added => colors.created,
        DiffHunkStatusKind::Modified => colors.modified,
        DiffHunkStatusKind::Deleted => colors.deleted,
    }
}

struct RowPainter<'a> {
    canvas: &'a mut Canvas,
    view: &'a View,
    marks: &'a Marks,
    problems: &'a Problems,
    drawn: &'a mut Drawn,
    row: Row,
    /// How many cells are done.
    painted: usize,
}

impl RowPainter<'_> {
    fn draw(
        mut self,
        characters: &mut impl Iterator<Item = (char, HighlightStyle)>,
    ) -> io::Result<()> {
        let has_cursor = self.view.cursor().map(|cursor| cursor.row()) == Some(self.row.index);
        self.drawn.on_deleted |= self.row.deleted && has_cursor;
        if self.row.ends_line == Some(self.view.position.row) {
            self.drawn.line_end = Some(self.row.on_screen);
        }
        self.gutter()?;
        // The cursor's line keeps all of its room, as the box shows the comment there.
        let room = if !has_cursor && self.comments().next().is_some() {
            self.canvas.columns.saturating_sub(MIN_COMMENT_WIDTH)
        } else {
            self.canvas.columns
        };
        self.text(characters, room)?;
        self.canvas.restyle(self.row.text_background)?;
        self.rest_of_guides()?;
        self.line_comments()?;
        self.line_problem()?;
        let left = self.canvas.columns.saturating_sub(self.painted);
        self.canvas.blank(left)
    }

    fn gutter(&mut self) -> io::Result<()> {
        let info = &self.row.info;
        let marker = match self.row.status {
            None => " ",
            Some(status) if !status.has_secondary_hunk() => "┆",
            Some(status) if status.is_deleted() && info.diff_status.is_none() => "▔",
            Some(_) => "▎",
        };
        let marker_color = self.row.status.map_or(self.row.background, |status| {
            hunk_color(status.kind, &self.canvas.status)
        });
        let number = info.buffer_row.filter(|_| !self.row.deleted);
        let number = number.map_or_else(String::new, |row| (row + 1).to_string());
        let digits = self.view.gutter - 3;
        self.canvas.restyle(self.row.background)?;
        self.canvas.print(marker_color, marker)?;
        let color = self.canvas.colors.editor_line_number;
        self.canvas.print(color, &format!(" {number:>digits$} "))?;
        self.painted = self.view.gutter;
        Ok(())
    }

    fn text(
        &mut self,
        characters: &mut impl Iterator<Item = (char, HighlightStyle)>,
        room: usize,
    ) -> io::Result<()> {
        let first_column = self.view.first_column;
        let mut column = 0;
        let mut cell = 0;
        loop {
            let next = characters
                .next()
                .filter(|(character, _)| *character != '\n');
            let at = DisplayPoint::new(self.row.index, column);
            if self.view.cursor() == Some(at) && cell >= first_column {
                let cell = self.view.gutter + cell - first_column;
                self.drawn.cursor = Some(point(cell, self.row.on_screen));
            }
            let background = self.background(at);
            let Some((character, highlight)) = next else {
                // Shows that the end of the line is selected too.
                let marked = self.view.is_selected(at) || self.view.is_other_cursor(at);
                if marked && self.painted < self.canvas.columns {
                    self.canvas.restyle(background)?;
                    self.canvas.blank(1)?;
                    self.painted += 1;
                }
                return Ok(());
            };
            column += character.len_utf8() as u32;
            let guide = self.guides().find(|guide| guide.cell == cell);
            let guide = guide.filter(|_| character == ' ').map(|guide| guide.color);
            let character = guide.map_or_else(|| printable(character), |_| INDENT_GUIDE);
            let width = character.width().unwrap_or(0);
            let visible = cell >= first_column && self.painted + width <= room;
            cell += width;
            if !visible {
                continue;
            }
            self.painted += width;
            let foreground = match guide {
                Some(guide) => background.blend(guide),
                None => {
                    let foreground = highlight.color.unwrap_or(self.view.style.text.color);
                    self.row.background.blend(foreground)
                }
            };
            self.canvas.restyle(background)?;
            self.font(at, highlight)?;
            queue!(
                self.canvas.out,
                SetForegroundColor(color(foreground)),
                Print(character)
            )?;
        }
    }

    fn background(&self, at: DisplayPoint) -> Hsla {
        let colors = &self.canvas.colors;
        let player = &self.view.style.local_player;
        let background = self.row.text_background;
        let has = |range: &&Range<DisplayPoint>| range.contains(&at);
        if self.view.is_other_cursor(at) {
            player.cursor
        } else if self.view.is_selected(at) {
            background.blend(player.selection)
        } else if let Some(found) = self.marks.found.iter().find(has) {
            let cursor = self.view.cursor();
            background.blend(if cursor.is_some_and(|cursor| found.contains(&cursor)) {
                colors.search_active_match_background
            } else {
                colors.search_match_background
            })
        } else if self.marks.fresh.iter().any(|range| range.contains(&at)) {
            background.blend(self.canvas.status.created.opacity(0.3))
        } else {
            background
        }
    }

    fn font(&mut self, at: DisplayPoint, highlight: HighlightStyle) -> io::Result<()> {
        let out = &mut self.canvas.out;
        if highlight.font_weight.is_some_and(|w| w >= FontWeight::BOLD) {
            queue!(out, SetAttribute(Attribute::Bold))?;
        }
        if highlight.font_style == Some(FontStyle::Italic) {
            queue!(out, SetAttribute(Attribute::Italic))?;
        }
        let underline = highlight.underline;
        let wavy = underline.filter(|underline| underline.wavy);
        // Most problems come with the text's own style.
        let problem = self
            .problems
            .word_color(at)
            .or(wavy.and_then(|line| line.color));
        if let Some(problem) = problem {
            queue!(
                out,
                SetAttribute(Attribute::Undercurled),
                SetUnderlineColor(color(problem))
            )?;
        } else if underline.is_some() {
            queue!(out, SetAttribute(Attribute::Underlined))?;
        }
        Ok(())
    }

    fn guides(&self) -> impl Iterator<Item = &IndentGuide> + use<'_> {
        self.marks.guides.iter().filter(|guide| {
            guide.rows.contains(&self.row.index.0) && guide.cell >= self.view.first_column
        })
    }

    /// Guides continue through blank lines, which have no spaces to draw them on.
    fn rest_of_guides(&mut self) -> io::Result<()> {
        let guides = self.guides().map(|guide| (guide.cell, guide.color));
        for (cell, color) in guides.collect::<Vec<_>>() {
            let at = self.view.gutter + cell - self.view.first_column;
            if (self.painted..self.canvas.columns).contains(&at) {
                self.canvas.blank(at - self.painted)?;
                let color = self.row.text_background.blend(color);
                self.canvas
                    .print(color, INDENT_GUIDE.encode_utf8(&mut [0; 4]))?;
                self.painted = at + 1;
            }
        }
        Ok(())
    }

    /// The comments that show after this row, with their indexes.
    fn comments(&self) -> impl Iterator<Item = (usize, &'_ str)> + use<'_> {
        let comments = self.marks.comments.iter().enumerate();
        comments
            .filter(|(_, (rows, _))| self.row.ends_line.is_some_and(|line| line + 1 == rows.end))
            .map(|(index, (_, comment))| (index, comment.as_str()))
    }

    fn line_comments(&mut self) -> io::Result<()> {
        let comments = self
            .comments()
            .map(|(index, text)| (index, format!("  {text}")));
        for (index, whole) in comments.collect::<Vec<_>>() {
            let room = self.canvas.columns.saturating_sub(self.painted);
            let cut = whole.width() > room;
            self.drawn.cut_comments[index] = cut;
            let shown = if cut && room >= MIN_COMMENT_WIDTH {
                fit(&whole, room - 1) + "…"
            } else {
                fit(&whole, room)
            };
            self.canvas.print(self.canvas.colors.text_accent, &shown)?;
            self.painted += shown.width();
        }
        Ok(())
    }

    /// The problem on the cursor's line follows its text when there is room, as in Zed's inline
    /// diagnostics, and goes to the status line otherwise.
    fn line_problem(&mut self) -> io::Result<()> {
        let has_cursor = self.drawn.cursor.map(|cell| cell.y) == Some(self.row.on_screen);
        if has_cursor
            && self.painted + MIN_DIAGNOSTIC_WIDTH <= self.canvas.columns
            && let Some((severity, message)) = &self.problems.on_line
        {
            let room = self.canvas.columns - self.painted;
            let message = fit(&format!("   {message}"), room);
            let color = lsp::severity_color(*severity, &self.canvas.status);
            self.canvas.print(color, &message)?;
            self.painted += message.width();
            self.drawn.showed_problem = true;
        }
        Ok(())
    }
}

struct IndentGuide {
    rows: Range<u32>,
    cell: usize,
    color: Hsla,
}

/// The guides Zed would draw on these rows, the cursor's own block in the active color.
// ponytail: ignores `line_width` and `background_coloring`, a cell has one thin line.
fn indent_guides(
    editor: &mut Editor,
    snapshot: &DisplaySnapshot,
    rows: Range<u32>,
    window: &mut Window,
    cx: &mut Context<Editor>,
) -> Vec<IndentGuide> {
    let buffer = snapshot.buffer_snapshot();
    let buffer_row = |row| {
        let point = DisplayPoint::new(DisplayRow(row), 0).to_point(snapshot);
        MultiBufferRow(point.row)
    };
    let visible = buffer_row(rows.start)..buffer_row(rows.end.saturating_sub(1));
    let Some(guides) = editor.indent_guides(visible, snapshot, cx) else {
        return Vec::new();
    };
    let active = editor
        .find_active_indent_guide_indices(&guides, snapshot, window, cx)
        .unwrap_or_default();
    let theme = cx.theme();
    let display_row = |row, column| {
        let point = Point::new(row, column);
        ToDisplayPoint::to_display_point(&point, snapshot).row().0
    };
    let mut guides = guides
        .iter()
        .enumerate()
        .filter_map(|(index, guide)| {
            let active = active.contains(&index);
            let color = match guide.settings.coloring {
                IndentGuideColoring::Disabled => return None,
                IndentGuideColoring::Fixed if active => theme.colors().editor_indent_guide_active,
                IndentGuideColoring::Fixed => theme.colors().editor_indent_guide,
                IndentGuideColoring::IndentAware => theme
                    .accents()
                    .color_for_index(guide.depth)
                    .alpha(if active { 0.4 } else { 0.2 }),
            };
            let end = display_row(guide.end_row.0, buffer.line_len(guide.end_row));
            Some(IndentGuide {
                rows: display_row(guide.start_row.0, 0)..end + 1,
                cell: guide.indent_level() as usize,
                color,
            })
        })
        .collect::<Vec<_>>();
    guides.sort_by_key(|guide| guide.cell);
    guides
}

/// Search matches on screen, as display positions.
fn visible_matches(matches: &[Range<usize>], view: &View) -> Vec<Range<DisplayPoint>> {
    let snapshot = &view.snapshot;
    let multibuffer = snapshot.buffer_snapshot();
    let Some(buffer) = multibuffer.as_singleton() else {
        return Vec::new();
    };
    let lines = snapshot
        .row_infos(DisplayRow(view.rows.start))
        .take(view.rows.len())
        .filter(|info| !info.diff_status.is_some_and(|status| status.is_deleted()))
        .filter_map(|info| info.buffer_row)
        .collect::<Vec<_>>();
    let (Some(first), Some(last)) = (lines.iter().min(), lines.iter().max()) else {
        return Vec::new();
    };
    let start = buffer.point_to_offset(Point::new(*first, 0));
    let end = buffer.point_to_offset(Point::new(*last, buffer.line_len(*last)));
    let display = |at: usize| {
        let anchor = multibuffer.anchor_in_buffer(buffer.anchor_before(at))?;
        Some(ToDisplayPoint::to_display_point(&anchor, snapshot))
    };
    matches
        .iter()
        .filter(|found| found.end > start && found.start < end)
        .filter_map(|found| Some(display(found.start)?..display(found.end)?))
        .collect()
}
