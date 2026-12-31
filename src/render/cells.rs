//! Zed's editor gives every character the same width, unlike the terminal. This is where its
//! columns, which count characters, become cells on the screen and back.

use editor::{
    DisplayPoint, Editor,
    display_map::{DisplayRow, DisplaySnapshot},
};
use gpui::{Context, Window, px};
use unicode_width::UnicodeWidthChar as _;

use super::{canvas::printable, view};
use crate::{app::CELL_WIDTH, zed::mode::Mode};

pub fn width(character: char) -> usize {
    printable(character).width().unwrap_or(0)
}

/// How many characters the editor thinks there is room for.
pub fn editor_columns(window: &Window) -> usize {
    (window.viewport_size().width / px(CELL_WIDTH)).round() as usize
}

pub fn first_character(editor: &Editor, cx: &mut Context<Editor>) -> usize {
    editor.scroll_position(cx).x.max(0.) as usize
}

fn widths(snapshot: &DisplaySnapshot, row: DisplayRow) -> impl Iterator<Item = usize> {
    let chunks = (row <= snapshot.max_point().row()).then(|| snapshot.text_chunks(row));
    let characters = chunks.into_iter().flatten().flat_map(str::chars);
    characters
        .take_while(|character| *character != '\n')
        .map(width)
}

/// The cell at the left edge, for all rows. The editor scrolls to where the cursor's row would fit
/// if all characters were narrow, so that row decides.
pub fn first_cell(
    editor: &mut Editor,
    snapshot: &DisplaySnapshot,
    window: &mut Window,
    cx: &mut Context<Editor>,
) -> usize {
    let scrolled = first_character(editor, cx);
    let mode = Mode::of(editor, window, cx);
    let Some(cursor) = view::cursor(&view::selections(editor, snapshot, mode)) else {
        return scrolled;
    };
    let widths = widths(snapshot, cursor.row()).collect::<Vec<_>>();
    first_cell_of(
        &widths,
        characters_before(snapshot, cursor),
        scrolled,
        editor_columns(window),
    )
}

fn characters_before(snapshot: &DisplaySnapshot, at: DisplayPoint) -> usize {
    let mut bytes = 0;
    let characters = snapshot.text_chunks(at.row()).flat_map(str::chars);
    characters
        .take_while(|character| {
            bytes += character.len_utf8() as u32;
            bytes <= at.column()
        })
        .count()
}

fn first_cell_of(widths: &[usize], cursor: usize, scrolled: usize, columns: usize) -> usize {
    // Past the end of the row there are only blank cells.
    let cells = |characters: usize| {
        let known = characters.min(widths.len());
        widths[..known].iter().sum::<usize>() + characters - known
    };
    let first = cells(scrolled);
    // Out of the editor's view someone scrolled away from the cursor, which may stay out of sight.
    if (scrolled..scrolled + columns).contains(&cursor) {
        first.max(cells(cursor + 1).saturating_sub(columns))
    } else {
        first
    }
}

/// The character that covers a cell, or the end of the row.
pub fn character_at(snapshot: &DisplaySnapshot, row: DisplayRow, cell: usize) -> usize {
    let mut end = 0;
    widths(snapshot, row)
        .take_while(|width| {
            end += width;
            end <= cell
        })
        .count()
}

#[cfg(test)]
mod tests {
    use super::first_cell_of;

    #[test]
    fn keeps_the_cursor_in_view() {
        let narrow = [1; 100];
        assert_eq!(first_cell_of(&narrow, 5, 0, 40), 0);
        assert_eq!(first_cell_of(&narrow, 99, 61, 40), 61);
        assert_eq!(first_cell_of(&narrow, 100, 61, 40), 61);
        let wide = [2; 100];
        assert_eq!(first_cell_of(&wide, 19, 0, 40), 0);
        assert_eq!(first_cell_of(&wide, 20, 0, 40), 2);
        assert_eq!(first_cell_of(&wide, 100, 61, 40), 161);
        // Scrolled away from the cursor, and past the end of its row.
        assert_eq!(first_cell_of(&wide, 0, 10, 40), 20);
        assert_eq!(first_cell_of(&wide, 0, 110, 40), 210);
    }
}
