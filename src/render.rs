//! Draws the editor's `DisplaySnapshot` as terminal cells, in place of Zed's `EditorElement`.

use std::{io, ops::Range};

use ::lsp::DiagnosticSeverity;
use buffer_diff::{DiffHunkStatus, DiffHunkStatusKind};
use crossterm::{
    cursor::{Hide, MoveTo, SetCursorStyle, Show},
    queue,
    style::{
        Attribute, Color, Print, SetAttribute, SetBackgroundColor, SetForegroundColor,
        SetUnderlineColor,
    },
    terminal::{self, BeginSynchronizedUpdate, EndSynchronizedUpdate},
};
use editor::{
    DisplayPoint, Editor,
    display_map::{DisplayRow, DisplaySnapshot, ToDisplayPoint},
};
use gpui::{App, Context, FontStyle, FontWeight, Hsla, Rgba, Window};
use language::{CursorShape, LanguageAwareStyling};
use theme::ActiveTheme as _;
use unicode_width::{UnicodeWidthChar as _, UnicodeWidthStr as _};

use crate::{Root, lsp, picker::Picker};

/// Below this many free cells, a diagnostic is not worth starting after the text.
const MIN_DIAGNOSTIC_WIDTH: usize = 24;
const MAX_POPUP_WIDTH: usize = 72;

pub fn vim_mode(editor: &Editor, window: &mut Window, cx: &mut App) -> String {
    editor
        .key_context(window, cx)
        .get("vim_mode")
        .map_or_else(|| "no vim".into(), |mode| mode.to_string())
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

/// Control characters are never forwarded: file contents and names must not drive the terminal.
fn printable(character: char) -> char {
    if character.is_control() {
        '\u{fffd}'
    } else {
        character
    }
}

fn color(color: Hsla) -> Color {
    let Rgba { r, g, b, .. } = color.into();
    let channel = |value: f32| (value.clamp(0., 1.) * 255.).round() as u8;
    Color::Rgb {
        r: channel(r),
        g: channel(g),
        b: channel(b),
    }
}

struct Selection {
    range: Range<(u32, u32)>,
    head: (u32, u32),
}

fn position(point: DisplayPoint) -> (u32, u32) {
    (point.row().0, point.column())
}

/// The width of the change marker and line numbers, in cells.
pub fn gutter(snapshot: &DisplaySnapshot) -> usize {
    let lines = snapshot.buffer_snapshot().max_point().row + 1;
    lines.to_string().len().max(3) + 3
}

// ponytail: repaints every row on each change; diff against the last frame if it shows over ssh.
pub fn frame(root: &mut Root, window: &mut Window, cx: &mut Context<Root>) -> io::Result<Vec<u8>> {
    let (columns, rows) = terminal::size()?;
    let columns = usize::from(columns);
    let bar_rows = root.bar_rows();
    let text_rows = u32::from(rows.saturating_sub(1 + bar_rows));

    if let Some(picker) = &root.picker {
        return picker_frame(picker, columns, rows, cx);
    }

    let editor_entity = root.tab().editor.clone();
    let (snapshot, style, scroll, mode, shape, selections, newest) =
        editor_entity.update(cx, |editor, cx| {
            let snapshot = editor.display_snapshot(cx);
            let mode = vim_mode(editor, window, cx);
            let line_mode = editor.selections.line_mode();
            let on_character = mode == "visual" || mode.starts_with("helix");
            let selections = editor
                .selections
                .all_display(&snapshot)
                .into_iter()
                .map(|selection| {
                    let (start, end) = (position(selection.start), position(selection.end));
                    let mut head = selection.head();
                    // Vim's cursor sits on the last selected character, Zed's sits after it.
                    if on_character && start != end && !selection.reversed {
                        let before = if head.column() > 0 {
                            DisplayPoint::new(head.row(), head.column() - 1)
                        } else {
                            let row = DisplayRow(head.row().0.saturating_sub(1));
                            DisplayPoint::new(row, snapshot.line_len(row))
                        };
                        head = snapshot.clip_point(before, language::Bias::Left);
                    }
                    let range = if line_mode {
                        (start.0, 0)..(end.0, u32::MAX)
                    } else {
                        start..end
                    };
                    Selection {
                        range,
                        head: position(head),
                    }
                })
                .collect::<Vec<_>>();
            let newest = editor.selections.newest_anchor().id;
            let newest = editor
                .selections
                .all_display(&snapshot)
                .iter()
                .position(|selection| selection.id == newest)
                .unwrap_or(0);
            let scroll = editor.scroll_position(cx);
            let shape = editor.cursor_shape();
            let style = editor.style(cx).clone();
            (snapshot, style, scroll, mode, shape, selections, newest)
        });

    let status_colors = cx.theme().status().clone();
    let colors = cx.theme().colors().clone();
    let hunk_color = |kind| match kind {
        DiffHunkStatusKind::Added => status_colors.created,
        DiffHunkStatusKind::Modified => status_colors.modified,
        DiffHunkStatusKind::Deleted => status_colors.deleted,
    };

    let buffer = snapshot.buffer_snapshot();
    let hunks = buffer
        .diff_hunks()
        .map(|hunk| (hunk.row_range.start.0..hunk.row_range.end.0, hunk.status()))
        .collect::<Vec<_>>();
    let hunk_at = |row: u32| -> Option<DiffHunkStatus> {
        hunks
            .iter()
            .find(|(range, _)| range.contains(&row) || (range.is_empty() && range.start == row))
            .map(|(_, status)| *status)
    };

    let first_row = scroll.y.max(0.) as u32;
    let first_column = scroll.x.max(0.) as usize;
    let end_row = (first_row + text_rows).min(snapshot.max_point().row().0 + 1);
    let gutter = gutter(&snapshot);
    let digits = gutter - 3;
    let foreground = style.text.color;
    let background = colors.editor_background;

    let mut out = Vec::with_capacity(16 * 1024);
    queue!(out, BeginSynchronizedUpdate, Hide)?;
    if bar_rows > 0 {
        let labels = root.tab_labels(cx);
        draw_buffer_line(&mut out, &labels, root.active_index(), columns, &colors)?;
    }

    let mut chunks = snapshot
        .highlighted_chunks(
            DisplayRow(first_row)..DisplayRow(end_row),
            LanguageAwareStyling {
                tree_sitter: true,
                diagnostics: true,
            },
            &style,
        )
        .flat_map(|chunk| {
            let highlight = chunk.style.unwrap_or_default();
            chunk
                .text
                .chars()
                .map(move |character| (character, highlight))
        });
    let mut infos = snapshot.row_infos(DisplayRow(first_row));
    let highlight = root.search.as_ref().is_some_and(|search| search.highlight);
    let found = if highlight {
        visible_matches(&root.matches(cx), &snapshot, first_row..end_row)
    } else {
        Vec::new()
    };
    let fresh = visible_matches(&root.fresh(cx), &snapshot, first_row..end_row);
    let mut cursor_cell = None;

    let cursor_row = editor::ToPoint::to_point(
        &editor_entity.read(cx).selections.newest_anchor().head(),
        buffer,
    )
    .row;
    let severity_color = |severity| match severity {
        DiagnosticSeverity::ERROR => status_colors.error,
        DiagnosticSeverity::WARNING => status_colors.warning,
        DiagnosticSeverity::INFORMATION => status_colors.info,
        _ => status_colors.hint,
    };
    let (mut errors, mut warnings) = (0, 0);
    let mut line_diagnostic: Option<(DiagnosticSeverity, String)> = None;
    // Words to mark where the server only reports a point, such as "expected a semicolon".
    let mut marked_words = Vec::<(Range<(u32, u32)>, Hsla)>::new();
    for entry in buffer.diagnostics_in_range(language::Point::zero()..buffer.max_point()) {
        if !entry.diagnostic.is_primary {
            continue;
        }
        let severity = entry.diagnostic.severity;
        errors += usize::from(severity == DiagnosticSeverity::ERROR);
        warnings += usize::from(severity == DiagnosticSeverity::WARNING);
        if severity <= DiagnosticSeverity::WARNING {
            let (start, end) = (entry.range.start, entry.range.end);
            if start.row == end.row && end.column - start.column <= 1 {
                let (word, kind) = buffer.surrounding_word(start, None);
                if kind == Some(language::CharKind::Word) {
                    let display = |at| position(ToDisplayPoint::to_display_point(&at, &snapshot));
                    marked_words.push((
                        display(word.start)..display(word.end),
                        severity_color(severity),
                    ));
                }
            }
        }
        let on_line = (entry.range.start.row..=entry.range.end.row).contains(&cursor_row);
        // Lower values are more severe.
        if on_line
            && line_diagnostic
                .as_ref()
                .is_none_or(|(shown, _)| severity < *shown)
        {
            let message = entry.diagnostic.message.as_str();
            let message = message.lines().next().unwrap_or_default().to_string();
            line_diagnostic = Some((severity, message));
        }
    }

    for screen_row in 0..text_rows {
        let row = first_row + screen_row;
        queue!(
            out,
            MoveTo(0, bar_rows + screen_row as u16),
            SetAttribute(Attribute::Reset),
            SetBackgroundColor(color(background))
        )?;
        if row >= end_row {
            queue!(out, Print(" ".repeat(columns)))?;
            continue;
        }

        let info = infos.next().unwrap_or_default();
        let status = info
            .diff_status
            .or_else(|| info.multibuffer_row.and_then(|row| hunk_at(row.0)));
        let marker = match status {
            None => " ",
            Some(status) if !status.has_secondary_hunk() => "┆",
            Some(status) if status.is_deleted() && info.diff_status.is_none() => "▔",
            Some(_) => "▎",
        };
        let number = info
            .buffer_row
            .filter(|_| !info.diff_status.is_some_and(|status| status.is_deleted()))
            .map_or_else(String::new, |row| (row + 1).to_string());
        let marker_color = status.map_or(background, |status| hunk_color(status.kind));
        queue!(
            out,
            SetForegroundColor(color(marker_color)),
            Print(marker),
            SetForegroundColor(color(colors.editor_line_number)),
            Print(format!(" {number:>digits$} "))
        )?;

        let row_background = info.diff_status.map_or(background, |status| {
            background.blend(hunk_color(status.kind).opacity(0.18))
        });
        let mut byte_column = 0u32;
        let mut cell = 0usize;
        let mut painted = gutter;
        loop {
            let next = chunks.next().filter(|(character, _)| *character != '\n');
            let point = (row, byte_column);
            if let Some(selection) = selections.get(newest)
                && selection.head == point
                && cell >= first_column
            {
                cursor_cell = Some((gutter + cell - first_column, screen_row));
            }
            // Any other problem comes with the text's own style.
            let problem = marked_words
                .iter()
                .find(|(word, _)| word.contains(&point))
                .map(|(_, color)| *color)
                .or_else(|| {
                    let underline = next.as_ref()?.1.underline?;
                    underline.color.filter(|_| underline.wavy)
                });
            let selected = selections
                .iter()
                .any(|selection| selection.range.contains(&point));
            let secondary_cursor = selections
                .iter()
                .enumerate()
                .any(|(index, selection)| index != newest && selection.head == point);
            let mut cell_background = if selected {
                row_background.blend(style.local_player.selection)
            } else if let Some(found) = found.iter().find(|found| found.contains(&point)) {
                let on_cursor = selections
                    .get(newest)
                    .is_some_and(|s| found.contains(&s.head));
                row_background.blend(if on_cursor {
                    colors.search_active_match_background
                } else {
                    colors.search_match_background
                })
            } else if fresh.iter().any(|range| range.contains(&point)) {
                row_background.blend(status_colors.created.opacity(0.3))
            } else {
                row_background
            };
            if secondary_cursor {
                cell_background = style.local_player.cursor;
            }

            let Some((character, highlight)) = next else {
                if painted < columns && (selected || secondary_cursor) {
                    queue!(
                        out,
                        SetAttribute(Attribute::Reset),
                        SetBackgroundColor(color(cell_background)),
                        Print(" ")
                    )?;
                    painted += 1;
                }
                break;
            };
            byte_column += character.len_utf8() as u32;
            let character = printable(character);
            let width = character.width().unwrap_or(0);
            let visible = cell >= first_column && painted + width <= columns;
            cell += width;
            if !visible {
                continue;
            }
            painted += width;
            queue!(
                out,
                SetAttribute(Attribute::Reset),
                SetBackgroundColor(color(cell_background)),
                SetForegroundColor(color(
                    background.blend(highlight.color.unwrap_or(foreground))
                ))
            )?;
            if highlight.font_weight.is_some_and(|w| w >= FontWeight::BOLD) {
                queue!(out, SetAttribute(Attribute::Bold))?;
            }
            if highlight.font_style == Some(FontStyle::Italic) {
                queue!(out, SetAttribute(Attribute::Italic))?;
            }
            if let Some(problem) = problem {
                queue!(
                    out,
                    SetAttribute(Attribute::Undercurled),
                    SetUnderlineColor(color(problem))
                )?;
            } else if highlight.underline.is_some() {
                queue!(out, SetAttribute(Attribute::Underlined))?;
            }
            queue!(out, Print(character))?;
        }
        queue!(
            out,
            SetAttribute(Attribute::Reset),
            SetBackgroundColor(color(row_background))
        )?;
        // The cursor line's diagnostic follows its text when there is room, as in Zed's inline
        // diagnostics, and goes to the status line otherwise.
        if cursor_cell.is_some_and(|(_, y)| y == screen_row)
            && painted + MIN_DIAGNOSTIC_WIDTH <= columns
            && let Some((severity, message)) = line_diagnostic.take()
        {
            let message = fit(&format!("   {message}"), columns - painted);
            queue!(
                out,
                SetForegroundColor(color(severity_color(severity))),
                Print(&message)
            )?;
            painted += message.width();
        }
        queue!(out, Print(" ".repeat(columns.saturating_sub(painted))))?;
    }

    let staged = hunks
        .iter()
        .filter(|(_, status)| !status.has_secondary_hunk())
        .count();
    let dirty = if root.is_dirty(cx) { " [+]" } else { "" };
    let name = root.tab().name(&root.search_root);
    let diagnostics = if errors + warnings > 0 {
        format!(" | {errors} errors, {warnings} warnings")
    } else {
        String::new()
    };
    let progress = root
        .server_progress(cx)
        .map_or_else(String::new, |progress| format!(" | {progress}"));
    let found = root
        .match_count(cx)
        .map_or_else(String::new, |count| format!(" | {count}"));
    let mode = if root.follow.is_some() {
        "FOLLOWING".into()
    } else {
        mode.to_uppercase()
    };
    let line = match &root.prompt {
        Some((kind, prompt)) => format!("{}{prompt}", prompt_label(*kind)),
        None if root.notice.is_empty() && line_diagnostic.is_some() => {
            let message = line_diagnostic.map(|(_, message)| message);
            format!(" {} | {}", mode, message.unwrap_or_default())
        }
        None if !root.notice.is_empty() => format!(" {} | {}", mode, root.notice),
        None => {
            let point = editor_entity.update(cx, |editor, cx| buffer_head(editor, cx));
            format!(
                " {} | {name}{dirty} | {}:{}{found} | {} hunks, {staged} staged{diagnostics}{progress}",
                mode,
                point.row + 1,
                point.column + 1,
                hunks.len()
            )
        }
    };
    let line = line
        .chars()
        .map(|character| {
            if character.is_control() {
                ' '
            } else {
                character
            }
        })
        .take(columns)
        .collect::<String>();
    queue!(
        out,
        MoveTo(0, rows.saturating_sub(1)),
        SetAttribute(Attribute::Reset),
        SetBackgroundColor(color(colors.status_bar_background)),
        SetForegroundColor(color(foreground)),
        Print(format!("{line:<columns$}"))
    )?;

    let popup = cursor_cell.and_then(|cell| {
        let width = columns.saturating_sub(4).min(MAX_POPUP_WIDTH);
        Some((cell, lsp::popup(editor_entity.read(cx), width, cx)?))
    });
    if let Some(((x, y), popup)) = popup
        && root.prompt.is_none()
    {
        draw_popup(
            &mut out,
            &popup,
            (x, y),
            bar_rows,
            columns,
            text_rows,
            &colors,
        )?;
    }

    let cursor = match &root.prompt {
        Some((kind, prompt)) => Some((
            prompt_label(*kind).width() + prompt.width(),
            u32::from(rows.saturating_sub(1)),
        )),
        None => cursor_cell.map(|(x, y)| (x, y + u32::from(bar_rows))),
    };
    if let Some((x, y)) = cursor.filter(|(x, _)| *x < columns) {
        let shape = match shape {
            CursorShape::Bar => SetCursorStyle::SteadyBar,
            CursorShape::Underline => SetCursorStyle::SteadyUnderScore,
            CursorShape::Block | CursorShape::Hollow => SetCursorStyle::SteadyBlock,
        };
        queue!(out, MoveTo(x as u16, y as u16), shape, Show)?;
    }
    queue!(out, EndSynchronizedUpdate)?;
    Ok(out)
}

/// Search matches on screen, as display positions.
fn visible_matches(
    matches: &[Range<usize>],
    snapshot: &DisplaySnapshot,
    rows: Range<u32>,
) -> Vec<Range<(u32, u32)>> {
    let multibuffer = snapshot.buffer_snapshot();
    let Some(buffer) = multibuffer.as_singleton() else {
        return Vec::new();
    };
    let lines = snapshot
        .row_infos(DisplayRow(rows.start))
        .take(rows.len())
        .filter(|info| !info.diff_status.is_some_and(|status| status.is_deleted()))
        .filter_map(|info| info.buffer_row)
        .collect::<Vec<_>>();
    let (Some(first), Some(last)) = (lines.iter().min(), lines.iter().max()) else {
        return Vec::new();
    };
    let start = buffer.point_to_offset(language::Point::new(*first, 0));
    let end = buffer.point_to_offset(language::Point::new(*last, buffer.line_len(*last)));
    let display = |at: usize| {
        let anchor = multibuffer.anchor_in_buffer(buffer.anchor_before(at))?;
        Some(position(ToDisplayPoint::to_display_point(
            &anchor, snapshot,
        )))
    };
    matches
        .iter()
        .filter(|found| found.end > start && found.start < end)
        .filter_map(|found| Some(display(found.start)?..display(found.end)?))
        .collect()
}

fn draw_buffer_line(
    out: &mut Vec<u8>,
    labels: &[String],
    active: usize,
    columns: usize,
    colors: &theme::ThemeColors,
) -> io::Result<()> {
    queue!(out, MoveTo(0, 0), SetAttribute(Attribute::Reset))?;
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
        let (background, foreground) = if index == active {
            (colors.tab_active_background, colors.text)
        } else {
            (colors.tab_inactive_background, colors.text_muted)
        };
        let label = fit(&format!(" {label} "), columns - painted);
        painted += label.width();
        queue!(
            out,
            SetBackgroundColor(color(background)),
            SetForegroundColor(color(foreground)),
            SetAttribute(if index == active {
                Attribute::Bold
            } else {
                Attribute::NormalIntensity
            }),
            Print(label)
        )?;
    }
    queue!(
        out,
        SetAttribute(Attribute::Reset),
        SetBackgroundColor(color(colors.tab_bar_background)),
        Print(" ".repeat(columns - painted))
    )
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

/// Draws below the cursor, or above it when there is more room there.
fn draw_popup(
    out: &mut Vec<u8>,
    popup: &lsp::Popup,
    (x, y): (usize, u32),
    bar_rows: u16,
    columns: usize,
    text_rows: u32,
    colors: &theme::ThemeColors,
) -> io::Result<()> {
    let below = text_rows.saturating_sub(y + 1);
    let wanted = popup.lines.len() as u32;
    let (top, rows) = if wanted <= below || below >= y {
        (y + 1, wanted.min(below))
    } else {
        (y - wanted.min(y), wanted.min(y))
    };
    let widest = popup.lines.iter().map(|line| line.width()).max();
    let width = (widest.unwrap_or(0) + 2)
        .min(columns)
        .min(MAX_POPUP_WIDTH + 2);
    let left = x.min(columns - width);
    // A short popup still has to show the selection.
    let first = popup
        .selected
        .map_or(0, |selected| (selected + 1).saturating_sub(rows as usize));
    let background = colors
        .editor_background
        .blend(colors.elevated_surface_background);
    for (row, line) in popup
        .lines
        .iter()
        .skip(first)
        .take(rows as usize)
        .enumerate()
    {
        let background = if popup.selected == Some(first + row) {
            background.blend(colors.element_selected)
        } else {
            background
        };
        let line = fit(&format!(" {line}"), width);
        queue!(
            out,
            MoveTo(left as u16, bar_rows + (top + row as u32) as u16),
            SetAttribute(Attribute::Reset),
            SetBackgroundColor(color(background)),
            SetForegroundColor(color(colors.text)),
            Print(format!("{line}{}", " ".repeat(width - line.width())))
        )?;
    }
    Ok(())
}

/// Makes text safe to print and at most `width` cells wide.
fn fit(text: &str, width: usize) -> String {
    let mut used = 0;
    text.chars()
        .map(|character| {
            if character == '\t' {
                ' '
            } else {
                printable(character)
            }
        })
        .take_while(|character| {
            used += character.width().unwrap_or(0);
            used <= width
        })
        .collect()
}

fn prompt_label(kind: char) -> String {
    if kind == 'r' {
        "rename to: ".into()
    } else if kind == 'p' {
        "search project: ".into()
    } else {
        kind.to_string()
    }
}

fn picker_frame(picker: &Picker, columns: usize, rows: u16, cx: &App) -> io::Result<Vec<u8>> {
    let colors = cx.theme().colors();
    let first = picker.first_shown(rows);
    let mut out = Vec::with_capacity(8 * 1024);
    queue!(out, BeginSynchronizedUpdate, Hide)?;

    for row in 0..usize::from(rows).saturating_sub(1) {
        let index = first + row;
        let selected = index == picker.selected;
        let background = if selected {
            colors.editor_background.blend(colors.element_selected)
        } else {
            colors.editor_background
        };
        queue!(
            out,
            MoveTo(0, row as u16 + 1),
            SetAttribute(Attribute::Reset),
            SetBackgroundColor(color(background)),
            SetForegroundColor(color(colors.text_accent)),
            Print(if selected { "> " } else { "  " })
        )?;
        let mut painted = 2;
        if let Some(found) = picker.matches.get(index) {
            let path = found.name.split("  ").next().unwrap_or_default();
            let name_start = path.rfind('/').map_or(0, |slash| slash + 1);
            // Narrow panes drop the start of a file's path, never its name. Details after a path
            // are cut off instead.
            let mut excess = if path.len() < found.name.len() {
                0
            } else {
                (found.name.width() + 2).saturating_sub(columns)
            };
            if excess > 0 {
                excess += 1;
                queue!(out, Print("…"))?;
                painted += 1;
            }
            for (offset, character) in found.name.char_indices() {
                let width = character.width().unwrap_or(0);
                if excess > 0 {
                    excess = excess.saturating_sub(width);
                    continue;
                }
                if painted + width > columns {
                    break;
                }
                let matched = found.positions.contains(&offset);
                let foreground = if matched {
                    colors.text_accent
                } else if offset < name_start {
                    colors.text_muted
                } else {
                    colors.text
                };
                queue!(
                    out,
                    SetForegroundColor(color(foreground)),
                    Print(printable(character))
                )?;
                painted += width;
            }
        }
        queue!(out, Print(" ".repeat(columns.saturating_sub(painted))))?;
    }

    let line = format!("  {}", picker.query);
    let count = picker.count();
    let padding = columns.saturating_sub(line.width() + count.width());
    let line = format!("{line}{}{count}", " ".repeat(padding));
    let line = line
        .chars()
        .map(printable)
        .take(columns)
        .collect::<String>();
    let cursor = (2 + picker.query.width()).min(columns.saturating_sub(1));
    queue!(
        out,
        MoveTo(0, 0),
        SetAttribute(Attribute::Reset),
        SetBackgroundColor(color(colors.status_bar_background)),
        SetForegroundColor(color(colors.text)),
        Print(line),
        MoveTo(cursor as u16, 0),
        SetCursorStyle::SteadyBar,
        Show,
        EndSynchronizedUpdate
    )?;
    Ok(out)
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
