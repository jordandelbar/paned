//! `/`, `?`, `n`, `N`, `*` and project search, using Zed's search engine.

use std::{ops::Range, rc::Rc};

use anyhow::Result;
use editor::{Anchor, Editor, SelectionEffects, scroll::Autoscroll};
use gpui::{App, Context, Entity, Window};
use language::{Buffer, Point, Selection, ToOffset as _};
use project::search::{SearchQuery, SearchResult};
use util::paths::PathMatcher;

use crate::{
    app::{
        Root,
        prompt::{Prompt, PromptKind},
    },
    picker::{Kind, Picker},
    zed::mode::Mode,
};

/// Project search stops here; the picker's own filter narrows the rest.
const LIMIT: usize = 1000;

#[derive(PartialEq)]
pub enum Case {
    /// Capitals only matter if the pattern has one.
    Smart,
    Exact,
}

/// The parser's message spans several lines and ends with the reason.
pub fn bad_pattern(error: &dyn std::fmt::Display) -> String {
    let error = format!("{error:#}");
    let reason = error.lines().last().unwrap_or_default().trim();
    format!("bad pattern: {reason}")
}

type Matches = Rc<Vec<Range<usize>>>;

struct Query {
    text: String,
    compiled: SearchQuery,
    backwards: bool,
    /// Escape hides the highlights, while `n` still repeats the search.
    highlight: bool,
    /// Matches in one version of one buffer.
    cache: Option<(Entity<Buffer>, clock::Global, Matches)>,
}

#[derive(Default)]
pub struct Search {
    query: Option<Query>,
    /// The selections and search from before the prompt, as typing previews matches.
    origin: Option<(Vec<Selection<Anchor>>, Option<Query>)>,
}

impl Search {
    pub fn is_set(&self) -> bool {
        self.query.is_some()
    }

    pub fn text(&self) -> Option<&str> {
        self.query.as_ref().map(|query| query.text.as_str())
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

fn build(pattern: &str, case_sensitive: bool, one_match_per_line: bool) -> Result<SearchQuery> {
    SearchQuery::regex(
        pattern,
        false,
        case_sensitive,
        false,
        one_match_per_line,
        PathMatcher::default(),
        PathMatcher::default(),
        false,
        None::<Vec<Entity<Buffer>>>,
    )
}

/// Smart case: a capital letter makes the search case sensitive, but not one in an escape (`\S`).
pub fn has_capital(pattern: &str) -> bool {
    let mut escaped = false;
    pattern.chars().any(|character| {
        let literal = !escaped;
        escaped = literal && character == '\\';
        literal && character.is_uppercase()
    })
}

/// The next match from the `current` range, wrapping around the ends of the file.
fn step(matches: &[Range<usize>], current: &Range<usize>, backwards: bool) -> Option<usize> {
    if backwards {
        let before = matches
            .iter()
            .rposition(|found| found.start < current.start);
        before.or(matches.len().checked_sub(1))
    } else {
        let after =
            |found: &Range<usize>| found.start > current.start && found.start >= current.end;
        let after = matches.iter().position(after);
        after.or((!matches.is_empty()).then_some(0))
    }
}

fn offset(editor: &Editor, anchor: Anchor, cx: &App) -> usize {
    editor
        .buffer()
        .read(cx)
        .snapshot(cx)
        .anchor_to_buffer_anchor(anchor)
        .map_or(0, |(anchor, buffer)| anchor.to_offset(buffer))
}

impl Root {
    /// Matches in the active buffer, for stepping and for highlighting.
    // ponytail: searches the whole buffer on the main thread after each edit; move it to the
    // background if typing lags in huge files.
    pub fn matches(&mut self, cx: &App) -> Matches {
        let buffer = self.tab().buffer.clone();
        let Some(query) = self.search.query.as_mut() else {
            return Rc::default();
        };
        let snapshot = buffer.read(cx).snapshot();
        if let Some((cached, version, matches)) = &query.cache
            && *cached == buffer
            && version == snapshot.version()
        {
            return matches.clone();
        }
        let found = cx
            .foreground_executor()
            .block_on(query.compiled.search(&snapshot, None));
        let matches = Rc::new(found);
        query.cache = Some((buffer, snapshot.version().clone(), matches.clone()));
        matches
    }

    /// How many matches there are, and which one the cursor is on.
    pub fn match_count(&mut self, cx: &App) -> Option<String> {
        if !self.search.is_shown() {
            return None;
        }
        let matches = self.matches(cx);
        let tab = self.tab();
        let head = tab.buffer.read(cx).point_to_offset(tab.cursor(cx));
        let current = matches.iter().position(|found| found.contains(&head));
        Some(match current {
            Some(index) => format!("match {} of {}", index + 1, matches.len()),
            None if matches.len() == 1 => "1 match".into(),
            None => format!("{} matches", matches.len()),
        })
    }

    pub fn set_search(&mut self, text: &str, backwards: bool, case: Case) -> bool {
        match build(text, case == Case::Exact || has_capital(text), false) {
            Ok(compiled) => {
                self.search.query = Some(Query {
                    text: text.into(),
                    compiled,
                    backwards,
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

    /// Undoes what previewing a search did to the selections.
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

    /// Returns to the state from before the search prompt opened.
    pub fn restore_origin(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.restore_selections(window, cx);
        if let Some((_, query)) = self.search.origin.take() {
            self.search.query = query;
        }
    }

    /// Shows the first match for a half typed search.
    pub fn preview_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Prompt {
            kind: PromptKind::Search { backwards },
            text,
        }) = self.prompt.clone()
        else {
            return;
        };
        self.restore_selections(window, cx);
        self.search.query = None;
        // Half typed patterns are often invalid, which only matters once Enter is pressed.
        if !text.is_empty() && self.set_search(&text, backwards, Case::Smart) {
            self.find_next(false, window, cx);
        }
        self.notice.clear();
    }

    pub fn find_next(&mut self, reverse: bool, window: &mut Window, cx: &mut Context<Self>) {
        let matches = self.matches(cx);
        let Some(query) = self.search.query.as_mut() else {
            return;
        };
        query.highlight = true;
        let backwards = query.backwards != reverse;
        let text = query.text.clone();
        cx.notify();

        let editor = self.tab().editor.clone();
        let mode = editor.update(cx, |editor, cx| Mode::of(editor, window, cx));
        let buffer = self.tab().buffer.read(cx).snapshot();
        let (newest, tail) = {
            let editor = editor.read(cx);
            let newest = editor.selections.newest_anchor();
            let range = offset(editor, newest.start, cx)..offset(editor, newest.end, cx);
            (range, newest.reversed)
        };
        let reversed = tail;
        let after = |at: usize| at + buffer.chars_at(at).next().map_or(0, char::len_utf8);
        let before = |at: usize| {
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
        let Some(index) = step(&matches, &current, backwards) else {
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
        } else if mode.is_helix() {
            found
        } else {
            found.start..found.start
        };
        editor.update(cx, |editor, cx| {
            let snapshot = editor.buffer().read(cx).snapshot(cx);
            let anchor = |at| snapshot.anchor_in_buffer(buffer.anchor_before(at));
            let (Some(start), Some(end)) = (anchor(selected.start), anchor(selected.end)) else {
                return;
            };
            // Helix keeps the earlier selections while in select mode.
            let mut ranges = if mode == Mode::HelixSelect {
                editor.selections.disjoint_anchor_ranges().collect()
            } else {
                Vec::new()
            };
            ranges.push(start..end);
            let effects = SelectionEffects::scroll(Autoscroll::fit());
            editor.change_selections(effects, window, cx, |selections| {
                selections.select_anchor_ranges(ranges)
            });
        });
    }

    /// `*` in Helix makes the selection the search text, and stays in place.
    pub fn search_selection(&mut self, cx: &mut Context<Self>) {
        cx.notify();
        let editor = self.tab().editor.read(cx);
        let newest = editor.selections.newest_anchor();
        let selected = offset(editor, newest.start, cx)..offset(editor, newest.end, cx);
        let buffer = self.tab().buffer.read(cx);
        let selected = buffer.text_for_range(selected).collect::<String>();
        let pattern = if selected.chars().nth(1).is_some() {
            Some(regex::escape(&selected))
        } else {
            self.word_pattern(cx)
        };
        if let Some(pattern) = pattern {
            self.set_search(&pattern, false, Case::Exact);
        }
    }

    /// `*` and `#` in Vim jump to another use of the word under the cursor.
    pub fn search_word(&mut self, backwards: bool, window: &mut Window, cx: &mut Context<Self>) {
        cx.notify();
        if let Some(pattern) = self.word_pattern(cx)
            && self.set_search(&pattern, backwards, Case::Exact)
        {
            self.remember_position(cx);
            self.find_next(false, window, cx);
        }
    }

    fn word_pattern(&mut self, cx: &App) -> Option<String> {
        let tab = self.tab();
        let buffer = tab.buffer.read(cx).snapshot();
        let (word, kind) = buffer.surrounding_word(tab.cursor(cx), None);
        if kind != Some(language::CharKind::Word) {
            self.notice = "no word under the cursor".into();
            return None;
        }
        let word = buffer.text_for_range(word).collect::<String>();
        Some(format!(r"\b{}\b", regex::escape(&word)))
    }

    /// Lists matches from the whole project, including unsaved edits, as they are found.
    pub fn search_project(&mut self, text: &str, cx: &mut Context<Self>) {
        // This also highlights the text, and lets `n` continue, in the file that gets picked.
        if text.is_empty() || !self.set_search(text, false, Case::Smart) {
            return;
        }
        let Ok(query) = build(text, has_capital(text), true) else {
            return;
        };
        let text = text.to_string();
        let root = self.search_root.clone();
        let index = self.project.update(cx, |project, cx| {
            project.find_or_create_worktree(root, true, cx)
        });
        let mut picker = Picker::new(Kind::Results, Vec::new());
        picker.stream = Some(cx.spawn(async move |this, cx| {
            let mut limited = false;
            let mut total = 0;
            if index.await.is_ok()
                && let Ok(results) = this.update(cx, |this, cx| {
                    this.project
                        .update(cx, |project, cx| project.search(query, cx))
                })
            {
                while let Ok(result) = results.rx.recv().await {
                    match result {
                        SearchResult::Buffer { buffer, ranges } => {
                            let added = this.update(cx, |this, cx| {
                                let points = ranges
                                    .iter()
                                    .map(|range| {
                                        language::ToPoint::to_point(&range.start, buffer.read(cx))
                                    })
                                    .take(LIMIT - total)
                                    .collect::<Vec<Point>>();
                                let found = points
                                    .into_iter()
                                    .filter_map(|point| this.location(buffer.clone(), point, cx))
                                    .collect::<Vec<_>>();
                                let added = found.len();
                                if let Some(picker) = this.picker.as_mut() {
                                    picker.add(found);
                                }
                                this.refresh_picker(cx);
                                added
                            });
                            total += added.unwrap_or(0);
                        }
                        SearchResult::LimitReached => limited = true,
                        SearchResult::WaitingForScan | SearchResult::Searching => {}
                    }
                    if total >= LIMIT {
                        limited = true;
                        break;
                    }
                }
            }
            this.update(cx, |this, cx| {
                if total == 0 {
                    this.picker = None;
                    this.notice = format!("not found in the project: {text}");
                } else if let Some(picker) = this.picker.as_mut() {
                    picker.stream = None;
                    picker.limited = limited;
                }
                cx.notify();
            })
            .ok();
        }));
        self.picker = Some(picker);
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::{has_capital, step};

    #[test]
    fn step_wraps_in_both_directions() {
        let matches = [2..5, 8..9, 20..22];
        assert_eq!(step(&matches, &(0..0), false), Some(0));
        assert_eq!(step(&matches, &(2..5), false), Some(1));
        assert_eq!(step(&matches, &(2..2), false), Some(1));
        assert_eq!(step(&matches, &(20..22), false), Some(0));
        assert_eq!(step(&matches, &(8..9), true), Some(0));
        assert_eq!(step(&matches, &(2..5), true), Some(2));
        assert_eq!(step(&[], &(0..0), false), None);
        assert_eq!(step(&[], &(0..0), true), None);
    }

    #[test]
    fn escapes_do_not_make_a_search_case_sensitive() {
        assert!(!has_capital(r"foo\Sbar\W"));
        assert!(has_capital(r"\SFoo"));
        assert!(has_capital(r"\\S"));
    }
}
