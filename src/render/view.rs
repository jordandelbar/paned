//! What the editor shows, worked out before any of it is drawn.

use std::ops::Range;

use ::lsp::DiagnosticSeverity;
use editor::{
    DisplayPoint, Editor, EditorStyle,
    display_map::{DisplayRow, DisplaySnapshot, ToDisplayPoint},
};
use gpui::{App, Entity, Hsla, Window};
use language::{Bias, CharKind, CursorShape, Point};
use theme::ActiveTheme as _;

use crate::{features::problems, zed::mode::Mode};

pub struct Selection {
    range: Range<DisplayPoint>,
    head: DisplayPoint,
    newest: bool,
}

pub struct View {
    pub snapshot: DisplaySnapshot,
    pub style: EditorStyle,
    pub mode: Mode,
    pub shape: CursorShape,
    selections: Vec<Selection>,
    /// The part on screen.
    pub rows: Range<u32>,
    pub first_column: usize,
    /// The width of the change marker and line numbers, in cells.
    pub gutter: usize,
    /// Where the cursor is in the file.
    pub position: Point,
    /// The cursor's row in the multibuffer, which also counts the old lines of open changes.
    pub multibuffer_row: u32,
}

impl View {
    pub fn new(
        editor: &Entity<Editor>,
        text_rows: usize,
        window: &mut Window,
        cx: &mut App,
    ) -> Self {
        editor.update(cx, |editor, cx| {
            let snapshot = editor.display_snapshot(cx);
            let mode = Mode::of(editor, window, cx);
            let selections = selections(editor, &snapshot, mode);
            let scroll = editor.scroll_position(cx);
            let first_row = scroll.y.max(0.) as u32;
            let end_row = snapshot.max_point().row().0 + 1;
            let head = editor.selections.newest_anchor().head();
            let head = editor::ToPoint::to_point(&head, snapshot.buffer_snapshot());
            Self {
                style: editor.style(cx).clone(),
                mode,
                shape: editor.cursor_shape(),
                selections,
                rows: first_row..end_row.min(first_row + text_rows as u32),
                first_column: scroll.x.max(0.) as usize,
                gutter: super::gutter(&snapshot),
                position: super::buffer_head(editor, cx),
                multibuffer_row: head.row,
                snapshot,
            }
        })
    }

    pub fn cursor(&self) -> Option<DisplayPoint> {
        let newest = self.selections.iter().find(|selection| selection.newest);
        newest.map(|selection| selection.head)
    }

    pub fn is_selected(&self, point: DisplayPoint) -> bool {
        self.selections
            .iter()
            .any(|selection| selection.range.contains(&point))
    }

    /// Whether one of the cursors that the terminal does not draw is here.
    pub fn is_other_cursor(&self, point: DisplayPoint) -> bool {
        self.selections
            .iter()
            .any(|selection| !selection.newest && selection.head == point)
    }
}

fn selections(editor: &mut Editor, snapshot: &DisplaySnapshot, mode: Mode) -> Vec<Selection> {
    let line_mode = editor.selections.line_mode();
    let on_character = mode == Mode::Visual || mode.is_helix();
    let all = editor.selections.all_display(snapshot);
    let newest = editor.selections.newest_anchor().id;
    let newest = all.iter().position(|selection| selection.id == newest);
    let newest = newest.unwrap_or(0);
    all.into_iter()
        .enumerate()
        .map(|(index, selection)| {
            let (start, end) = (selection.start, selection.end);
            let mut head = selection.head();
            // Vim's cursor sits on the last selected character, Zed's sits after it.
            if on_character && start != end && !selection.reversed {
                let before = if head.column() > 0 {
                    DisplayPoint::new(head.row(), head.column() - 1)
                } else {
                    let row = DisplayRow(head.row().0.saturating_sub(1));
                    DisplayPoint::new(row, snapshot.line_len(row))
                };
                head = snapshot.clip_point(before, Bias::Left);
            }
            let range = if line_mode {
                DisplayPoint::new(start.row(), 0)..DisplayPoint::new(end.row(), u32::MAX)
            } else {
                start..end
            };
            Selection {
                range,
                head,
                newest: index == newest,
            }
        })
        .collect()
}

/// What language servers say about the file.
#[derive(Default)]
pub struct Problems {
    pub errors: usize,
    pub warnings: usize,
    /// The start of the worst one on the cursor's line.
    pub on_line: Option<(DiagnosticSeverity, String)>,
    /// Words to mark where the server only reports a point, such as "expected a semicolon".
    pub words: Vec<(Range<DisplayPoint>, Hsla)>,
}

impl Problems {
    pub fn new(view: &View, cx: &App) -> Self {
        let mut found = Self::default();
        let buffer = view.snapshot.buffer_snapshot();
        let problems = buffer
            .diagnostics_in_range(Point::zero()..buffer.max_point())
            .filter(|entry| entry.diagnostic.is_primary)
            .collect::<Vec<_>>();
        for entry in &problems {
            let severity = entry.diagnostic.severity;
            let (start, end) = (entry.range.start, entry.range.end);
            if !problems::is_repeat(entry, &problems) {
                found.errors += usize::from(severity == DiagnosticSeverity::ERROR);
                found.warnings += usize::from(severity == DiagnosticSeverity::WARNING);
            }
            // Lower values are more severe.
            if severity <= DiagnosticSeverity::WARNING
                && start.row == end.row
                && end.column - start.column <= 1
                && let (word, Some(CharKind::Word)) = buffer.surrounding_word(start, None)
            {
                let display = |at| ToDisplayPoint::to_display_point(&at, &view.snapshot);
                let color = problems::severity_color(severity, cx.theme().status());
                let word = display(word.start)..display(word.end);
                found.words.push((word, color));
            }
            let shown = found.on_line.as_ref().map(|(shown, _)| *shown);
            if (start.row..=end.row).contains(&view.multibuffer_row)
                && shown.is_none_or(|shown| severity < shown)
            {
                let message = entry.diagnostic.message.as_str();
                let message = message.lines().next().unwrap_or_default();
                found.on_line = Some((severity, message.to_string()));
            }
        }
        found
    }

    pub fn word_color(&self, point: DisplayPoint) -> Option<Hsla> {
        let mut words = self.words.iter();
        let found = words.find(|(word, _)| word.contains(&point));
        found.map(|(_, color)| *color)
    }
}
