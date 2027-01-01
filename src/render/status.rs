use std::io;

use gpui::{App, Context, point};
use unicode_width::UnicodeWidthStr as _;

use super::{
    canvas::{Canvas, Cell, fit},
    view::{Problems, View},
};
use crate::{
    app::{Root, tabs::dirty_mark},
    zed::mode::{Keys, Mode},
};

pub fn draw_status_line(
    canvas: &mut Canvas,
    root: &mut Root,
    view: &View,
    problems: &Problems,
    showed_problem: bool,
    cx: &mut Context<Root>,
) -> io::Result<Option<Cell>> {
    let columns = canvas.columns;
    // Errors and warnings are this file's, `space e` has the project's.
    let mut counts = [
        ("💬", root.comments.len(), canvas.colors.text_accent),
        (
            "💭",
            root.comments.open_discussions(),
            canvas.colors.text_accent,
        ),
        ("✘", problems.errors, canvas.status.error),
        ("▲", problems.warnings, canvas.status.warning),
    ]
    .into_iter()
    .filter(|(_, count, _)| *count > 0)
    .map(|(mark, count, color)| (format!("{mark} {count} "), color))
    .collect::<Vec<_>>();
    if root.search.project.is_some()
        && let Some(found) = root.match_count(cx)
    {
        counts.insert(0, (format!("{found} "), canvas.colors.text_muted));
    }
    let mut counts_width = 1 + counts.iter().map(|(text, _)| text.width()).sum::<usize>();
    if counts_width > columns / 2 {
        counts.clear();
        counts_width = 0;
    }
    let mut room = columns.saturating_sub(counts_width);
    let wrapped = root.prompt.as_ref();
    let wrapped = wrapped.and_then(|prompt| prompt.wrapped(columns, canvas.rows));
    let (line, cursor) = match (wrapped, &root.prompt) {
        (Some((mut lines, cursor)), _) => {
            let last = lines.pop().unwrap_or_default();
            let first = canvas.rows.saturating_sub(lines.len() + 1);
            for (row, line) in lines.iter().enumerate() {
                canvas.start(0, first + row, canvas.colors.status_bar_background)?;
                canvas.print(view.style.text.color, line)?;
                canvas.blank(columns.saturating_sub(line.width()))?;
            }
            if !lines.is_empty() || cursor >= room {
                counts.clear();
                room = columns;
            }
            (last, Some(cursor))
        }
        (None, Some(prompt)) => {
            let line = prompt.shown(room);
            let cursor = line.width();
            (line, Some(cursor))
        }
        (None, None) => (message(root, view, problems, showed_problem, cx), None),
    };
    let line = line.replace(char::is_control, " ");
    // A message is only there until the next key, so it may cover the counts.
    if root.prompt.is_none() && !root.notice.is_empty() && line.width() > room {
        counts.clear();
        room = columns;
    }
    let line = fit(&line, room);
    let row = canvas.rows.saturating_sub(1);
    canvas.start(0, row, canvas.colors.status_bar_background)?;
    canvas.print(view.style.text.color, &line)?;
    canvas.blank(columns.min(room + 1) - line.width())?;
    for (text, color) in counts {
        canvas.print(color, &text)?;
    }
    Ok(cursor.map(|column| point(column, row)))
}

fn message(
    root: &mut Root,
    view: &View,
    problems: &Problems,
    showed_problem: bool,
    cx: &mut Context<Root>,
) -> String {
    let mode = match root.follow {
        Some(_) => " FOLLOWING |".into(),
        None if view.mode == Mode::Off => String::new(),
        None => format!(" {} |", view.mode.label()),
    };
    if !root.notice.is_empty() {
        return format!("{mode} {}", root.notice);
    }
    if let Some((_, problem)) = &problems.on_line
        && !showed_problem
    {
        return format!("{mode} {problem}");
    }
    let tab = root.tab();
    let (name, dirty) = match tab.page().and_then(|_| tab.file_under_cursor(cx)) {
        Some((buffer, path)) => {
            let path = path.strip_prefix(&root.search_root).unwrap_or(&path);
            let name = format!("{} | {}", tab.name(&root.search_root), path.display());
            (name, dirty_mark(buffer.read(cx)))
        }
        None => match tab.page().and_then(|_| tab.display_path_under_cursor(cx)) {
            Some(path) => {
                let path = path.strip_prefix(&root.search_root).unwrap_or(&path);
                let name = format!("{} | {}", tab.name(&root.search_root), path.display());
                (name, "")
            }
            None => (tab.name(&root.search_root), tab.dirty_mark(cx)),
        },
    };
    let (row, column) = (view.position.row + 1, view.position.column + 1);
    let mut line = format!("{mode} {name}{dirty} | {row}:{column}");
    let hidden = match root.tabs.hidden_unsaved(cx) {
        0 => None,
        1 => Some("1 unsaved file".to_string()),
        count => Some(format!("{count} unsaved files")),
    };
    let read_only = tab.is_read_only().then(|| "read-only".to_string());
    let restricted = (!tab.is_read_only() && root.is_restricted(cx))
        .then(|| format!("restricted ({})", Keys::name(":trust", cx)));
    for part in [
        read_only,
        restricted,
        root.match_count(cx),
        hidden,
        server_progress(root, cx),
    ] {
        line.extend(part.map(|part| format!(" | {part}")));
    }
    line
}

pub fn server_progress(root: &Root, cx: &App) -> Option<String> {
    root.project
        .read(cx)
        .language_server_statuses(cx)
        .find_map(|(_, status)| {
            let work = status.pending_work.values().next()?;
            let title = work.title.as_deref().or(work.message.as_deref())?;
            let percentage = work
                .percentage
                .map_or_else(String::new, |percentage| format!(" {percentage}%"));
            Some(format!("{}: {title}{percentage}", status.name.0))
        })
}
