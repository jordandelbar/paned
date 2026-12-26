//! Lists the keys that can follow the ones just pressed, after a pause.

use std::time::Duration;

use gpui::{App, Context, KeyBindingContextPredicate, KeybindingKeystroke, Window};
use theme::ActiveTheme as _;
use unicode_width::UnicodeWidthStr as _;

use crate::{
    Root,
    mode::Mode,
    popup::{self, Line, Look, Popup, Text},
};

/// Someone who knows the next key has pressed it by then. Below gpui's own timeout of a second.
const DELAY: Duration = Duration::from_millis(700);
const GAP: usize = 3;

impl Root {
    /// Whether more keys are expected, either by gpui or by a Helix command such as `]`.
    fn expects_keys(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let editor = self.tab().editor.clone();
        let mode = editor.update(cx, |editor, cx| Mode::of(editor, window, cx));
        mode == Mode::Waiting || (mode != Mode::Insert && window.has_pending_keystrokes())
    }

    pub fn pending_keys_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.expects_keys(window, cx) {
            self.hint_timer = None;
            if std::mem::take(&mut self.show_hints) {
                cx.notify();
            }
            return;
        }
        if self.show_hints {
            self.keep_pending(window, cx);
            return;
        }
        if self.hint_timer.is_some() {
            return;
        }
        let window = self.window;
        self.hint_timer = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(DELAY).await;
            window
                .update(cx, |_, window, cx| {
                    this.update(cx, |this, cx| {
                        if this.expects_keys(window, cx) {
                            this.show_hints = true;
                            this.keep_pending(window, cx);
                        }
                    })
                    .ok();
                })
                .ok();
        }));
    }

    /// Keys with a meaning of their own, such as space in vim, would run while someone is reading.
    fn keep_pending(&self, window: &mut Window, cx: &mut Context<Self>) {
        window.set_pending_input_timeout_paused(&cx.entity(), true, cx);
        cx.notify();
    }

    pub fn hints(&self, window: &Window, columns: usize, rows: usize, cx: &App) -> Option<Popup> {
        if !self.show_hints {
            return None;
        }
        let typed = window.pending_input_keystrokes().unwrap_or_default();
        let mut found: Vec<(String, String)> = Vec::new();
        // The one that would run comes first. Actions for panels and panes do nothing in here.
        for binding in window.possible_bindings_for_input(typed) {
            // Without a key of its own to follow, only what the waiting command takes.
            let follows =
                |context: &KeyBindingContextPredicate| context.to_string().contains("vim_operator");
            if typed.is_empty() && !binding.predicate().is_some_and(|context| follows(&context)) {
                continue;
            }
            let Some((next, rest)) = binding.keystrokes()[typed.len()..].split_first() else {
                continue;
            };
            let key = key_name(next);
            if found.iter().any(|(known, _)| *known == key)
                || !window.is_action_available(binding.action(), cx)
            {
                continue;
            }
            let label = if rest.is_empty() {
                describe(binding.action().name())
            } else {
                "more keys".into()
            };
            found.push((key, label));
        }
        // Letters first: they are the ones worth seeing where not everything fits.
        found.sort_by_key(|(key, _)| {
            let symbol = !key.starts_with(char::is_alphabetic);
            (
                key.chars().count() > 1,
                symbol,
                key.to_lowercase(),
                key.clone(),
            )
        });

        let colors = cx.theme().colors();
        let accent = Look {
            color: Some(colors.text_accent),
            ..Look::default()
        };
        let key_width = found.iter().map(|(key, _)| key.width()).max()?;
        let cells = found
            .iter()
            .map(|(key, label)| {
                let mut cell = popup::text(&format!("{key:<key_width$}  "), accent);
                cell.extend(popup::text(label, Look::default()));
                cell
            })
            .collect::<Vec<_>>();
        Some(Popup {
            lines: in_columns(cells, columns, rows),
            selected: None,
            border: colors.text_muted,
            cut: false,
        })
    }
}

/// Fills one column after the other. What does not fit is left out, with a sign that it is.
fn in_columns(mut cells: Vec<Text>, columns: usize, rows: usize) -> Vec<Line> {
    let rows = rows.max(1);
    let cell_width = cells.iter().map(|cell| popup::width(cell)).max();
    let cell_width = cell_width.unwrap_or(0) + GAP;
    let room = rows * ((columns + GAP) / cell_width).max(1);
    if cells.len() > room {
        cells.truncate(room - 1);
        cells.push(popup::text("…", Look::default()));
    }
    let wanted = cells.len().div_ceil(rows).max(1);
    let rows = cells.len().div_ceil(wanted);
    let line = |row: usize| {
        let mut line = Text::new();
        for (column, cell) in cells.iter().skip(row).step_by(rows).enumerate() {
            let padding = (column * cell_width).saturating_sub(popup::width(&line));
            line.extend(popup::text(&" ".repeat(padding), Look::default()));
            line.extend(cell);
        }
        Line::Text(line)
    };
    (0..rows).map(line).collect()
}

fn key_name(key: &KeybindingKeystroke) -> String {
    let key = key.inner();
    let modifiers = key.modifiers;
    let mut name = key.key.clone();
    if modifiers.shift {
        name = if name.chars().count() == 1 {
            name.to_uppercase()
        } else {
            format!("shift-{name}")
        };
    }
    for (held, prefix) in [(modifiers.alt, "alt-"), (modifiers.control, "ctrl-")] {
        if held {
            name.insert_str(0, prefix);
        }
    }
    name
}

/// What an action does, from its name if it has no better words here.
fn describe(action: &str) -> String {
    match action {
        "file_finder::Toggle" => "find a file".into(),
        "pane::DeploySearch" => "search the project".into(),
        "zedlib::PickBuffer" => "switch file".into(),
        "zedlib::PickChange" => "changed files".into(),
        "zedlib::PickProblem" => "errors and warnings".into(),
        "zedlib::PickSymbol" => "symbols in the file".into(),
        "zedlib::PickProjectSymbol" => "symbols in the project".into(),
        "zedlib::ShowProblem" => "the full error".into(),
        "zedlib::Comment" => "comment for the agent".into(),
        "zedlib::SendComments" => "send the comments".into(),
        "zedlib::Follow" => "follow changes on disk".into(),
        "editor::ToggleAllDiffHunks" => "show or hide changes".into(),
        "editor::GoToHunk" => "next change".into(),
        "editor::GoToPreviousHunk" => "previous change".into(),
        "editor::GoToDiagnostic" => "next error".into(),
        "editor::GoToPreviousDiagnostic" => "previous error".into(),
        "editor::Hover" => "docs".into(),
        "editor::ToggleCodeActions" => "code actions".into(),
        "pane::ActivateNextItem" => "next file".into(),
        "pane::ActivatePreviousItem" => "previous file".into(),
        "pane::CloseActiveItem" => "close the file".into(),
        _ => {
            let name = action.rsplit("::").next().unwrap_or(action);
            let mut words = String::new();
            for character in name.chars() {
                if character.is_uppercase() && !words.is_empty() {
                    words.push(' ');
                }
                words.extend(character.to_lowercase());
            }
            words.strip_prefix("helix ").unwrap_or(&words).to_string()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hints_fill_columns_and_say_when_some_are_missing() {
        let cells = |count: usize| vec![popup::text("k  word", Look::default()); count];
        let widths = |lines: Vec<Line>| -> Vec<usize> {
            let width = |line: &Line| match line {
                Line::Text(text) => popup::width(text),
                Line::Rule => 0,
            };
            lines.iter().map(width).collect()
        };
        assert_eq!(widths(in_columns(cells(3), 40, 5)), [7, 7, 7]);
        assert_eq!(widths(in_columns(cells(5), 40, 3)), [17, 17, 7]);
        // One column of two rows: a key and the sign.
        assert_eq!(widths(in_columns(cells(5), 10, 2)), [7, 1]);
    }

    #[test]
    fn unknown_actions_are_described_by_their_name() {
        assert_eq!(describe("editor::GoToDefinition"), "go to definition");
        assert_eq!(describe("vim::HelixMatch"), "match");
    }
}
