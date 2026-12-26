//! The contents of the boxes next to the cursor: menus, errors, docs and long comments.

use ::lsp::CompletionItemKind;
use editor::{
    Editor,
    code_context_menus::{CodeContextMenu, CompletionMenuEntry},
    styled_runs_for_code_label,
};
use gpui::{App, FontStyle, FontWeight, HighlightStyle, Hsla};
use language::CodeLabel;
use theme::ActiveTheme as _;
use unicode_width::UnicodeWidthChar as _;

use super::markdown::markdown;
use crate::features::problems::explain;

const MENU_ROWS: usize = 10;

pub struct Popup {
    pub lines: Vec<Line>,
    pub selected: Option<usize>,
    pub border: Hsla,
    /// A menu with more than `lines`.
    pub cut: bool,
}

#[derive(Clone, PartialEq)]
pub enum Line {
    Text(Text),
    /// A line across the box.
    Rule,
}

pub type Text = Vec<(char, Look)>;

#[derive(Clone, Copy, Default, PartialEq)]
pub struct Look {
    /// The normal text color if not set.
    pub color: Option<Hsla>,
    pub bold: bool,
    pub italic: bool,
    /// Inline code, on its own background.
    pub code: bool,
}

impl Look {
    pub fn colored(color: Hsla) -> Self {
        Self {
            color: Some(color),
            ..Self::default()
        }
    }
}

impl From<HighlightStyle> for Look {
    fn from(style: HighlightStyle) -> Self {
        Self {
            color: style.color,
            bold: style.font_weight.is_some_and(|w| w >= FontWeight::BOLD),
            italic: style.font_style == Some(FontStyle::Italic),
            code: false,
        }
    }
}

pub fn text(text: &str, look: Look) -> Text {
    text.chars().map(|character| (character, look)).collect()
}

/// A name from a language server in the theme's colors, with the typed characters in bold.
pub fn label(label: &CodeLabel, matched: &[usize], cx: &App) -> Text {
    let theme = cx.theme();
    let player = theme.players().local();
    let runs = styled_runs_for_code_label(label, theme.syntax(), &player).collect::<Vec<_>>();
    let look = |at: usize| {
        let run = runs.iter().find(|(range, _)| range.contains(&at));
        let mut look = run.map_or_else(Look::default, |(_, style)| (*style).into());
        if let Some(fade) = run.and_then(|(_, style)| style.fade_out) {
            let color = look.color.unwrap_or(theme.colors().text);
            look.color = Some(color.opacity(1. - fade));
        }
        look.bold |= matched.contains(&at);
        look
    };
    let characters = label.text.char_indices();
    characters
        .map(|(at, character)| (character, look(at)))
        .collect()
}

/// Shows text between backticks as code, without them.
pub fn with_code(line: &str, look: Look) -> Text {
    if line.matches('`').count() % 2 == 1 {
        return text(line, look);
    }
    let parts = line.split('`').enumerate();
    parts
        .flat_map(|(index, part)| {
            let code = index % 2 == 1;
            text(part, Look { code, ..look })
        })
        .collect()
}

pub fn width(text: &[(char, Look)]) -> usize {
    text.iter()
        .map(|(character, _)| character.width().unwrap_or(0))
        .sum()
}

pub fn wrap(line: &[(char, Look)], columns: usize) -> Vec<Line> {
    let mut lines = vec![Text::new()];
    for word in line.split_inclusive(|(character, _)| *character == ' ') {
        let current = lines.last().map_or(0, |line| width(line));
        let letters = word.iter().rposition(|(character, _)| *character != ' ');
        let word_width = width(&word[..letters.map_or(0, |last| last + 1)]);
        if current > 0 && current + word_width > columns {
            lines.push(Text::new());
        }
        for (character, look) in word {
            let current = lines.last().map_or(0, |line| width(line));
            // Only words longer than a line get here with no room left.
            if *character != ' '
                && current > 0
                && current + character.width().unwrap_or(0) > columns
            {
                lines.push(Text::new());
            }
            if let Some(line) = lines.last_mut() {
                line.push((*character, *look));
            }
        }
    }
    for line in &mut lines {
        while line.last().is_some_and(|(character, _)| *character == ' ') {
            line.pop();
        }
    }
    lines.into_iter().map(Line::Text).collect()
}

/// Zed's letters and colors for its `completion_menu_item_kind` setting, which are private there.
fn completion_kind(kind: Option<CompletionItemKind>, cx: &App) -> (char, Hsla) {
    let (letter, name) = match kind {
        Some(CompletionItemKind::METHOD) => ('m', "function.method"),
        Some(CompletionItemKind::FUNCTION) => ('f', "function"),
        Some(CompletionItemKind::CONSTRUCTOR) => ('C', "constructor"),
        Some(CompletionItemKind::FIELD) => ('f', "property"),
        Some(CompletionItemKind::PROPERTY) => ('p', "property"),
        Some(CompletionItemKind::VARIABLE) => ('v', "variable"),
        Some(CompletionItemKind::CONSTANT) => ('c', "constant"),
        Some(CompletionItemKind::CLASS) => ('c', "type"),
        Some(CompletionItemKind::STRUCT) => ('S', "type"),
        Some(CompletionItemKind::INTERFACE) => ('i', "type"),
        Some(CompletionItemKind::TYPE_PARAMETER) => ('T', "type"),
        Some(CompletionItemKind::ENUM) => ('e', "enum"),
        Some(CompletionItemKind::ENUM_MEMBER) => ('e', "variant"),
        Some(CompletionItemKind::MODULE) => ('M', "namespace"),
        Some(CompletionItemKind::KEYWORD) => ('k', "keyword"),
        Some(CompletionItemKind::SNIPPET) => ('s', "string"),
        Some(CompletionItemKind::OPERATOR) => ('o', "operator"),
        Some(CompletionItemKind::VALUE) => ('v', ""),
        Some(CompletionItemKind::UNIT) => ('u', ""),
        Some(CompletionItemKind::COLOR) => ('c', ""),
        Some(CompletionItemKind::FILE) => ('F', ""),
        Some(CompletionItemKind::FOLDER) => ('D', ""),
        Some(CompletionItemKind::REFERENCE) => ('r', ""),
        Some(CompletionItemKind::EVENT) => ('E', ""),
        Some(CompletionItemKind::TEXT) => ('t', ""),
        _ => (' ', ""),
    };
    let style = cx.theme().syntax().style_for_name(name);
    let color = style.and_then(|style| style.color);
    (letter, color.unwrap_or(cx.theme().colors().text_muted))
}

/// The completion menu, code action menu or hover text that Zed would show now, or else the problems
/// on the `explained` line.
pub fn popup(editor: &Editor, explained: Option<u32>, width: usize, cx: &App) -> Option<Popup> {
    let menu = editor.context_menu().borrow();
    if let Some(menu) = menu.as_ref().filter(|menu| menu.visible()) {
        let (lines, selected, cut) = match menu {
            CodeContextMenu::Completions(menu) => {
                let completions = menu.completions.borrow();
                let entries = menu.entries.borrow();
                let first = window_start(menu.selected_item, entries.len());
                let line = |entry: &CompletionMenuEntry| {
                    let found = entry.as_match()?;
                    let completion = completions.get(found.candidate_id)?;
                    // Some servers match on text that is not in the label.
                    let start = completion.label.filter_range.start;
                    let positions = found.positions.iter().map(|at| at + start);
                    let positions = positions
                        .filter(|_| found.string == completion.label.filter_text())
                        .collect::<Vec<_>>();
                    let (letter, color) = completion_kind(completion.kind(), cx);
                    let look = Look {
                        color: Some(color),
                        ..Look::default()
                    };
                    let mut line = text(&format!("{letter} "), look);
                    line.extend(label(&completion.label, &positions, cx));
                    Some(line)
                };
                let shown = entries.iter().skip(first).take(MENU_ROWS);
                let lines = shown
                    .map(|entry| line(entry).unwrap_or_default())
                    .collect::<Vec<_>>();
                let cut = entries.len() > MENU_ROWS;
                (lines, menu.selected_item - first, cut)
            }
            CodeContextMenu::CodeActions(menu) => {
                let labels = (0..)
                    .map_while(|index| Some(menu.actions.get(index)?.label()))
                    .collect::<Vec<_>>();
                let first = window_start(menu.selected_item, labels.len());
                let cut = labels.len() > MENU_ROWS;
                let shown = labels.into_iter().skip(first).take(MENU_ROWS);
                let lines = shown.map(|label| text(&label, Look::default())).collect();
                (lines, menu.selected_item - first, cut)
            }
        };
        return Some(Popup {
            lines: lines.into_iter().map(Line::Text).collect(),
            selected: Some(selected),
            border: cx.theme().colors().text_muted,
            cut,
        });
    }

    let popovers = editor.hover_state.info_popovers.iter();
    let parts = popovers
        .filter_map(|popover| popover.parsed_content.as_ref())
        .map(|content| markdown(&content.read(cx).parsed_markdown_snapshot(), width, cx))
        .filter(|lines| !lines.is_empty())
        .collect::<Vec<_>>();
    let hover = parts.join(&Line::Rule);
    let buffer = editor.buffer().read(cx).snapshot(cx);
    let problems = explained.map_or_else(Vec::new, |row| explain(&buffer, row, width, cx));
    let (border, lines) = match problems.first() {
        // The worst one comes first, in its color.
        Some(Line::Text(worst)) => (worst.first()?.1.color?, problems),
        _ => (cx.theme().colors().text_muted, hover),
    };
    (!lines.is_empty()).then_some(Popup {
        lines,
        selected: None,
        border,
        cut: false,
    })
}

/// The first row to show so that `selected` stays visible.
fn window_start(selected: usize, len: usize) -> usize {
    (selected + 1)
        .saturating_sub(MENU_ROWS)
        .min(len.saturating_sub(1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn menu_scrolls_to_the_selection() {
        assert_eq!(window_start(3, 50), 0);
        assert_eq!(window_start(10, 50), 1);
        assert_eq!(window_start(0, 0), 0);
    }

    fn wrapped(line: &str, columns: usize) -> Vec<String> {
        let lines = wrap(&text(line, Look::default()), columns).into_iter();
        let shown = lines.map(|line| match line {
            Line::Text(text) => text.iter().map(|(character, _)| *character).collect(),
            Line::Rule => "---".into(),
        });
        shown.collect()
    }

    #[test]
    fn wraps_at_words_and_keeps_blank_lines() {
        assert_eq!(wrapped("one two three", 8), ["one two", "three"]);
        assert_eq!(wrapped("", 8), [""]);
        assert_eq!(wrapped("a longest_word", 8), ["a", "longest_", "word"]);
        assert_eq!(wrapped("💬💬💬", 4), ["💬💬", "💬"]);
    }

    #[test]
    fn backticks_mark_code_only_in_pairs() {
        let shown = |line| {
            let text = with_code(line, Look::default());
            let code = text.iter().filter(|(_, look)| look.code).count();
            (text.len(), code)
        };
        assert_eq!(shown("use `a::b` here"), (13, 4));
        assert_eq!(shown("a lone ` stays"), (14, 0));
    }
}
