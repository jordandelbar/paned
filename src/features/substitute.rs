use std::{collections::HashSet, ops::Range};

use anyhow::{Result, bail};
use gpui::Context;
use language::Point;
use multi_buffer::MultiBufferRow;
use regex::Regex;

use super::search::{Case, Pattern, bad_pattern};
use crate::app::Root;

#[derive(Debug, PartialEq)]
enum Lines {
    Selected,
    All,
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
    /// Asked for with a flag. Otherwise it is up to the pattern.
    case: Option<Case>,
}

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
        case: None,
    };
    for flag in parts.next().unwrap_or_default().trim().chars() {
        match flag {
            'g' => substitute.every_match = true,
            'i' => substitute.case = Some(Case::Insensitive),
            'I' => substitute.case = Some(Case::Sensitive),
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
    // Matches within one line only, as almost every :s does.
    pub fn substitute(&mut self, substitute: Substitute, cx: &mut Context<Self>) -> Result<()> {
        if self.tab().is_read_only() {
            bail!("buffer is read-only");
        }
        let earlier = self.search.pattern().cloned();
        let earlier = earlier.filter(|_| substitute.pattern.is_empty());
        let mut pattern = earlier.unwrap_or_else(|| Pattern::smart(&*substitute.pattern));
        if pattern.text.is_empty() {
            bail!("nothing to replace: no pattern and no earlier search");
        }
        pattern.case = substitute.case.unwrap_or(pattern.case);
        let regex = pattern
            .regex()
            .map_err(|error| anyhow::anyhow!(bad_pattern(&error)))?;
        let page = self.tab().editor.read(cx).buffer().clone();
        let snapshot = page.read(cx).snapshot(cx);
        let several_files = self.tab().page().is_some();
        let all = MultiBufferRow(0)..MultiBufferRow(snapshot.max_point().row + 1);
        let rows = match substitute.lines {
            Lines::Selected => self.tab().selected_rows(cx),
            Lines::All if self.tab().page().is_some_and(|page| page.is_loading()) => {
                bail!("nothing replaced: the page is still loading files")
            }
            Lines::Numbered(..) if several_files => bail!("line numbers need a single file"),
            Lines::All | Lines::Numbered(..) => all,
        };
        let mut edits = Vec::new();
        let mut lines = 0;
        let mut files = HashSet::new();
        for (row, info) in (rows.start.0..rows.end.0).zip(snapshot.row_infos(rows.start)) {
            // Removed lines are only shown, they are not in the file any more.
            if info.diff_status.is_some_and(|status| status.is_deleted()) {
                continue;
            }
            if let Lines::Numbered(first, last) = substitute.lines
                && !info
                    .buffer_row
                    .is_some_and(|row| (first..=last).contains(&(row + 1)))
            {
                continue;
            }
            let start = snapshot.point_to_offset(Point::new(row, 0));
            let end = Point::new(row, snapshot.line_len(MultiBufferRow(row)));
            let end = snapshot.point_to_offset(end);
            let line = snapshot.text_for_range(start..end).collect::<String>();
            let found = substitute.edits(&regex, &line);
            if !found.is_empty() {
                lines += 1;
                files.extend(info.buffer_id);
            }
            let found = found.into_iter();
            edits.extend(found.map(|(at, text)| (start + at.start..start + at.end, text)));
        }
        if edits.is_empty() {
            bail!("not found: {}", pattern.text);
        }
        let count = edits.len();
        page.update(cx, |page, cx| {
            // One undo takes back all of it, and nothing else.
            page.finalize_last_transaction(cx);
            page.start_transaction(cx);
            page.edit(edits, None, cx);
            page.end_transaction(cx);
            page.finalize_last_transaction(cx);
        });
        let plural = |count| if count == 1 { "" } else { "s" };
        self.notice = format!("{count} replaced on {lines} line{}", plural(lines));
        if several_files {
            let files = files.len();
            self.notice += &format!(" in {files} file{}", plural(files));
        }
        let page = self.tab().page();
        if page.is_some_and(|page| page.is_cut_off()) {
            self.notice += ", search again for the rest";
        }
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
