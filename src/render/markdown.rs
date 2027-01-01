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
    after_heading: bool,
    /// The bullet or number of an item that has no text yet.
    bullet: Text,
    /// How far the text of each list item around here is indented.
    indents: Vec<usize>,
}

impl Layout {
    fn flush(&mut self) {
        if !self.current.is_empty() || !self.bullet.is_empty() {
            let text = std::mem::take(&mut self.current);
            self.push(&text);
        }
    }

    fn push(&mut self, text: &[(char, Look)]) {
        let indent = self.indents.last().copied().unwrap_or(0);
        for line in wrap(text, self.columns.saturating_sub(indent).max(1)) {
            let mut start = std::mem::take(&mut self.bullet);
            if let Line::Text(line) = line
                && !(line.is_empty() && start.is_empty())
            {
                start.resize(indent, (' ', Look::default()));
                start.extend(line);
            }
            self.lines.push(Line::Text(start));
        }
    }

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
            self.push(line);
        }
    }
}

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

// Links lose their address and tables are not aligned, neither is common in docs.
/// In a chat, lines break where they were broken, and HTML is shown as it is written, as
/// `Vec<String>` is not meant as HTML.
pub fn markdown(parsed: &ParsedMarkdown, columns: usize, chat: bool, cx: &App) -> Vec<Line> {
    let mut layout = Layout {
        lines: Vec::new(),
        current: Text::new(),
        columns,
        after_heading: false,
        bullet: Text::new(),
        indents: Vec::new(),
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
                layout.bullet = text(&bullet(&mut lists), look);
                layout.indents.push(layout.bullet.len());
            }
            MarkdownEvent::End(MarkdownTagEnd::Item) => {
                layout.flush();
                layout.indents.pop();
            }
            MarkdownEvent::Start(MarkdownTag::Strong) => look.bold = true,
            MarkdownEvent::End(MarkdownTagEnd::Strong) => look.bold = false,
            MarkdownEvent::Start(MarkdownTag::Emphasis) => look.italic = true,
            MarkdownEvent::End(MarkdownTagEnd::Emphasis) => look.italic = false,
            MarkdownEvent::End(MarkdownTagEnd::TableCell) => {
                layout.current.extend(text("  ", look));
            }
            MarkdownEvent::End(
                MarkdownTagEnd::Paragraph | MarkdownTagEnd::TableHead | MarkdownTagEnd::TableRow,
            )
            | MarkdownEvent::HardBreak => layout.flush(),
            MarkdownEvent::Rule => {
                layout.flush();
                layout.lines.push(Line::Rule);
            }
            MarkdownEvent::SoftBreak if chat => layout.flush(),
            MarkdownEvent::SoftBreak => layout.current.push((' ', look)),
            MarkdownEvent::Code => {
                let code = Look { code: true, ..look };
                layout.current.extend(text(source, code));
            }
            MarkdownEvent::SubstitutedCode(source) => {
                let code = Look { code: true, ..look };
                layout.current.extend(text(source, code));
            }
            MarkdownEvent::InlineHtml if chat => layout.current.extend(text(source, look)),
            // One for each line.
            MarkdownEvent::Html if chat => {
                layout.current.extend(text(source.trim_end(), look));
                layout.flush();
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
