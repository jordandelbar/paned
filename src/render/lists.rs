use std::io;

use gpui::{Hsla, point};
use unicode_width::{UnicodeWidthChar as _, UnicodeWidthStr as _};

use super::{
    boxes::{Border, PopupArea},
    canvas::{Canvas, Cell, fit, printable},
    popup::{self, Look},
};
use crate::picker::{Match, Picker};

fn draw_match(
    canvas: &mut Canvas,
    found: &Match,
    room: usize,
    background: Hsla,
) -> io::Result<usize> {
    if room == 0 {
        return Ok(0);
    }
    let mut painted = 0;
    let name_start = found.name.rfind('/').map_or(0, |slash| slash + 1);
    // Narrow panes drop the start of a file's path, never its name. Details after a path are cut
    // off instead.
    let mut excess = if found.details.is_empty() {
        found.name.width().saturating_sub(room)
    } else {
        0
    };
    if excess > 0 {
        excess += 1;
        canvas.print(canvas.colors.text_accent, "…")?;
        painted += 1;
    }
    for (offset, character) in found.name.char_indices() {
        let width = character.width().unwrap_or(0);
        if excess > 0 {
            excess = excess.saturating_sub(width);
            continue;
        }
        if painted + width > room {
            return Ok(painted);
        }
        let foreground = if found.positions.contains(&offset) {
            canvas.colors.text_accent
        } else if offset < name_start {
            canvas.colors.text_muted
        } else {
            canvas.colors.text
        };
        canvas.print(foreground, printable(character).encode_utf8(&mut [0; 4]))?;
        painted += width;
    }
    if !found.name.is_empty() && !found.details.is_empty() {
        let gap = room.saturating_sub(painted).min(2);
        canvas.blank(gap)?;
        painted += gap;
    }
    let room = room.saturating_sub(painted);
    Ok(painted + canvas.text(&found.details, room, background, background)?)
}

/// Every list to choose from: what is typed, the matches below it, and how many there are.
pub fn draw_list(
    canvas: &mut Canvas,
    picker: &mut Picker,
    progress: Option<String>,
) -> io::Result<Cell> {
    let width = picker.width().min(canvas.columns.saturating_sub(4)).max(1);
    let left = canvas.columns.saturating_sub(width + 2) / 2;
    let framed = Picker::frame_rows(canvas.text_rows) > 0;
    // Without a frame it needs two rows, if need be those of the buffer and status lines.
    let top = canvas.bar_rows.min(canvas.rows.saturating_sub(2));
    let typed_row = top + usize::from(framed);
    let list_top = typed_row + 1 + usize::from(framed);
    let rows = picker.rows(canvas.text_rows);
    let first = (picker.selected + 1).saturating_sub(rows);
    let background = canvas.colors.editor_background;
    let border = Border {
        left,
        width,
        background,
        color: canvas.colors.text_muted,
    };

    let typed = if picker.query.is_empty() {
        let look = Look::colored(canvas.colors.text_placeholder);
        popup::text(&picker.placeholder(), look)
    } else {
        popup::text(&picker.query, Look::default())
    };
    if framed {
        border.line(canvas, top, "╭", "", "╮")?;
        border.line(canvas, top + 2, "├", "", "┤")?;
    }
    border.sides(canvas, typed_row, "│", "│")?;
    canvas.start(left + 1, typed_row, background)?;
    canvas.blank(1)?;
    let used = 1 + canvas.text(&typed, width - 1, background, background)?;
    canvas.blank(width - used)?;

    for row in 0..rows {
        let found = picker.matches.get(first + row);
        let selected = found.is_some() && first + row == picker.selected;
        let mut background = background;
        if selected {
            background = background.blend(canvas.colors.element_selected);
        }
        let at = list_top + row;
        border.sides(canvas, at, "│", "│")?;
        canvas.start(left + 1, at, background)?;
        let mark = fit(if selected { "> " } else { "  " }, width);
        canvas.print(canvas.colors.text_accent, &mark)?;
        let mut used = mark.len();
        if let Some(found) = found {
            used += draw_match(canvas, found, width - used, background)?;
        }
        canvas.restyle(background)?;
        canvas.blank(width - used)?;
    }

    let bottom = list_top + rows;
    let mut count = picker.count();
    if let Some(progress) = progress {
        count += &format!("| {progress} ");
    }
    if framed {
        border.line(canvas, bottom, "╰", &fit(&count, width - 1), "╯")?;
    }
    let shown = picker.matches.len().saturating_sub(first).min(rows);
    picker.area = PopupArea {
        columns: left..left + width + 2,
        rows: top..bottom + usize::from(framed),
        ..PopupArea::default()
    };
    picker.list = PopupArea {
        columns: left + 1..left + 1 + width,
        rows: list_top..list_top + shown,
        scrolled: first,
        ..PopupArea::default()
    };
    let typed = picker.query.width().min(width.saturating_sub(2));
    Ok(point(left + 2 + typed, typed_row))
}
