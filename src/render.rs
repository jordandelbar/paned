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
use multi_buffer::MultiBufferRow;
use settings::IndentGuideColoring;
use theme::ActiveTheme as _;
use unicode_width::{UnicodeWidthChar as _, UnicodeWidthStr as _};

use crate::{
    Root, lsp,
    picker::Picker,
    popup::{self, Line, Look, Popup},
};

/// Below this many free cells, a diagnostic is not worth starting after the text.
const MIN_DIAGNOSTIC_WIDTH: usize = 24;
const MAX_POPUP_WIDTH: usize = 72;
/// Longer boxes scroll.
const MAX_POPUP_ROWS: usize = 20;
/// Room for a comment's icon and "…" after a long line.
const MIN_COMMENT_WIDTH: usize = 5;
const INDENT_GUIDE: char = '▏';

/// Where the box was last drawn, for scrolling it.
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
        let point = language::Point::new(row, column);
        ToDisplayPoint::to_display_point(&point, snapshot).row().0
    };
    guides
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
        .collect()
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

// ponytail: repaints every row on each change; diff against the last frame if it shows over ssh.
pub fn frame(root: &mut Root, window: &mut Window, cx: &mut Context<Root>) -> io::Result<Vec<u8>> {
    let (columns, rows) = terminal::size()?;
    let columns = usize::from(columns);
    let bar_rows = root.bar_rows();
    let text_rows = u32::from(rows.saturating_sub(1 + bar_rows));

    if let Some(picker) = &root.picker
        && picker.symbols.is_empty()
    {
        let progress = picker.problems.then(|| root.server_progress(cx)).flatten();
        return picker_frame(picker, progress, columns, rows, cx);
    }

    let editor_entity = root.tab().editor.clone();
    preview_symbol(root, text_rows, window, cx);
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
    let mut guides = editor_entity.update(cx, |editor, cx| {
        indent_guides(editor, &snapshot, first_row..end_row, window, cx)
    });
    guides.sort_by_key(|guide| guide.cell);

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
    let mut infos = snapshot.row_infos(DisplayRow(first_row)).peekable();
    let highlight = root.search.as_ref().is_some_and(|search| search.highlight);
    let found = if highlight {
        visible_matches(&root.matches(cx), &snapshot, first_row..end_row)
    } else {
        Vec::new()
    };
    let fresh = visible_matches(&root.fresh(cx), &snapshot, first_row..end_row);
    let comments = root.shown_comments(cx);
    let mut cut_comments = vec![true; comments.len()];
    let head_row = selections.get(newest).map(|selection| selection.head.0);
    let head_line = buffer_head(editor_entity.read(cx), cx).row;
    let mut on_deleted = false;
    let mut box_row = None;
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

    if root.explain {
        // The box has it in full.
        line_diagnostic = None;
    }

    let symbol = root.picker.as_ref().and_then(|picker| picker.symbol());
    let symbol_rows = symbol.map(|(_, symbol)| symbol.rows.clone());
    let nothing_open = root.tab().path.is_none() && buffer.is_empty() && mode != "insert";
    let welcome = (nothing_open && !root.restoring).then(|| welcome(&root.search_root, &colors));

    for screen_row in 0..text_rows {
        let row = first_row + screen_row;
        queue!(
            out,
            MoveTo(0, bar_rows + screen_row as u16),
            SetAttribute(Attribute::Reset),
            SetBackgroundColor(color(background))
        )?;
        if let Some(welcome) = &welcome {
            let above = (text_rows as usize).saturating_sub(welcome.len()) / 2;
            let line = (screen_row as usize).checked_sub(above);
            let line = line.and_then(|line| welcome.get(line));
            let left = columns.saturating_sub(WELCOME_WIDTH) / 2;
            queue!(out, Print(" ".repeat(left)))?;
            let used = match line {
                Some(line) => {
                    let backgrounds = (background, background);
                    draw_text(&mut out, line, columns - left, backgrounds, &colors)?
                }
                None => 0,
            };
            queue!(out, Print(" ".repeat(columns - left - used)))?;
            continue;
        }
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
        let line = info.buffer_row.or(info.wrapped_buffer_row);
        let in_symbol = symbol_rows
            .as_ref()
            .is_some_and(|rows| line.is_some_and(|line| rows.contains(&line)));
        let background = if in_symbol {
            background.blend(colors.editor_highlighted_line_background)
        } else {
            background
        };
        queue!(out, SetBackgroundColor(color(background)))?;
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
        let deleted = info.diff_status.is_some_and(|status| status.is_deleted());
        // The line whose last part this is, as long lines can wrap.
        let ended_line = info.buffer_row.or(info.wrapped_buffer_row).filter(|_| {
            !deleted
                && infos
                    .peek()
                    .is_none_or(|next| next.wrapped_buffer_row.is_none())
        });
        if ended_line == Some(head_line) {
            box_row = Some(screen_row);
        }
        let comments = comments
            .iter()
            .enumerate()
            .filter(|(_, (rows, _))| ended_line.is_some_and(|line| line + 1 == rows.end));
        // The cursor's line keeps all of its room, as the box shows the comment there.
        let text_columns = if head_row != Some(row) && comments.clone().next().is_some() {
            columns.saturating_sub(MIN_COMMENT_WIDTH)
        } else {
            columns
        };
        on_deleted |= deleted && head_row == Some(row);
        let mut byte_column = 0u32;
        let mut cell = 0usize;
        let mut painted = gutter;
        let guides = guides
            .iter()
            .filter(|guide| guide.rows.contains(&row) && guide.cell >= first_column)
            .collect::<Vec<_>>();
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
            let guide = guides
                .iter()
                .find(|guide| character == ' ' && guide.cell == cell);
            let character = guide.map_or_else(|| printable(character), |_| INDENT_GUIDE);
            let width = character.width().unwrap_or(0);
            let visible = cell >= first_column && painted + width <= text_columns;
            cell += width;
            if !visible {
                continue;
            }
            painted += width;
            queue!(
                out,
                SetAttribute(Attribute::Reset),
                SetBackgroundColor(color(cell_background)),
                SetForegroundColor(color(match guide {
                    Some(guide) => cell_background.blend(guide.color),
                    None => background.blend(highlight.color.unwrap_or(foreground)),
                }))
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
        // Guides continue through blank lines, which have no spaces to draw them on.
        for guide in guides {
            let at = gutter + guide.cell - first_column;
            if (painted..columns).contains(&at) {
                queue!(
                    out,
                    Print(" ".repeat(at - painted)),
                    SetForegroundColor(color(row_background.blend(guide.color))),
                    Print(INDENT_GUIDE)
                )?;
                painted = at + 1;
            }
        }
        for (index, (_, comment)) in comments {
            let whole = format!("  {comment}");
            let room = columns.saturating_sub(painted);
            cut_comments[index] = whole.width() > room;
            let comment = if cut_comments[index] && room >= MIN_COMMENT_WIDTH {
                fit(&whole, room - 1) + "…"
            } else {
                fit(&whole, room)
            };
            queue!(
                out,
                SetForegroundColor(color(colors.text_accent)),
                Print(&comment)
            )?;
            painted += comment.width();
        }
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

    let dirty = if root.is_dirty(cx) { " [+]" } else { "" };
    let name = root.tab().name(&root.search_root);
    // For the whole project as in Zed. A file from outside it still counts its own.
    let project = root.problem_counts(cx);
    let mut marks = [
        ("💬", root.unsent_comments(), colors.text_accent),
        ("✘", errors.max(project.error_count), status_colors.error),
        (
            "▲",
            warnings.max(project.warning_count),
            status_colors.warning,
        ),
    ]
    .into_iter()
    .filter(|(_, count, _)| *count > 0)
    .map(|(mark, count, mark_color)| (format!("{mark} {count} "), mark_color))
    .collect::<Vec<_>>();
    let mut marks_width = 1 + marks.iter().map(|(mark, _)| mark.width()).sum::<usize>();
    if marks_width > columns / 2 {
        marks.clear();
        marks_width = 0;
    }
    let mut left = columns.saturating_sub(marks_width);
    let progress = root
        .server_progress(cx)
        .map_or_else(String::new, |progress| format!(" | {progress}"));
    let found = root
        .match_count(cx)
        .map_or_else(String::new, |count| format!(" | {count}"));
    let mode = if root.follow.is_some() {
        "FOLLOWING".into()
    } else {
        mode.trim_start_matches("helix_").to_uppercase()
    };
    let line = match &root.prompt {
        Some((kind, prompt)) => visible_prompt(*kind, prompt, left),
        None if root.notice.is_empty() && line_diagnostic.is_some() => {
            let message = line_diagnostic.map(|(_, message)| message);
            format!(" {} | {}", mode, message.unwrap_or_default())
        }
        None if !root.notice.is_empty() => format!(" {} | {}", mode, root.notice),
        None => {
            let point = editor_entity.update(cx, |editor, cx| buffer_head(editor, cx));
            format!(
                " {} | {name}{dirty} | {}:{}{found}{progress}",
                mode,
                point.row + 1,
                point.column + 1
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
        .collect::<String>();
    // A message is only there until the next key, so it may cover the counts.
    if root.prompt.is_none() && !root.notice.is_empty() && line.width() > left {
        marks.clear();
        left = columns;
    }
    let line = fit(&line, left);
    let padding = " ".repeat(columns.min(left + 1) - line.width());
    queue!(
        out,
        MoveTo(0, rows.saturating_sub(1)),
        SetAttribute(Attribute::Reset),
        SetBackgroundColor(color(colors.status_bar_background)),
        SetForegroundColor(color(foreground)),
        Print(format!("{line}{padding}"))
    )?;
    for (mark, mark_color) in marks {
        queue!(out, SetForegroundColor(color(mark_color)), Print(mark))?;
    }

    let explained = root.explain.then_some(cursor_row);
    let popup = cursor_cell.and_then(|cell| {
        let width = columns.saturating_sub(4).min(MAX_POPUP_WIDTH);
        if let Some(popup) = lsp::popup(editor_entity.read(cx), explained, width, cx) {
            return Some((cell, popup));
        }
        // Keeps the line numbers in view.
        let width = width.min(columns.saturating_sub(gutter + 4));
        let lines = comments
            .iter()
            .zip(cut_comments)
            .filter(|((rows, _), cut)| *cut && !on_deleted && rows.contains(&head_line))
            .flat_map(|((_, comment), _)| {
                popup::wrap(&popup::text(comment, Look::default()), width)
            })
            .collect::<Vec<_>>();
        let popup = Popup {
            lines,
            selected: None,
            border: colors.text_accent,
            cut: false,
        };
        (!popup.lines.is_empty()).then_some(((gutter, box_row.unwrap_or(cell.1)), popup))
    });
    let shown = popup.filter(|_| root.prompt.is_none() && root.picker.is_none());
    if shown.is_none() {
        root.popup = PopupArea::default();
    }
    if let Some(((x, y), popup)) = shown {
        root.popup = draw_popup(
            &mut out,
            &popup,
            root.popup.scrolled,
            (x, y),
            bar_rows,
            (columns, text_rows),
            &colors,
        )?;
    }

    if root.prompt.is_none() && root.picker.is_none() {
        let width = columns.saturating_sub(4).min(MAX_POPUP_WIDTH);
        let room = (text_rows as usize).saturating_sub(2).min(MAX_POPUP_ROWS);
        if let Some(hints) = root.hints(window, width, room, cx) {
            // In the corner, from the bottom up.
            draw_popup(
                &mut out,
                &hints,
                0,
                (columns, text_rows),
                bar_rows,
                (columns, text_rows),
                &colors,
            )?;
        }
    }

    let mut cursor = match &root.prompt {
        Some((kind, prompt)) => Some((
            visible_prompt(*kind, prompt, left).width(),
            u32::from(rows.saturating_sub(1)),
        )),
        None => cursor_cell.map(|(x, y)| (x, y + u32::from(bar_rows))),
    };
    if let Some(picker) = root.picker.as_mut() {
        cursor = Some(draw_symbols(
            &mut out, picker, bar_rows, columns, text_rows, &colors,
        )?);
    }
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

/// Draws at most `width` cells of text, and returns how many it took. Code gets its own background.
fn draw_text(
    out: &mut Vec<u8>,
    text: &popup::Text,
    width: usize,
    (background, raised): (Hsla, Hsla),
    colors: &theme::ThemeColors,
) -> io::Result<usize> {
    let mut used = 0;
    for (character, look) in text {
        let character = printable(*character);
        let cells = character.width().unwrap_or(0);
        if used + cells > width {
            break;
        }
        used += cells;
        let behind = if look.code { raised } else { background };
        queue!(
            out,
            SetAttribute(Attribute::Reset),
            SetBackgroundColor(color(behind)),
            SetForegroundColor(color(background.blend(look.color.unwrap_or(colors.text))))
        )?;
        if look.bold {
            queue!(out, SetAttribute(Attribute::Bold))?;
        }
        if look.italic {
            queue!(out, SetAttribute(Attribute::Italic))?;
        }
        queue!(out, Print(character))?;
    }
    Ok(used)
}

/// The border, what is typed, and a line.
pub const SYMBOL_LIST_TOP: usize = 3;

/// How many symbols are listed at once. The code below has to stay in view.
fn symbol_list_rows(count: usize, text_rows: u32) -> usize {
    let room = (text_rows as usize / 2).saturating_sub(SYMBOL_LIST_TOP);
    count.min(12).min(room.max(1))
}

/// Scrolls the code to the symbol that was just selected, below the list.
fn preview_symbol(root: &mut Root, text_rows: u32, window: &mut Window, cx: &mut Context<Root>) {
    let Some(picker) = root.picker.as_mut() else {
        return;
    };
    let Some((point, symbol)) = picker.symbol() else {
        return;
    };
    if picker.previewed == Some(point) {
        return;
    }
    let row = symbol.rows.start;
    let covered = symbol_list_rows(picker.symbols.len(), text_rows) + SYMBOL_LIST_TOP + 1;
    picker.previewed = Some(point);
    root.tab().editor.clone().update(cx, |editor, cx| {
        let snapshot = editor.display_snapshot(cx);
        let multibuffer = snapshot.buffer_snapshot();
        let anchor = multibuffer.as_singleton().and_then(|buffer| {
            multibuffer.anchor_in_buffer(buffer.anchor_before(language::Point::new(row, 0)))
        });
        let Some(anchor) = anchor else { return };
        let row = position(ToDisplayPoint::to_display_point(&anchor, &snapshot)).0 as f64;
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
fn draw_symbols(
    out: &mut Vec<u8>,
    picker: &mut Picker,
    bar_rows: u16,
    columns: usize,
    text_rows: u32,
    colors: &theme::ThemeColors,
) -> io::Result<(usize, u32)> {
    let widest = picker
        .symbols
        .values()
        .map(|symbol| popup::width(&symbol.text));
    let width = (widest.max().unwrap_or(0) + 2).clamp(36, 60);
    let width = width.min(columns.saturating_sub(4)).max(1);
    let left = columns.saturating_sub(width + 2) / 2;
    let top = usize::from(bar_rows);
    // The same height while typing.
    let rows = symbol_list_rows(picker.symbols.len(), text_rows);
    let first = picker.first_shown(rows as u16 + 1);
    let (background, border) = (colors.editor_background, colors.text_muted);
    let line = |out: &mut Vec<u8>, row: usize, start: &str, end: &str| {
        queue!(
            out,
            MoveTo(left as u16, (top + row) as u16),
            SetAttribute(Attribute::Reset),
            SetBackgroundColor(color(background)),
            SetForegroundColor(color(border)),
            Print(format!("{start}{}{end}", "─".repeat(width)))
        )
    };
    let text = |out: &mut Vec<u8>, row: usize, text: &popup::Text, background: Hsla| {
        let edge = |out: &mut Vec<u8>, column: usize| {
            queue!(
                out,
                MoveTo(column as u16, (top + row) as u16),
                SetAttribute(Attribute::Reset),
                SetBackgroundColor(color(colors.editor_background)),
                SetForegroundColor(color(border)),
                Print("│")
            )
        };
        edge(out, left)?;
        queue!(out, SetBackgroundColor(color(background)), Print(" "))?;
        let used = draw_text(out, text, width - 1, (background, background), colors)?;
        queue!(
            out,
            SetAttribute(Attribute::Reset),
            SetBackgroundColor(color(background)),
            Print(" ".repeat(width - 1 - used))
        )?;
        edge(out, left + width + 1)
    };

    line(out, 0, "╭", "╮")?;
    let typed = if picker.query.is_empty() {
        let color = Some(colors.text_placeholder);
        popup::text(
            "Search symbols",
            Look {
                color,
                ..Look::default()
            },
        )
    } else {
        popup::text(&picker.query, Look::default())
    };
    text(out, 1, &typed, background)?;
    line(out, 2, "├", "┤")?;
    for row in 0..rows {
        let found = picker.matches.get(first + row);
        let point = found.and_then(|found| found.location.as_ref()?.1);
        let symbol = point.and_then(|point| picker.symbols.get(&point));
        let selected = symbol.is_some() && first + row == picker.selected;
        let background = if selected {
            background.blend(colors.element_selected)
        } else {
            background
        };
        let nothing = popup::Text::new();
        let shown = symbol.map_or(&nothing, |symbol| &symbol.text);
        text(out, SYMBOL_LIST_TOP + row, shown, background)?;
    }
    let bottom = SYMBOL_LIST_TOP + rows;
    line(out, bottom, "╰", "╯")?;
    let count = picker.count();
    if count.width() + 2 < width {
        let column = left + width - count.width();
        queue!(
            out,
            MoveTo(column as u16, (top + bottom) as u16),
            Print(count)
        )?;
    }
    picker.area = PopupArea {
        columns: left..left + width + 2,
        rows: top..top + bottom + 1,
        step: picker.matches.len().saturating_sub(first).min(rows),
        hidden: 0,
        scrolled: first,
    };
    let typed = picker.query.width().min(width.saturating_sub(2));
    Ok((left + 2 + typed, top as u32 + 1))
}

const WELCOME_WIDTH: usize = 46;

/// What to do next, shown while no file is open.
fn welcome(folder: &std::path::Path, colors: &theme::ThemeColors) -> Vec<popup::Text> {
    let muted = Look {
        color: Some(colors.text_muted),
        ..Look::default()
    };
    let key = Look {
        color: Some(colors.text_accent),
        ..Look::default()
    };
    let title = Look {
        bold: true,
        ..Look::default()
    };
    let home = std::env::home_dir().and_then(|home| folder.strip_prefix(home).ok());
    let folder = home.map_or_else(
        || folder.display().to_string(),
        |inside| format!("~/{}", inside.display()),
    );
    let mut lines = vec![popup::text("zedlib", title), popup::text(&folder, muted)];
    let sections = [
        (
            "GET STARTED",
            &[
                ("Find a file", "space f"),
                ("Search the project", "space /"),
                ("See what changed", "space g"),
                ("List errors and warnings", "space e"),
                ("Follow an agent's changes", "space F"),
            ][..],
        ),
        (
            "IN A FILE",
            &[
                ("Go to a symbol, in the project", "space s, space S"),
                ("Docs, or the full error", "space k, space d"),
                ("Comment for the agent, send", "space m, space M"),
                ("Save, quit", ":w, :q"),
            ][..],
        ),
    ];
    for (name, entries) in sections {
        let rule = "─".repeat(WELCOME_WIDTH - name.width() - 1);
        lines.push(popup::Text::new());
        lines.push(popup::text(&format!("{name} {rule}"), muted));
        for (label, keys) in entries {
            let room = " ".repeat(WELCOME_WIDTH - label.width() - keys.width());
            let mut line = popup::text(&format!("{label}{room}"), Look::default());
            line.extend(popup::text(keys, key));
            lines.push(line);
        }
    }
    lines
}

/// Draws below the cursor, or above it when there is more room there.
fn draw_popup(
    out: &mut Vec<u8>,
    popup: &Popup,
    scrolled: usize,
    (x, y): (usize, u32),
    bar_rows: u16,
    (columns, text_rows): (usize, u32),
    colors: &theme::ThemeColors,
) -> io::Result<PopupArea> {
    let below = text_rows.saturating_sub(y + 1);
    // With no room for more than the border, the text comes first.
    let edge = usize::from(below.max(y) > 2);
    let wanted = (popup.lines.len().min(MAX_POPUP_ROWS) + 2 * edge) as u32;
    let (top, rows) = if wanted <= below || below >= y {
        (y + 1, wanted.min(below))
    } else {
        (y - wanted.min(y), wanted.min(y))
    };
    let widths = popup.lines.iter().map(|line| match line {
        Line::Text(text) => popup::width(text),
        Line::Rule => 0,
    });
    let width = (widths.max().unwrap_or(0) + 2)
        .min(columns.saturating_sub(2 * edge))
        .min(MAX_POPUP_WIDTH + 2);
    let left = x.min(columns.saturating_sub(width + 2 * edge));
    let (top, rows) = (top as usize, rows as usize - 2 * edge);
    // A short popup still has to show the selection.
    let hidden = popup.lines.len().saturating_sub(rows);
    let first = popup.selected.map_or(scrolled.min(hidden), |selected| {
        (selected + 1).saturating_sub(rows)
    });
    let raised = colors
        .editor_background
        .blend(colors.elevated_surface_background);
    // A cell is all one color, so a background of its own would stick out around the border.
    let background = if edge == 1 {
        colors.editor_background
    } else {
        raised
    };
    let at = |column: usize, row: usize| MoveTo(column as u16, bar_rows + row as u16);
    for (row, line) in popup.lines.iter().skip(first).take(rows).enumerate() {
        let background = if popup.selected == Some(first + row) {
            background.blend(colors.element_selected)
        } else {
            background
        };
        queue!(
            out,
            at(left + edge, top + edge + row),
            SetAttribute(Attribute::Reset),
            SetBackgroundColor(color(background))
        )?;
        let Line::Text(text) = line else {
            queue!(
                out,
                SetForegroundColor(color(popup.border)),
                Print("─".repeat(width))
            )?;
            continue;
        };
        queue!(out, Print(" "))?;
        let used = 1 + draw_text(
            out,
            text,
            width.saturating_sub(1),
            (background, raised),
            colors,
        )?;
        queue!(
            out,
            SetAttribute(Attribute::Reset),
            SetBackgroundColor(color(background)),
            Print(" ".repeat(width - used))
        )?;
    }
    if edge == 1 {
        let across = "─".repeat(width);
        let more = match popup.selected {
            Some(_) if popup.cut || hidden > 0 => " … ",
            None if first < hidden && width > 12 => " ctrl-d ↓ ",
            None if hidden > 0 && width > 12 => " ctrl-u ↑ ",
            _ => "",
        };
        let end = if more.is_empty() { "" } else { "─" };
        let line = "─".repeat(width.saturating_sub(more.width() + end.width()));
        let bottom = format!("╰{line}{more}{end}╯");
        queue!(
            out,
            SetAttribute(Attribute::Reset),
            SetBackgroundColor(color(background)),
            SetForegroundColor(color(popup.border)),
            at(left, top),
            Print(format!("╭{across}╮")),
            at(left, top + rows + 1),
            Print(fit(&bottom, width + 2))
        )?;
        for (row, line) in popup.lines.iter().skip(first).take(rows).enumerate() {
            let (start, end) = match line {
                Line::Rule => ("├", "┤"),
                Line::Text(_) => ("│", "│"),
            };
            let row = top + 1 + row;
            queue!(
                out,
                at(left, row),
                Print(start),
                at(left + width + 1, row),
                Print(end)
            )?;
        }
    }
    Ok(PopupArea {
        columns: left..left + width + 2 * edge,
        rows: usize::from(bar_rows) + top..usize::from(bar_rows) + top + rows + 2 * edge,
        step: rows.div_ceil(2),
        hidden: if popup.selected.is_none() { hidden } else { 0 },
        scrolled: first,
    })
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

/// The prompt with the end of a long text, where the cursor is.
fn visible_prompt(kind: char, prompt: &str, columns: usize) -> String {
    let label = prompt_label(kind);
    let room = columns.saturating_sub(label.width() + 1);
    let mut shown = prompt;
    while shown.width() > room {
        let mut rest = shown.chars();
        rest.next();
        shown = rest.as_str();
    }
    label + shown
}

fn prompt_label(kind: char) -> String {
    if kind == 'r' {
        "rename to: ".into()
    } else if kind == 'c' {
        "💬 ".into()
    } else if kind == 'p' {
        "search project: ".into()
    } else {
        kind.to_string()
    }
}

fn picker_frame(
    picker: &Picker,
    progress: Option<String>,
    columns: usize,
    rows: u16,
    cx: &App,
) -> io::Result<Vec<u8>> {
    let colors = cx.theme().colors();
    let status = cx.theme().status();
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
        let found = picker.matches.get(index);
        if let Some(text) = found.and_then(|found| found.text.as_ref()) {
            let room = columns.saturating_sub(painted);
            painted += draw_text(&mut out, text, room, (background, background), colors)?;
        } else if let Some(found) = found {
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
            let details = &found.name[path.len()..];
            let mut colored = Vec::new();
            for word in details.split(' ').map(|word| word.trim_end_matches(',')) {
                let word_color = match word {
                    "error:" if picker.problems => status.error,
                    "warning:" if picker.problems => status.warning,
                    _ if picker.changes && word.starts_with('+') => status.created,
                    _ if picker.changes && word.starts_with('-') => status.deleted,
                    _ => continue,
                };
                let start = word.as_ptr() as usize - found.name.as_ptr() as usize;
                colored.push((start..start + word.len(), word_color));
                if picker.problems {
                    // The message can have the same words.
                    break;
                }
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
                let special = colored.iter().find(|(word, _)| word.contains(&offset));
                let foreground = if let Some((_, color)) = special {
                    *color
                } else if matched {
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
    let mut count = picker.count();
    if let Some(progress) = progress {
        count += &format!("| {progress} ");
    }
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
