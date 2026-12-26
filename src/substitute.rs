//! `:s/pattern/replacement/flags` on the selected lines, `:%s` on the whole file, `:2,5s` on some.

use std::ops::Range;

use anyhow::{Result, bail};
use gpui::Context;
use language::Point;
use regex::{Regex, RegexBuilder};

use crate::{Root, search::has_capital};

#[derive(Debug, PartialEq)]
enum Lines {
    Selected,
    All,
    /// Counted from 1, with both ends included.
    Numbered(u32, u32),
}

#[derive(Debug, PartialEq)]
enum Piece {
    Text(String),
    Group(usize),
}

#[derive(Debug, PartialEq)]
pub struct Substitute {
    lines: Lines,
    pattern: String,
    replacement: Vec<Piece>,
    every_match: bool,
    /// Smart case if not set.
    case_sensitive: Option<bool>,
}

/// `None` if the command is not a substitution at all.
pub fn parse(command: &str) -> Option<Result<Substitute>> {
    let command = command.trim_start();
    let (lines, rest) = if let Some(rest) = command.strip_prefix('%') {
        (Lines::All, rest)
    } else if let Some(rest) = command.strip_prefix("'<,'>") {
        (Lines::Selected, rest)
    } else {
        let start = command.find(|c: char| !c.is_ascii_digit() && c != ',')?;
        let (numbers, rest) = command.split_at(start);
        if numbers.is_empty() {
            (Lines::Selected, rest)
        } else {
            let (first, last) = numbers.split_once(',').unwrap_or((numbers, numbers));
            (
                Lines::Numbered(first.parse().ok()?, last.parse().ok()?),
                rest,
            )
        }
    };
    let rest = rest.strip_prefix('s')?;
    let delimiter = rest.chars().next()?;
    if delimiter.is_alphanumeric() || delimiter.is_whitespace() || delimiter == '\\' {
        return None;
    }
    Some(parse_parts(lines, &rest[delimiter.len_utf8()..], delimiter))
}

fn parse_parts(lines: Lines, text: &str, delimiter: char) -> Result<Substitute> {
    let mut parts = vec![String::new()];
    let mut characters = text.chars();
    while let Some(character) = characters.next() {
        let Some(part) = parts.last_mut() else { break };
        if character == delimiter {
            parts.push(String::new());
        } else if character == '\\' {
            match characters.next() {
                Some(next) if next == delimiter => part.push(next),
                next => part.extend([character].into_iter().chain(next)),
            }
        } else {
            part.push(character);
        }
    }
    let mut parts = parts.into_iter();
    let pattern = parts.next().unwrap_or_default();
    let Some(replacement) = parts.next() else {
        bail!("usage: s{delimiter}old{delimiter}new{delimiter}g");
    };
    let mut substitute = Substitute {
        lines,
        pattern,
        replacement: pieces(&replacement),
        every_match: false,
        case_sensitive: None,
    };
    for flag in parts.next().unwrap_or_default().trim().chars() {
        match flag {
            'g' => substitute.every_match = true,
            'i' => substitute.case_sensitive = Some(false),
            'I' => substitute.case_sensitive = Some(true),
            _ => bail!("unknown flag {flag}, use g, i or I"),
        }
    }
    if parts.next().is_some() {
        bail!("too many {delimiter}, write \\{delimiter} for one in the text");
    }
    Ok(substitute)
}

fn pieces(replacement: &str) -> Vec<Piece> {
    let mut pieces = Vec::new();
    let mut text = String::new();
    let mut characters = replacement.chars();
    while let Some(character) = characters.next() {
        let group = match character {
            '&' => 0,
            '\\' => match characters.next() {
                Some(digit @ '0'..='9') => digit as usize - '0' as usize,
                Some('n') => {
                    text.push('\n');
                    continue;
                }
                Some('t') => {
                    text.push('\t');
                    continue;
                }
                other => {
                    text.push(other.unwrap_or('\\'));
                    continue;
                }
            },
            _ => {
                text.push(character);
                continue;
            }
        };
        pieces.push(Piece::Text(std::mem::take(&mut text)));
        pieces.push(Piece::Group(group));
    }
    pieces.push(Piece::Text(text));
    pieces
}

impl Substitute {
    fn edits(&self, regex: &Regex, line: &str) -> Vec<(Range<usize>, String)> {
        let limit = if self.every_match { usize::MAX } else { 1 };
        regex
            .captures_iter(line)
            .take(limit)
            .filter_map(|found| {
                let text = self.replacement.iter().map(|piece| match piece {
                    Piece::Text(text) => text.as_str(),
                    Piece::Group(group) => found.get(*group).map_or("", |group| group.as_str()),
                });
                Some((found.get(0)?.range(), text.collect()))
            })
            .collect()
    }
}

impl Root {
    // ponytail: matches within one line only, as almost every :s does.
    pub fn substitute(&mut self, substitute: Substitute, cx: &mut Context<Self>) -> Result<()> {
        let mut pattern = substitute.pattern.clone();
        if pattern.is_empty()
            && let Some(text) = self.search.text()
        {
            pattern = text.to_string();
        }
        if pattern.is_empty() {
            bail!("nothing to replace: no pattern and no earlier search");
        }
        let case_sensitive = substitute
            .case_sensitive
            .unwrap_or_else(|| has_capital(&pattern));
        let regex = RegexBuilder::new(&pattern)
            .case_insensitive(!case_sensitive)
            .build()
            .map_err(|error| {
                // The parser's message spans several lines and ends with the reason.
                let error = error.to_string();
                let reason = error.lines().last().unwrap_or_default().trim();
                anyhow::anyhow!("bad pattern: {reason}")
            })?;
        let buffer = self.tab().buffer.clone();
        let snapshot = buffer.read(cx).snapshot();
        let last = snapshot.max_point().row;
        let rows = match substitute.lines {
            Lines::All => 0..last + 1,
            Lines::Selected => self.commented_rows(cx),
            Lines::Numbered(first, end) => first.saturating_sub(1)..end,
        };
        let mut edits = Vec::new();
        let mut lines = 0;
        for row in rows.start..rows.end.min(last + 1) {
            let start = snapshot.point_to_offset(Point::new(row, 0));
            let end = snapshot.point_to_offset(Point::new(row, snapshot.line_len(row)));
            let line = snapshot.text_for_range(start..end).collect::<String>();
            let found = substitute.edits(&regex, &line);
            lines += usize::from(!found.is_empty());
            let found = found.into_iter();
            edits.extend(found.map(|(at, text)| (start + at.start..start + at.end, text)));
        }
        if edits.is_empty() {
            bail!("not found: {pattern}");
        }
        let count = edits.len();
        buffer.update(cx, |buffer, cx| {
            // One undo takes back all of it, and nothing else.
            buffer.finalize_last_transaction();
            buffer.edit(edits, None, cx);
            buffer.finalize_last_transaction();
        });
        self.notice = format!(
            "{count} replaced on {lines} line{}",
            if lines == 1 { "" } else { "s" }
        );
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn replaced(command: &str, line: &str) -> String {
        let substitute = parse(command).unwrap().unwrap();
        let regex = Regex::new(&substitute.pattern).unwrap();
        let mut line = line.to_string();
        for (range, text) in substitute.edits(&regex, &line).into_iter().rev() {
            line.replace_range(range, &text);
        }
        line
    }

    #[test]
    fn replaces_as_vim_does() {
        assert_eq!(replaced("s/a/b/", "aaa"), "baa");
        assert_eq!(replaced("s/a/b/g", "aaa"), "bbb");
        assert_eq!(replaced("s/a//g", "banana"), "bnn");
        assert_eq!(replaced("s/a/b", "aaa"), "baa");
        assert_eq!(replaced(r"%s/(\w+) (\w+)/\2 \1/", "one two"), "two one");
        assert_eq!(replaced(r"s/o/[&\&]/g", "oxo"), "[o&]x[o&]");
        assert_eq!(replaced(r"s/a\/b/c\/d/", "a/b"), "c/d");
        assert_eq!(replaced("s#a/b#c d #", "a/b"), "c d ");
        assert_eq!(replaced(r"s/, /,\n/", "a, b"), "a,\nb");
        assert_eq!(replaced("s/é/e/g", "été"), "ete");
    }

    #[test]
    fn tells_other_commands_and_mistakes_apart() {
        for other in ["set", "42", "", "wq", "s", "split", "1,2"] {
            assert!(parse(other).is_none(), "{other}");
        }
        for mistake in ["s/a", "s/a/b/x", "s/a/b/g/c"] {
            assert!(parse(mistake).unwrap().is_err(), "{mistake}");
        }
        let lines = |command| parse(command).unwrap().unwrap().lines;
        assert_eq!(lines("%s/a/b/"), Lines::All);
        assert_eq!(lines("'<,'>s/a/b/"), Lines::Selected);
        assert_eq!(lines("3,9s/a/b/"), Lines::Numbered(3, 9));
        assert_eq!(lines("7s/a/b/"), Lines::Numbered(7, 7));
    }
}
