//! Draws the editor's `DisplaySnapshot` as terminal cells, in place of Zed's `EditorElement`.

mod boxes;
mod canvas;
mod lists;
mod markdown;
pub mod popup;
mod rows;
mod status;
mod view;
mod welcome;

use std::io;

use crossterm::{
    cursor::{Hide, MoveTo, SetCursorStyle, Show},
    queue,
    style::{Attribute, SetAttribute},
    terminal::{BeginSynchronizedUpdate, EndSynchronizedUpdate},
};
use editor::{Editor, display_map::DisplaySnapshot};
use gpui::{App, Context, Window, point};
use language::CursorShape;
use unicode_width::UnicodeWidthStr as _;

pub use boxes::{PopupArea, SYMBOL_LIST_TOP};
pub use canvas::Cell;

use crate::{app::Root, picker::Kind, zed::mode::Mode};
use canvas::{Canvas, fit};
use rows::{Drawn, Marks};
use view::{Problems, View};

// ponytail: repaints every row on each change; diff against the last frame if it shows over ssh.
pub fn frame(root: &mut Root, window: &mut Window, cx: &mut Context<Root>) -> io::Result<Vec<u8>> {
    let mut canvas = Canvas::new(root.bar_rows(), cx)?;
    queue!(canvas.out, BeginSynchronizedUpdate, Hide)?;
    let list = root.picker.as_ref();
    let (cursor, shape) = match list.filter(|list| !matches!(list.kind, Kind::Outline(_))) {
        Some(list) => {
            let progress = match list.kind {
                Kind::Problems => status::server_progress(root, cx),
                _ => None,
            };
            let cursor = lists::draw_list(&mut canvas, list, progress)?;
            (Some(cursor), CursorShape::Bar)
        }
        None => draw_editor(&mut canvas, root, window, cx)?,
    };
    if let Some(cursor) = cursor.filter(|cursor| cursor.x < canvas.columns) {
        let shape = match shape {
            CursorShape::Bar => SetCursorStyle::SteadyBar,
            CursorShape::Underline => SetCursorStyle::SteadyUnderScore,
            CursorShape::Block | CursorShape::Hollow => SetCursorStyle::SteadyBlock,
        };
        let at = MoveTo(cursor.x as u16, cursor.y as u16);
        queue!(canvas.out, at, shape, Show)?;
    }
    queue!(canvas.out, EndSynchronizedUpdate)?;
    Ok(canvas.out)
}

/// Returns the cursor, which is in the text, in the prompt or in the list of symbols.
fn draw_editor(
    canvas: &mut Canvas,
    root: &mut Root,
    window: &mut Window,
    cx: &mut Context<Root>,
) -> io::Result<(Option<Cell>, CursorShape)> {
    boxes::preview_symbol(root, canvas.text_rows, window, cx);
    let editor = root.tab().editor.clone();
    let view = View::new(&editor, canvas.text_rows, window, cx);
    let marks = Marks::new(root, &view, window, cx);
    let mut problems = Problems::new(&view, cx);
    if root.explain {
        // The box has it in full.
        problems.on_line = None;
    }

    if canvas.bar_rows > 0 {
        let labels = root.tabs.labels(&root.search_root, cx);
        draw_buffer_line(canvas, &labels, root.tabs.active())?;
    }
    let empty = root.tab().path.is_none() && view.snapshot.buffer_snapshot().is_empty();
    let drawn = if empty && view.mode != Mode::Insert && !root.session.is_restoring() {
        welcome::draw_welcome(canvas, &root.search_root)?;
        Drawn::default()
    } else {
        rows::draw_rows(canvas, &view, &marks, &problems)?
    };
    let shown = drawn.showed_problem;
    let prompt = status::draw_status_line(canvas, root, &view, &problems, shown, cx)?;
    boxes::draw_popups(canvas, root, &view, &marks, &drawn, window, cx)?;

    let in_text = drawn.cursor.map(|cell| cell + point(0, canvas.bar_rows));
    let mut cursor = prompt.or(in_text);
    if let Some(picker) = root.picker.as_mut()
        && let Kind::Outline(outline) = &picker.kind
    {
        let (area, typed) = boxes::draw_symbols(canvas, picker, outline)?;
        cursor = Some(typed);
        if let Kind::Outline(outline) = &mut picker.kind {
            outline.area = area;
        }
    }
    Ok((cursor, view.shape))
}

/// The newest cursor's position in the file. Expanded hunks add rows to the multibuffer, so its own
/// points do not match file lines.
pub fn buffer_head(editor: &Editor, cx: &App) -> language::Point {
    let snapshot = editor.buffer().read(cx).snapshot(cx);
    let newest = editor.selections.newest_anchor();
    let Some((anchor, buffer)) = snapshot.anchor_to_buffer_anchor(newest.head()) else {
        return Default::default();
    };
    let head = language::ToOffset::to_offset(&anchor, buffer);
    let empty = snapshot
        .anchor_to_buffer_anchor(newest.tail())
        .is_some_and(|(tail, buffer)| language::ToOffset::to_offset(&tail, buffer) == head);
    // The cursor sits on the last selected character, Zed's head after it.
    let on_character = match buffer.reversed_chars_at(head).next() {
        Some(character) if !empty && !newest.reversed => head - character.len_utf8(),
        _ => head,
    };
    buffer.offset_to_point(on_character)
}

/// The width of the change marker and line numbers, in cells.
pub fn gutter(snapshot: &DisplaySnapshot) -> usize {
    let lines = snapshot.buffer_snapshot().max_point().row + 1;
    lines.to_string().len().max(3) + 3
}

/// The newest selection, as positions in the file.
pub fn buffer_selection(editor: &Editor, cx: &App) -> (language::Point, language::Point) {
    let snapshot = editor.buffer().read(cx).snapshot(cx);
    let newest = editor.selections.newest_anchor();
    let point = |anchor| {
        let (anchor, buffer) = snapshot.anchor_to_buffer_anchor(anchor)?;
        Some(language::ToPoint::to_point(&anchor, buffer))
    };
    (
        point(newest.start).unwrap_or_default(),
        point(newest.end).unwrap_or_default(),
    )
}

fn draw_buffer_line(canvas: &mut Canvas, labels: &[String], active: usize) -> io::Result<()> {
    let columns = canvas.columns;
    let widths = labels
        .iter()
        .map(|label| label.width() + 2)
        .collect::<Vec<_>>();
    let mut painted = 0;
    for (index, label) in labels
        .iter()
        .enumerate()
        .skip(first_label(&widths, active, columns))
    {
        let colors = &canvas.colors;
        let (background, foreground, weight) = if index == active {
            (colors.tab_active_background, colors.text, Attribute::Bold)
        } else {
            let weight = Attribute::NormalIntensity;
            (colors.tab_inactive_background, colors.text_muted, weight)
        };
        let label = fit(&format!(" {label} "), columns - painted);
        canvas.start(painted, 0, background)?;
        queue!(canvas.out, SetAttribute(weight))?;
        canvas.print(foreground, &label)?;
        painted += label.width();
    }
    canvas.restyle(canvas.colors.tab_bar_background)?;
    canvas.blank(columns - painted)
}

/// The buffer whose label covers a column.
pub fn label_at(labels: &[String], active: usize, columns: usize, column: usize) -> Option<usize> {
    let widths = labels
        .iter()
        .map(|label| label.width() + 2)
        .collect::<Vec<_>>();
    let mut end = 0;
    (first_label(&widths, active, columns)..labels.len()).find(|index| {
        end += widths[*index];
        column < end
    })
}

/// The first label to draw so that the active one fits.
fn first_label(widths: &[usize], active: usize, columns: usize) -> usize {
    (0..active)
        .find(|first| widths[*first..=active].iter().sum::<usize>() <= columns)
        .unwrap_or(active)
}

#[cfg(test)]
mod tests {
    use super::first_label;

    #[test]
    fn buffer_line_scrolls_to_the_active_buffer() {
        assert_eq!(first_label(&[10, 10, 10], 1, 30), 0);
        assert_eq!(first_label(&[10, 10, 10], 2, 25), 1);
        assert_eq!(first_label(&[10, 40], 1, 25), 1);
    }
}
