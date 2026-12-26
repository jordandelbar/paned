//! Docs from language servers, as text for a box.

use std::sync::Arc;

use gpui::App;
use language::Language;
use markdown::{
    ParsedMarkdown,
    parser::{CodeBlockKind, MarkdownEvent, MarkdownTag, MarkdownTagEnd},
};
use theme::ActiveTheme as _;

use super::popup::{Line, Look, Text, text, wrap};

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

    fn code(&mut self, language: Option<&Arc<Language>>, code: &str, cx: &App) {
        let mut looks = vec![Look::default(); code.len()];
        let highlights = language
            .into_iter()
            .flat_map(|language| language.highlight_text(code, 0..code.len()));
        for (range, id) in highlights {
            if let Some(style) = cx.theme().syntax().get(id) {
                looks[range].fill((*style).into());
            }
        }
        let characters = code.char_indices().map(|(at, c)| (c, looks[at]));
        let characters = characters.collect::<Text>();
        for line in characters.split(|(character, _)| *character == '\n') {
            self.lines.extend(wrap(line, self.columns));
        }
    }
}

/// What the next item of the innermost list starts with. Numbered lists have their next number.
fn bullet(lists: &mut [Option<u64>]) -> String {
    let indent = "  ".repeat(lists.len().saturating_sub(1));
    match lists.last_mut() {
        Some(Some(number)) => {
            *number += 1;
            format!("{indent}{}. ", *number - 1)
        }
        _ => format!("{indent}• "),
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
                    layout.code(language.as_ref(), code.trim_end(), cx);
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
                layout.current = text(&bullet(&mut lists), look);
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
