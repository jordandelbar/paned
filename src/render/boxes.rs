use std::{io, ops::Range};

use gpui::{App, Context, Hsla, Window, point};
use unicode_width::UnicodeWidthStr as _;

use super::{
    canvas::{Canvas, Cell, fit},
    markdown::markdown,
    popup::{self, Line, Look, Popup},
    rows::{Drawn, Marks},
    view::View,
};
use crate::{
    app::{Root, prompt::PromptKind},
    features::comments::ShownComment,
};

const MAX_WIDTH: usize = 72;
pub const MAX_ROWS: usize = 20;

#[derive(Default)]
pub struct PopupArea {
    pub columns: Range<usize>,
    pub rows: Range<usize>,
    pub step: usize,
    pub hidden: usize,
    pub scrolled: usize,
}

impl PopupArea {
    pub fn contains(&self, cell: Cell) -> bool {
        self.columns.contains(&cell.x) && self.rows.contains(&cell.y)
    }
}

fn cursor_popup(
    canvas: &Canvas,
    root: &Root,
    view: &View,
    marks: &Marks,
    drawn: &Drawn,
    cx: &mut Context<Root>,
) -> Option<(Cell, Popup, Option<usize>)> {
    let cursor = drawn.cursor?;
    let width = canvas.columns.saturating_sub(4).min(MAX_WIDTH);
    let asking = matches!(
        root.prompt.as_ref().map(|p| p.kind),
        Some(PromptKind::Question)
    );
    let explained = root.explain.then_some(view.multibuffer_row);
    if !asking && let Some(popup) = popup::popup(root.tab().editor.read(cx), explained, width, cx) {
        return Some((cursor, popup, None));
    }
    // Keeps the line numbers in view.
    let width = width.min(canvas.columns.saturating_sub(view.gutter + 4));
    let (file, row) = drawn.cursor_line?;
    // Discussions come after the comments.
    let commenting = root.comments_on_discussion();
    let threads = if commenting {
        root.discussions_to_attach(cx)
    } else {
        root.threads_shown(asking, cx)
    };
    let mut lines = Vec::new();
    let mut start = None;
    for (i, (comment, cut)) in marks.comments.iter().zip(&drawn.cut_comments).enumerate() {
        if comment.file != file || !comment.rows.contains(&row) {
            continue;
        }
        if comment.discussion.is_empty() {
            if *cut {
                lines.extend(popup::wrap(
                    &popup::text(&comment.text, Look::default()),
                    width,
                ));
            }
            continue;
        }
        let thread = i.checked_sub(root.comments.len());
        let Some(number) = threads.iter().position(|shown| Some(*shown) == thread) else {
            continue;
        };
        if !asking && !commenting && row < root.comments.box_line(threads[number], cx).1 {
            continue;
        }
        if !lines.is_empty() {
            lines.push(Line::Rule);
        }
        if threads.len() > 1 {
            let resolved = if comment.resolved { ", resolved" } else { "" };
            let heading = format!("discussion {} of {}{resolved}", number + 1, threads.len());
            let look = Look {
                italic: true,
                ..Look::colored(canvas.colors.text_muted)
            };
            lines.push(Line::Text(popup::text(&heading, look)));
        }
        let (turns, answer) = discussion(comment, width, canvas, cx);
        // While typing a follow-up, the end is what it follows.
        start = Some(
            answer
                .filter(|_| !asking)
                .map_or(usize::MAX, |at| lines.len() + at),
        );
        lines.extend(turns);
    }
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
        start,
    ))
}

/// Also returns the line where the last answer starts, unless it is not there or not parsed yet.
fn discussion(
    comment: &ShownComment,
    width: usize,
    canvas: &Canvas,
    cx: &App,
) -> (Vec<Line>, Option<usize>) {
    let muted = Look::colored(canvas.colors.text_muted);
    let turns = comment.discussion.iter().map(|message| {
        let color = match message.parsed {
            Some(_) => canvas.colors.text_accent,
            None => canvas.colors.text_muted,
        };
        let name = Look {
            bold: true,
            ..Look::colored(color)
        };
        let mut lines = vec![Line::Text(popup::text(&message.speaker, name))];
        let parsed = message
            .parsed
            .as_ref()
            .map(|parsed| markdown(&parsed.read(cx).parsed_markdown_snapshot(), width, true, cx))
            .filter(|lines| !lines.is_empty());
        // An answer is shown as it came until it is parsed.
        lines.extend(parsed.unwrap_or_else(|| {
            let text = message.text.lines();
            text.flat_map(|line| popup::wrap(&popup::with_code(line, Look::default()), width))
                .collect()
        }));
        lines
    });
    let waiting = comment.waiting.iter();
    let waiting = waiting.map(|text| popup::wrap(&popup::text(text, muted), width));
    let turns = turns.chain(waiting).collect::<Vec<_>>();
    let answered = comment.waiting.is_none()
        && comment.discussion.last().is_some_and(|message| {
            let parsed = message.parsed.as_ref();
            parsed.is_some_and(|parsed| !parsed.read(cx).is_parsing())
        });
    let last = turns.last().map_or(0, Vec::len);
    let lines = turns.join(&Line::Rule);
    let start = answered.then(|| lines.len() - last);
    (lines, start)
}

pub fn draw_popups(
    canvas: &mut Canvas,
    root: &mut Root,
    view: &View,
    marks: &Marks,
    drawn: &Drawn,
    window: &mut Window,
    cx: &mut Context<Root>,
) -> io::Result<()> {
    let before = std::mem::take(&mut root.popup);
    let prompt = root.prompt.as_ref().map(|p| p.kind);
    if root.picker.is_some()
        || !(matches!(prompt, None | Some(PromptKind::Question)) || root.comments_on_discussion())
    {
        return Ok(());
    }
    if let Some((at, popup, start)) = cursor_popup(canvas, root, view, marks, drawn, cx) {
        let opens = before.rows.is_empty() || before.scrolled == usize::MAX;
        let scrolled = start.filter(|_| opens).unwrap_or(before.scrolled);
        root.popup = draw_popup(canvas, &popup, scrolled, at, root.control_scrolls())?;
        if scrolled == usize::MAX {
            // Goes to the start of the answer once that is known.
            root.popup.scrolled = scrolled;
        }
    }
    let width = canvas.columns.saturating_sub(4).min(MAX_WIDTH);
    let rows = canvas.text_rows.saturating_sub(2).min(MAX_ROWS);
    if let Some(hints) = root.hint_box(window, width, rows, cx) {
        let corner = point(canvas.columns, canvas.text_rows);
        draw_popup(canvas, &hints, 0, corner, true)?;
    }
    Ok(())
}

fn draw_popup(
    canvas: &mut Canvas,
    popup: &Popup,
    scrolled: usize,
    at: Cell,
    control_scrolls: bool,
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
        let (down, up) = if control_scrolls {
            (" ctrl-d ↓ ", " ctrl-u ↑ ")
        } else {
            (" pgdn ↓ ", " pgup ↑ ")
        };
        let more = match popup.selected {
            Some(_) if popup.cut || hidden > 0 => " … ",
            None if first < hidden && width > 12 => down,
            None if hidden > 0 && width > 12 => up,
            _ => "",
        };
        border.line(canvas, top, "╭", "", "╮")?;
        border.line(canvas, top + rows + 1, "╰", more, "╯")?;
    }
    Ok(area)
}

pub struct Border {
    pub left: usize,
    pub width: usize,
    pub background: Hsla,
    pub color: Hsla,
}

impl Border {
    pub fn line(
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

    pub fn sides(&self, canvas: &mut Canvas, row: usize, start: &str, end: &str) -> io::Result<()> {
        for (column, side) in [(self.left, start), (self.left + self.width + 1, end)] {
            canvas.start(column, row, self.background)?;
            canvas.print(self.color, side)?;
        }
        Ok(())
    }
}
