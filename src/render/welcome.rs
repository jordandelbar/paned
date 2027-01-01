use std::{io, path::Path};

use gpui::App;
use theme::ThemeColors;
use unicode_width::UnicodeWidthStr as _;

use super::{
    canvas::Canvas,
    popup::{self, Look},
};
use crate::zed::mode::Keys;

const WIDTH: usize = 46;

/// `docs/icon.svg` in characters.
const ICON: [&str; 4] = ["╭────╮", "│ █  │", "├────╯", "╵"];

fn lines(folder: &Path, colors: &ThemeColors, cx: &App) -> Vec<popup::Text> {
    let muted = Look::colored(colors.text_muted);
    let key = Look::colored(colors.text_accent);
    let title = Look {
        bold: true,
        ..Look::default()
    };
    let home = std::env::home_dir().and_then(|home| folder.strip_prefix(home).ok());
    let folder = home.map_or_else(
        || folder.display().to_string(),
        |inside| format!("~/{}", inside.display()),
    );
    let mut lines = ICON.map(|row| popup::text(row, key)).to_vec();
    lines[1].extend(popup::text("  Paned", title));
    lines[2].extend(popup::text(&format!("  {folder}"), muted));
    // In herdr alt-d does something else, and f8 always goes on to the next error.
    let error = if *cx.global::<Keys>() == Keys::Plain {
        ("Docs, or the next error", "space k, f8")
    } else {
        ("Docs, or the full error", "space k, space d")
    };
    let sections = [
        (
            "GET STARTED",
            &[
                ("Find a file", "space f"),
                ("Search the project", "space /"),
                ("See what changed", "space g"),
                ("See it all on one page", "space G"),
                ("List errors and warnings", "space e"),
                ("Follow an agent's changes", "space F"),
            ][..],
        ),
        (
            "IN A FILE",
            &[
                ("Symbols here, in the project", "space s, space S"),
                error,
                ("Comment for the agent, send", "space m, space M"),
                ("Save, quit", ":w, :q"),
            ][..],
        ),
    ];
    for (name, entries) in sections {
        let rule = "─".repeat(WIDTH - name.width() - 1);
        lines.push(popup::Text::new());
        lines.push(popup::text(&format!("{name} {rule}"), muted));
        for (label, keys) in entries {
            let keys = keys.split(", ").map(|key| Keys::name(key, cx));
            let keys = keys.collect::<Vec<_>>().join(", ");
            let room = " ".repeat(WIDTH - label.width() - keys.width());
            let mut line = popup::text(&format!("{label}{room}"), Look::default());
            line.extend(popup::text(&keys, key));
            lines.push(line);
        }
    }
    lines
}

pub fn draw_welcome(canvas: &mut Canvas, folder: &Path, cx: &App) -> io::Result<()> {
    let lines = lines(folder, &canvas.colors, cx);
    let background = canvas.colors.editor_background;
    let above = canvas.text_rows.saturating_sub(lines.len()) / 2;
    let left = canvas.columns.saturating_sub(WIDTH) / 2;
    let room = canvas.columns - left;
    for row in 0..canvas.text_rows {
        canvas.start(0, canvas.bar_rows + row, background)?;
        canvas.blank(left)?;
        let line = row.checked_sub(above).and_then(|row| lines.get(row));
        let used = match line {
            Some(line) => canvas.text(line, room, background, background)?,
            None => 0,
        };
        canvas.blank(room - used)?;
    }
    Ok(())
}
