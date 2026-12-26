//! Boxes over the text: docs, errors, completions, comments, key hints and the file's symbols.

use std::{io, ops::Range};

use editor::display_map::ToDisplayPoint;
use gpui::{Context, Hsla, Window, point};
use language::Point;
use unicode_width::UnicodeWidthStr as _;

use super::{
    canvas::{Canvas, Cell, fit},
    popup::{self, Line, Look, Popup},
    rows::{Drawn, Marks},
    view::View,
};
use crate::{
    app::Root,
    picker::{Kind, Match, Outline, Picker},
};

const MAX_WIDTH: usize = 72;
/// Longer boxes scroll.
const MAX_ROWS: usize = 20;

/// Where a box was last drawn, for scrolling and clicking it.
#[derive(Default)]
pub struct PopupArea {
    pub columns: Range<usize>,
    pub rows: Range<usize>,
    /// Half of its lines.
    pub step: usize,
    /// How many lines do not fit. 0 if there is nothing to scroll.
    pub hidden: usize,
    pub scrolled: usize,
}

impl PopupArea {
    pub fn contains(&self, cell: Cell) -> bool {
        self.columns.contains(&cell.x) && self.rows.contains(&cell.y)
    }
}

/// The box at the cursor, with the cell in the text that it belongs to.
fn cursor_popup(
    canvas: &Canvas,
    root: &Root,
    view: &View,
    marks: &Marks,
    drawn: &Drawn,
    cx: &mut Context<Root>,
) -> Option<(Cell, Popup)> {
    let cursor = drawn.cursor?;
    let width = canvas.columns.saturating_sub(4).min(MAX_WIDTH);
    let explained = root.explain.then_some(view.multibuffer_row);
    if let Some(popup) = popup::popup(root.tab().editor.read(cx), explained, width, cx) {
        return Some((cursor, popup));
    }
    // Keeps the line numbers in view.
    let width = width.min(canvas.columns.saturating_sub(view.gutter + 4));
    let lines = marks
        .comments
        .iter()
        .zip(&drawn.cut_comments)
        .filter(|((rows, _), cut)| **cut && !drawn.on_deleted && rows.contains(&view.position.row))
        .flat_map(|((_, comment), _)| popup::wrap(&popup::text(comment, Look::default()), width))
        .collect::<Vec<_>>();
    if lines.is_empty() {
        return None;
    }
    let popup = Popup {
        lines,
        selected: None,
        border: canvas.colors.text_accent,
        cut: false,
    };
    Some((
        point(view.gutter, drawn.line_end.unwrap_or(cursor.y)),
        popup,
    ))
}

/// Draws the box at the cursor and the key hints, unless something is being typed or picked.
pub fn draw_popups(
    canvas: &mut Canvas,
    root: &mut Root,
    view: &View,
    marks: &Marks,
    drawn: &Drawn,
    window: &mut Window,
    cx: &mut Context<Root>,
) -> io::Result<()> {
    let scrolled = std::mem::take(&mut root.popup).scrolled;
    if root.prompt.is_some() || root.picker.is_some() {
        return Ok(());
    }
    if let Some((at, popup)) = cursor_popup(canvas, root, view, marks, drawn, cx) {
        root.popup = draw_popup(canvas, &popup, scrolled, at)?;
    }
    let width = canvas.columns.saturating_sub(4).min(MAX_WIDTH);
    let rows = canvas.text_rows.saturating_sub(2).min(MAX_ROWS);
    if let Some(hints) = root.hint_box(window, width, rows, cx) {
        // In the corner, from the bottom up.
        let corner = point(canvas.columns, canvas.text_rows);
        draw_popup(canvas, &hints, 0, corner)?;
    }
    Ok(())
}

/// Draws below a cell in the text, or above it when there is more room there.
fn draw_popup(
    canvas: &mut Canvas,
    popup: &Popup,
    scrolled: usize,
    at: Cell,
) -> io::Result<PopupArea> {
    let below = canvas.text_rows.saturating_sub(at.y + 1);
    // With no room for more than the border, the text comes first.
    let edge = usize::from(below.max(at.y) > 2);
    let wanted = popup.lines.len().min(MAX_ROWS) + 2 * edge;
    let (top, rows) = if wanted <= below || below >= at.y {
        (at.y + 1, wanted.min(below))
    } else {
        (at.y - wanted.min(at.y), wanted.min(at.y))
    };
    let widths = popup.lines.iter().map(|line| match line {
        Line::Text(text) => popup::width(text),
        Line::Rule => 0,
    });
    let width = (widths.max().unwrap_or(0) + 2)
        .min(canvas.columns.saturating_sub(2 * edge))
        .min(MAX_WIDTH + 2);
    let left = at.x.min(canvas.columns.saturating_sub(width + 2 * edge));
    let (top, rows) = (canvas.bar_rows + top, rows - 2 * edge);
    // A short popup still has to show the selection.
    let hidden = popup.lines.len().saturating_sub(rows);
    let first = popup.selected.map_or(scrolled.min(hidden), |selected| {
        (selected + 1).saturating_sub(rows)
    });
    let area = PopupArea {
        columns: left..left + width + 2 * edge,
        rows: top..top + rows + 2 * edge,
        step: rows.div_ceil(2),
        hidden: if popup.selected.is_none() { hidden } else { 0 },
        scrolled: first,
    };

    let editor = canvas.colors.editor_background;
    let raised = editor.blend(canvas.colors.elevated_surface_background);
    // A cell is all one color, so a background of its own would stick out around the border.
    let background = if edge == 1 { editor } else { raised };
    let border = Border {
        left,
        width,
        background,
        color: popup.border,
    };
    for (row, line) in popup.lines.iter().skip(first).take(rows).enumerate() {
        let mut background = background;
        if popup.selected == Some(first + row) {
            background = background.blend(canvas.colors.element_selected);
        }
        let row = top + edge + row;
        if edge == 1 {
            match line {
                Line::Rule => border.sides(canvas, row, "├", "┤")?,
                Line::Text(_) => border.sides(canvas, row, "│", "│")?,
            }
        }
        canvas.start(left + edge, row, background)?;
        match line {
            Line::Rule => canvas.print(popup.border, &"─".repeat(width))?,
            Line::Text(text) => {
                canvas.blank(1)?;
                let used = 1 + canvas.text(text, width.saturating_sub(1), background, raised)?;
                canvas.restyle(background)?;
                canvas.blank(width - used)?;
            }
        }
    }
    if edge == 1 {
        let more = match popup.selected {
            Some(_) if popup.cut || hidden > 0 => " … ",
            None if first < hidden && width > 12 => " ctrl-d ↓ ",
            None if hidden > 0 && width > 12 => " ctrl-u ↑ ",
            _ => "",
        };
        border.line(canvas, top, "╭", "", "╮")?;
        border.line(canvas, top + rows + 1, "╰", more, "╯")?;
    }
    Ok(area)
}

struct Border {
    left: usize,
    /// Between the sides.
    width: usize,
    background: Hsla,
    color: Hsla,
}

impl Border {
    /// A line across, with a text near its right end.
    fn line(
        &self,
        canvas: &mut Canvas,
        row: usize,
        start: &str,
        text: &str,
        end: &str,
    ) -> io::Result<()> {
        let after = if text.is_empty() { "" } else { "─" };
        let before = self.width.saturating_sub(text.width() + after.width());
        let line = format!("{start}{}{text}{after}{end}", "─".repeat(before));
        canvas.start(self.left, row, self.background)?;
        canvas.print(self.color, &fit(&line, self.width + 2))
    }

    fn sides(&self, canvas: &mut Canvas, row: usize, start: &str, end: &str) -> io::Result<()> {
        for (column, side) in [(self.left, start), (self.left + self.width + 1, end)] {
            canvas.start(column, row, self.background)?;
            canvas.print(self.color, side)?;
        }
        Ok(())
    }
}

/// The border, what is typed, and a line.
pub const SYMBOL_LIST_TOP: usize = 3;

/// How many symbols are listed at once. The code below has to stay in view.
fn symbol_list_rows(count: usize, text_rows: usize) -> usize {
    let room = (text_rows / 2).saturating_sub(SYMBOL_LIST_TOP);
    count.min(12).min(room.max(1))
}

/// Scrolls the code to the symbol that was just selected, below the list.
pub fn preview_symbol(
    root: &mut Root,
    text_rows: usize,
    window: &mut Window,
    cx: &mut Context<Root>,
) {
    let Some(picker) = root.picker.as_mut() else {
        return;
    };
    let Some((point, symbol)) = picker.symbol() else {
        return;
    };
    let row = symbol.rows.start;
    let Kind::Outline(outline) = &mut picker.kind else {
        return;
    };
    if outline.previewed.replace(point) == Some(point) {
        return;
    }
    let covered = symbol_list_rows(outline.symbols.len(), text_rows) + SYMBOL_LIST_TOP + 1;
    root.tab().editor.clone().update(cx, |editor, cx| {
        let snapshot = editor.display_snapshot(cx);
        let multibuffer = snapshot.buffer_snapshot();
        let anchor = multibuffer.as_singleton().and_then(|buffer| {
            multibuffer.anchor_in_buffer(buffer.anchor_before(Point::new(row, 0)))
        });
        let Some(anchor) = anchor else { return };
        let row = ToDisplayPoint::to_display_point(&anchor, &snapshot).row().0 as f64;
        let mut scroll = editor.scroll_position(cx);
        let on_screen = row - scroll.y;
        // Stays in place while the symbol starts in view.
        if on_screen < covered as f64 || on_screen > text_rows as f64 * 0.8 {
            scroll.y = (row - covered as f64).max(0.);
            editor.set_scroll_position(scroll, window, cx);
        }
    });
}

/// Draws the list of symbols over the code, and returns where the cursor goes.
pub fn draw_symbols(
    canvas: &mut Canvas,
    picker: &Picker,
    outline: &Outline,
) -> io::Result<(PopupArea, Cell)> {
    let symbols = outline.symbols.values();
    let widest = symbols.map(|symbol| popup::width(&symbol.text)).max();
    let width = (widest.unwrap_or(0) + 2).clamp(36, 60);
    let width = width.min(canvas.columns.saturating_sub(4)).max(1);
    let left = canvas.columns.saturating_sub(width + 2) / 2;
    let top = canvas.bar_rows;
    // The same height while typing.
    let rows = symbol_list_rows(outline.symbols.len(), canvas.text_rows);
    let first = picker.first_shown(rows as u16 + 1);
    let background = canvas.colors.editor_background;
    let border = Border {
        left,
        width,
        background,
        color: canvas.colors.text_muted,
    };
    let draw = |canvas: &mut Canvas, row: usize, text: &popup::Text, background: Hsla| {
        border.sides(canvas, row, "│", "│")?;
        canvas.start(left + 1, row, background)?;
        canvas.print(border.color, " ")?;
        let used = canvas.text(text, width - 1, background, background)?;
        canvas.restyle(background)?;
        canvas.blank(width - 1 - used)
    };

    border.line(canvas, top, "╭", "", "╮")?;
    let typed = if picker.query.is_empty() {
        let look = Look::colored(canvas.colors.text_placeholder);
        popup::text("Search symbols", look)
    } else {
        popup::text(&picker.query, Look::default())
    };
    draw(canvas, top + 1, &typed, background)?;
    border.line(canvas, top + 2, "├", "", "┤")?;
    for row in 0..rows {
        let point = picker.matches.get(first + row).and_then(Match::point);
        let symbol = point.and_then(|point| outline.symbols.get(&point));
        let mut background = background;
        if symbol.is_some() && first + row == picker.selected {
            background = background.blend(canvas.colors.element_selected);
        }
        let nothing = popup::Text::new();
        let shown = symbol.map_or(&nothing, |symbol| &symbol.text);
        draw(canvas, top + SYMBOL_LIST_TOP + row, shown, background)?;
    }
    let bottom = top + SYMBOL_LIST_TOP + rows;
    let count = picker.count();
    let count = if count.width() + 2 < width {
        &count
    } else {
        ""
    };
    border.line(canvas, bottom, "╰", count, "╯")?;
    let area = PopupArea {
        columns: left..left + width + 2,
        rows: top..bottom + 1,
        step: picker.matches.len().saturating_sub(first).min(rows),
        hidden: 0,
        scrolled: first,
    };
    let typed = picker.query.width().min(width.saturating_sub(2));
    Ok((area, point(left + 2 + typed, top + 1)))
}
