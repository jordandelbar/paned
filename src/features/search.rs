use std::{ops::Range, rc::Rc};

use anyhow::Result;
use editor::{
    Anchor, Direction, MultiBufferOffset, SelectionEffects, ToOffset as _, scroll::Autoscroll,
};
use gpui::{App, Context, Entity, EntityId, Window};
use language::{Buffer, Selection};
use multi_buffer::MultiBuffer;
use project::search::SearchQuery;
use regex::{Regex, RegexBuilder};
use util::paths::PathMatcher;

use crate::{
    app::{
        Root,
        prompt::{Prompt, PromptKind},
    },
    zed::mode::Mode,
};

use super::project_search::ProjectSearch;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Case {
    /// A capital letter in the pattern makes it case sensitive.
    Smart,
    Sensitive,
    Insensitive,
}

/// What to look for. Searching and replacing both go by this, so that they find the same.
#[derive(Clone, Debug, PartialEq)]
pub struct Pattern {
    pub text: String,
    pub case: Case,
}

impl Pattern {
    pub fn smart(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            case: Case::Smart,
        }
    }

    fn exact(text: String) -> Self {
        Self {
            text,
            case: Case::Sensitive,
        }
    }

    fn is_case_sensitive(&self) -> bool {
        match self.case {
            Case::Smart => has_capital(&self.text),
            Case::Sensitive => true,
            Case::Insensitive => false,
        }
    }

    pub fn query(&self) -> Result<SearchQuery> {
        SearchQuery::regex(
            &self.text,
            false,
            self.is_case_sensitive(),
            false,
            false,
            PathMatcher::default(),
            PathMatcher::default(),
            false,
            None::<Vec<Entity<Buffer>>>,
        )
    }

    pub fn regex(&self) -> Result<Regex, regex::Error> {
        RegexBuilder::new(&self.text)
            .case_insensitive(!self.is_case_sensitive())
            .build()
    }
}

/// The parser's message spans several lines and ends with the reason.
pub fn bad_pattern(error: &dyn std::fmt::Display) -> String {
    let error = format!("{error:#}");
    let reason = error.lines().last().unwrap_or_default().trim();
    format!("bad pattern: {reason}")
}

type Matches = Rc<Vec<Range<MultiBufferOffset>>>;

pub struct Query {
    pattern: Pattern,
    compiled: SearchQuery,
    to: Direction,
    /// Escape hides the highlights, while `n` still repeats the search.
    highlight: bool,
    cache: Option<((EntityId, usize), Matches)>,
}

#[derive(Default)]
pub struct Search {
    pub query: Option<Query>,
    pub project: Option<ProjectSearch>,
    /// The selections and search from before the prompt, as typing previews matches.
    origin: Option<(Vec<Selection<Anchor>>, Option<Query>)>,
}

impl Search {
    pub fn is_set(&self) -> bool {
        self.query.is_some()
    }

    pub fn pattern(&self) -> Option<&Pattern> {
        self.query.as_ref().map(|query| &query.pattern)
    }

    pub fn is_shown(&self) -> bool {
        self.query.as_ref().is_some_and(|query| query.highlight)
    }

    pub fn hide(&mut self) {
        if let Some(query) = self.query.as_mut() {
            query.highlight = false;
        }
    }
}

/// Not counting one in an escape (`\S`).
fn has_capital(pattern: &str) -> bool {
    let mut escaped = false;
    pattern.chars().any(|character| {
        let literal = !escaped;
        escaped = literal && character == '\\';
        literal && character.is_uppercase()
    })
}

fn step<T: Ord>(matches: &[Range<T>], current: &Range<T>, to: Direction) -> Option<usize> {
    match to {
        Direction::Prev => {
            let before = matches
                .iter()
                .rposition(|found| found.start < current.start);
            before.or(matches.len().checked_sub(1))
        }
        Direction::Next => {
            let after =
                |found: &Range<T>| found.start > current.start && found.start >= current.end;
            let after = matches.iter().position(after);
            after.or((!matches.is_empty()).then_some(0))
        }
    }
}

impl Search {
    // Searches all the text on the main thread after each edit; move it to the
    // background if typing lags in huge files.
    fn matches(&mut self, page: &Entity<MultiBuffer>, cx: &App) -> Matches {
        let Some(query) = self.query.as_mut() else {
            return Rc::default();
        };
        let snapshot = page.read(cx).snapshot(cx);
        let shown = (page.entity_id(), snapshot.edit_count());
        if let Some((cached, matches)) = &query.cache
            && *cached == shown
        {
            return matches.clone();
        }
        let mut found = Vec::new();
        let all = MultiBufferOffset(0)..snapshot.len();
        for (buffer, part, removed) in snapshot.range_to_buffer_ranges_with_deleted_hunks(all) {
            let search = query
                .compiled
                .search(buffer, Some(part.start.0..part.end.0));
            let in_part = cx.foreground_executor().block_on(search);
            let place = |at: usize| {
                let anchor = buffer.anchor_before(part.start.0 + at);
                let anchor = match removed {
                    Some(removed) => removed.with_diff_base_anchor(anchor),
                    None => snapshot.anchor_in_buffer(anchor)?,
                };
                Some(anchor.to_offset(&snapshot))
            };
            let in_part = in_part.into_iter();
            found.extend(in_part.filter_map(|at| Some(place(at.start)?..place(at.end)?)));
        }
        let matches = Rc::new(found);
        query.cache = Some((shown, matches.clone()));
        matches
    }
}

impl Root {
    pub fn matches(&mut self, cx: &App) -> Matches {
        let page = self.tab().editor.read(cx).buffer().clone();
        self.search.matches(&page, cx)
    }

    pub fn match_count(&mut self, cx: &App) -> Option<String> {
        if !self.search.is_shown() {
            return None;
        }
        let matches = self.matches(cx);
        let editor = self.tab().editor.read(cx);
        let page = editor.buffer().read(cx).snapshot(cx);
        let newest = editor.selections.newest_anchor();
        let selected = newest.start.to_offset(&page)..newest.end.to_offset(&page);
        let on_match = |found: &Range<MultiBufferOffset>| {
            // Zed's head comes after the last selected character, the cursor is on it.
            if newest.reversed || selected.is_empty() {
                found.contains(&selected.start)
            } else {
                found.start < selected.end && selected.end <= found.end
            }
        };
        let current = matches.iter().position(on_match);
        let page = self.tab().page();
        let more = if page.is_some_and(|page| page.is_cut_off()) {
            "+"
        } else {
            ""
        };
        Some(match current {
            Some(index) => format!("match {} of {}{more}", index + 1, matches.len()),
            None if matches.len() == 1 => "1 match".into(),
            None => format!("{}{more} matches", matches.len()),
        })
    }

    pub fn set_search(&mut self, pattern: Pattern, to: Direction) -> bool {
        match pattern.query() {
            Ok(compiled) => {
                self.search.query = Some(Query {
                    pattern,
                    compiled,
                    to,
                    highlight: true,
                    cache: None,
                });
                true
            }
            Err(error) => {
                self.notice = bad_pattern(&error);
                false
            }
        }
    }

    pub fn start_search(&mut self, cx: &App) {
        let editor = self.tab().editor.read(cx);
        let selections = editor.selections.disjoint_anchors().to_vec();
        self.search.origin = Some((selections, self.search.query.take()));
    }

    fn restore_selections(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((selections, _)) = &self.search.origin else {
            return;
        };
        let selections = selections.clone();
        self.tab().editor.clone().update(cx, |editor, cx| {
            let effects = SelectionEffects::scroll(Autoscroll::fit());
            editor.change_selections(effects, window, cx, |collection| {
                collection.select_anchors(selections)
            });
        });
    }

    pub fn restore_origin(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.restore_selections(window, cx);
        if let Some((_, query)) = self.search.origin.take() {
            self.search.query = query;
        }
    }

    pub fn preview_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Prompt { kind, text, .. }) = self.prompt.clone() else {
            return;
        };
        let to = match kind {
            PromptKind::Search(to) => to,
            PromptKind::ProjectSearch => return self.preview_project_search(text, window, cx),
            _ => return,
        };
        self.restore_selections(window, cx);
        self.search.query = None;
        // Half typed patterns are often invalid, which only matters once Enter is pressed.
        if !text.is_empty() && self.set_search(Pattern::smart(text), to) {
            self.find_next(window, cx);
        }
        self.notice.clear();
    }

    pub fn find_next(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(query) = &self.search.query {
            self.find(query.to, window, cx);
        }
    }

    pub fn first_match(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(found) = self.matches(cx).first().cloned() {
            self.select_match(found, window, cx);
        }
    }

    /// Goes to the first reference on the page, and searches for its name so that `n` goes to the
    /// others.
    // ponytail: also stops at the same name for something else in the lines around a reference, and
    // misses renamed imports; keep the servers' ranges in `Query` if that gets in the way.
    pub fn search_reference(
        &mut self,
        first: language::Anchor,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let page = self.tab().editor.read(cx).buffer().read(cx).snapshot(cx);
        let Some(start) = page.anchor_in_buffer(first) else {
            return;
        };
        let start = start.to_offset(&page);
        self.select_match(start..start, window, cx);
        if let Some(pattern) = self.word_pattern(cx)
            && self.set_search(pattern, Direction::Next)
            && let Some(found) = self.matches(cx).iter().find(|found| found.start == start)
        {
            self.select_match(found.clone(), window, cx);
        }
    }

    pub fn go_to_on_page(
        &mut self,
        at: language::Anchor,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let page = self.tab().editor.read(cx).buffer().read(cx).snapshot(cx);
        if let Some(at) = page.anchor_in_buffer(at) {
            let at = at.to_offset(&page);
            self.select_match(at..at, window, cx);
        }
    }

    fn select_match(
        &mut self,
        found: Range<MultiBufferOffset>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.tab().editor.clone().update(cx, |editor, cx| {
            let mode = Mode::of(editor, window, cx);
            let end = if mode.is_helix() || mode == Mode::Off {
                found.end
            } else {
                found.start
            };
            let effects = SelectionEffects::scroll(Autoscroll::fit());
            editor.change_selections(effects, window, cx, |selections| {
                selections.select_ranges([found.start..end])
            });
        });
    }

    /// Goes the same way as the search for `Next`, which for `?` is up.
    pub fn repeat_search(&mut self, to: Direction, window: &mut Window, cx: &mut Context<Self>) {
        let Some(query) = &self.search.query else {
            return;
        };
        let to = if query.to == to {
            Direction::Next
        } else {
            Direction::Prev
        };
        self.find(to, window, cx);
    }

    fn find(&mut self, to: Direction, window: &mut Window, cx: &mut Context<Self>) {
        let matches = self.matches(cx);
        let Some(query) = self.search.query.as_mut() else {
            return;
        };
        query.highlight = true;
        let text = query.pattern.text.clone();
        cx.notify();

        let editor = self.tab().editor.clone();
        let mode = editor.update(cx, |editor, cx| Mode::of(editor, window, cx));
        let buffer = editor.read(cx).buffer().read(cx).snapshot(cx);
        let newest = editor.read(cx).selections.newest_anchor();
        let reversed = newest.reversed;
        let newest = newest.start.to_offset(&buffer)..newest.end.to_offset(&buffer);
        let after =
            |at: MultiBufferOffset| at + buffer.chars_at(at).next().map_or(0, char::len_utf8);
        let before = |at: MultiBufferOffset| {
            at - buffer
                .reversed_chars_at(at)
                .next()
                .map_or(0, char::len_utf8)
        };
        let visual = mode == Mode::Visual;
        let current = match visual {
            // Vim searches from the cursor, which is one end of a visual selection.
            true if reversed => newest.start..after(newest.start),
            true => before(newest.end)..newest.end,
            false => newest.clone(),
        };
        let Some(index) = step(&matches, &current, to) else {
            self.notice = format!("not found: {text}");
            return;
        };
        let found = matches[index].clone();

        let selected = if visual {
            let start = if reversed {
                before(newest.end)
            } else {
                newest.start
            };
            if found.start >= start {
                start..after(found.start)
            } else {
                after(start)..found.start
            }
        } else if mode.is_helix() || mode == Mode::Off {
            found
        } else {
            found.start..found.start
        };
        editor.update(cx, |editor, cx| {
            let mut ranges = if mode == Mode::HelixSelect {
                editor.selections.disjoint_anchor_ranges().collect()
            } else {
                Vec::new()
            };
            ranges.push(buffer.anchor_before(selected.start)..buffer.anchor_before(selected.end));
            let effects = SelectionEffects::scroll(Autoscroll::fit());
            editor.change_selections(effects, window, cx, |selections| {
                selections.select_anchor_ranges(ranges)
            });
        });
    }

    pub fn search_selection(&mut self, cx: &mut Context<Self>) {
        cx.notify();
        let editor = self.tab().editor.read(cx);
        let selected = editor.selections.newest_anchor().range();
        let page = editor.buffer().read(cx).snapshot(cx);
        let selected = page.text_for_range(selected).collect::<String>();
        let pattern = if selected.chars().nth(1).is_some() {
            Some(Pattern::exact(regex::escape(&selected)))
        } else {
            self.word_pattern(cx)
        };
        if let Some(pattern) = pattern {
            self.set_search(pattern, Direction::Next);
        }
    }

    pub fn search_word(&mut self, to: Direction, window: &mut Window, cx: &mut Context<Self>) {
        cx.notify();
        if let Some(pattern) = self.word_pattern(cx)
            && self.set_search(pattern, to)
        {
            self.remember_position(cx);
            self.find_next(window, cx);
        }
    }

    fn word_pattern(&mut self, cx: &App) -> Option<Pattern> {
        let word = self.cursor(cx).and_then(|(buffer, point)| {
            let buffer = buffer.read(cx).snapshot();
            let (word, kind) = buffer.surrounding_word(point, None);
            let word = buffer.text_for_range(word).collect::<String>();
            (kind == Some(language::CharKind::Word)).then_some(word)
        });
        let Some(word) = word else {
            self.notice = "no word under the cursor".into();
            return None;
        };
        Some(Pattern::exact(format!(r"\b{}\b", regex::escape(&word))))
    }
}

#[cfg(test)]
mod tests {
    use super::{Case, Direction, Pattern, has_capital, step};

    #[test]
    fn step_wraps_in_both_directions() {
        let matches = [2..5, 8..9, 20..22];
        assert_eq!(step(&matches, &(0..0), Direction::Next), Some(0));
        assert_eq!(step(&matches, &(2..5), Direction::Next), Some(1));
        assert_eq!(step(&matches, &(2..2), Direction::Next), Some(1));
        assert_eq!(step(&matches, &(20..22), Direction::Next), Some(0));
        assert_eq!(step(&matches, &(8..9), Direction::Prev), Some(0));
        assert_eq!(step(&matches, &(2..5), Direction::Prev), Some(2));
        assert_eq!(step(&[], &(0..0), Direction::Next), None);
        assert_eq!(step(&[], &(0..0), Direction::Prev), None);
    }

    #[test]
    fn searching_and_replacing_agree_on_case() {
        for (text, case, sensitive) in [
            ("word", Case::Smart, false),
            ("Word", Case::Smart, true),
            ("word", Case::Sensitive, true),
            ("Word", Case::Insensitive, false),
        ] {
            let pattern = Pattern {
                text: text.into(),
                case,
            };
            assert_eq!(pattern.query().unwrap().case_sensitive(), sensitive);
            assert_eq!(!pattern.regex().unwrap().is_match("WORD"), sensitive);
        }
    }

    #[test]
    fn escapes_do_not_make_a_search_case_sensitive() {
        assert!(!has_capital(r"foo\Sbar\W"));
        assert!(has_capital(r"\SFoo"));
        assert!(has_capital(r"\\S"));
    }
}
