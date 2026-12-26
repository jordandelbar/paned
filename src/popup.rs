//! The contents of the boxes next to the cursor: errors, docs and long comments.

use editor::styled_runs_for_code_label;
use gpui::{App, FontStyle, FontWeight, HighlightStyle, Hsla};
use language::CodeLabel;
use markdown::{
    ParsedMarkdown,
    parser::{CodeBlockKind, MarkdownEvent, MarkdownTag, MarkdownTagEnd},
};
use theme::ActiveTheme as _;
use unicode_width::UnicodeWidthChar as _;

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

struct Layout {
    lines: Vec<Line>,
    current: Text,
    columns: usize,
    /// Text goes right under a heading.
    after_heading: bool,
}

impl Layout {
    fn flush(&mut self) {
        if !self.current.is_empty() {
            self.lines.extend(wrap(&self.current, self.columns));
            self.current.clear();
        }
    }

    /// Starts a block, with a blank line before it.
    fn gap(&mut self) {
        self.flush();
        let after_heading = std::mem::take(&mut self.after_heading);
        if !after_heading && matches!(self.lines.last(), Some(Line::Text(text)) if !text.is_empty())
        {
            self.lines.push(Line::Text(Text::new()));
        }
    }
}

/// Lays out what a language server says about a symbol.
// ponytail: links lose their address and tables are not aligned, neither is common in docs.
pub fn markdown(parsed: &ParsedMarkdown, columns: usize, cx: &App) -> Vec<Line> {
    let mut layout = Layout {
        lines: Vec::new(),
        current: Text::new(),
        columns,
        after_heading: false,
    };
    let mut look = Look::default();
    let mut block: Option<(Option<_>, String)> = None;
    let mut lists = Vec::<Option<u64>>::new();
    for (range, event) in parsed.events().iter() {
        let source = &parsed.source()[range.clone()];
        match event {
            MarkdownEvent::Start(MarkdownTag::Paragraph) if lists.is_empty() => layout.gap(),
            MarkdownEvent::Start(MarkdownTag::Heading { .. }) => {
                layout.gap();
                look.bold = true;
            }
            MarkdownEvent::End(MarkdownTagEnd::Heading(_)) => {
                look.bold = false;
                layout.flush();
                layout.after_heading = true;
            }
            MarkdownEvent::Start(MarkdownTag::CodeBlock { kind, .. }) => {
                layout.gap();
                let language = match kind {
                    CodeBlockKind::FencedLang(name) => parsed.languages_by_name.get(name),
                    _ => None,
                };
                block = Some((language.cloned(), String::new()));
            }
            MarkdownEvent::End(MarkdownTagEnd::CodeBlock) => {
                if let Some((language, code)) = block.take() {
                    let code = code.trim_end();
                    let mut looks = vec![Look::default(); code.len()];
                    let highlights = language
                        .iter()
                        .flat_map(|language| language.highlight_text(code, 0..code.len()));
                    for (range, id) in highlights {
                        if let Some(style) = cx.theme().syntax().get(id) {
                            looks[range].fill((*style).into());
                        }
                    }
                    let characters = code.char_indices().map(|(at, c)| (c, looks[at]));
                    let characters = characters.collect::<Text>();
                    for line in characters.split(|(character, _)| *character == '\n') {
                        layout.lines.extend(wrap(line, columns));
                    }
                }
            }
            MarkdownEvent::Start(MarkdownTag::List(first)) => {
                if lists.is_empty() {
                    layout.gap();
                } else {
                    layout.flush();
                }
                lists.push(*first);
            }
            MarkdownEvent::End(MarkdownTagEnd::List(_)) => {
                lists.pop();
            }
            MarkdownEvent::Start(MarkdownTag::Item) => {
                layout.flush();
                let indent = "  ".repeat(lists.len().saturating_sub(1));
                let mark = match lists.last_mut() {
                    Some(Some(number)) => {
                        *number += 1;
                        format!("{indent}{}. ", *number - 1)
                    }
                    _ => format!("{indent}• "),
                };
                layout.current = text(&mark, look);
            }
            MarkdownEvent::Start(MarkdownTag::Strong) => look.bold = true,
            MarkdownEvent::End(MarkdownTagEnd::Strong) => look.bold = false,
            MarkdownEvent::Start(MarkdownTag::Emphasis) => look.italic = true,
            MarkdownEvent::End(MarkdownTagEnd::Emphasis) => look.italic = false,
            MarkdownEvent::End(MarkdownTagEnd::TableCell) => {
                layout.current.extend(text("  ", look));
            }
            MarkdownEvent::End(
                MarkdownTagEnd::Paragraph
                | MarkdownTagEnd::Item
                | MarkdownTagEnd::TableHead
                | MarkdownTagEnd::TableRow,
            )
            | MarkdownEvent::HardBreak => layout.flush(),
            MarkdownEvent::Rule => {
                layout.flush();
                layout.lines.push(Line::Rule);
            }
            MarkdownEvent::SoftBreak => layout.current.push((' ', look)),
            MarkdownEvent::Code => {
                let code = Look { code: true, ..look };
                layout.current.extend(text(source, code));
            }
            MarkdownEvent::SubstitutedCode(source) => {
                let code = Look { code: true, ..look };
                layout.current.extend(text(source, code));
            }
            MarkdownEvent::Text => match &mut block {
                Some((_, code)) => code.push_str(source),
                None => layout.current.extend(text(source, look)),
            },
            MarkdownEvent::SubstitutedText(source) => match &mut block {
                Some((_, code)) => code.push_str(source),
                None => layout.current.extend(text(source, look)),
            },
            _ => {}
        }
    }
    layout.flush();
    layout.lines
}

#[cfg(test)]
mod tests {
    use super::*;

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
