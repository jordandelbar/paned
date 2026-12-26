//! Lists that take the whole screen, such as the files to open.

use std::io;

use gpui::{Hsla, point};
use unicode_width::{UnicodeWidthChar as _, UnicodeWidthStr as _};

use super::canvas::{Canvas, Cell, printable};
use crate::picker::{Match, Picker};

/// Draws an entry of a list after `left` cells, and returns where it ends.
fn draw_match(
    canvas: &mut Canvas,
    found: &Match,
    left: usize,
    background: Hsla,
) -> io::Result<usize> {
    let columns = canvas.columns;
    let mut painted = left;
    let name_start = found.name.rfind('/').map_or(0, |slash| slash + 1);
    // Narrow panes drop the start of a file's path, never its name. Details after a path are cut
    // off instead.
    let mut excess = if found.details.is_empty() {
        (left + found.name.width()).saturating_sub(columns)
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
        if painted + width > columns {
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
        let gap = columns.saturating_sub(painted).min(2);
        canvas.blank(gap)?;
        painted += gap;
    }
    let room = columns.saturating_sub(painted);
    Ok(painted + canvas.text(&found.details, room, background, background)?)
}

/// Returns where the cursor goes.
pub fn draw_list(
    canvas: &mut Canvas,
    picker: &Picker,
    progress: Option<String>,
) -> io::Result<Cell> {
    let columns = canvas.columns;
    let first = picker.first_shown(canvas.rows as u16);
    for row in 0..canvas.rows.saturating_sub(1) {
        let index = first + row;
        let selected = index == picker.selected;
        let mut background = canvas.colors.editor_background;
        if selected {
            background = background.blend(canvas.colors.element_selected);
        }
        canvas.start(0, row + 1, background)?;
        let mark = if selected { "> " } else { "  " };
        canvas.print(canvas.colors.text_accent, mark)?;
        let painted = match picker.matches.get(index) {
            Some(found) => draw_match(canvas, found, mark.len(), background)?,
            None => mark.len(),
        };
        canvas.blank(columns.saturating_sub(painted))?;
    }

    let line = format!("  {}", picker.query);
    let mut count = picker.count();
    if let Some(progress) = progress {
        count += &format!("| {progress} ");
    }
    let padding = columns.saturating_sub(line.width() + count.width());
    let line = format!("{line}{}{count}", " ".repeat(padding));
    let line = line.chars().map(printable).take(columns);
    canvas.start(0, 0, canvas.colors.status_bar_background)?;
    canvas.print(canvas.colors.text, &line.collect::<String>())?;
    let cursor = 2 + picker.query.width();
    Ok(point(cursor.min(columns.saturating_sub(1)), 0))
}
