//! The fuzzy file picker, using the same matcher and file index as Zed's file finder.

use std::{
    collections::{BTreeMap, BTreeSet},
    ops::Range,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use fuzzy_nucleo::{MaxResults, StringMatchCandidate, StringMatchOptions};
use gpui::{App, Context, Entity, Task, TaskExt as _, Window};
use language::{Bias, Buffer, DiagnosticSeverity, Point, ToPoint as _};
use project::{
    Candidates, PathMatchCandidateSet,
    git_store::StatusEntry,
    lsp_store::{SymbolLocation, rust_analyzer_ext::run_flycheck},
};

use git::status::StageStatus;

use theme::ActiveTheme as _;

use crate::{
    Root, lsp,
    popup::{self, Look},
    render,
};

const LIMIT: usize = 100;

#[derive(Clone, Default)]
pub struct Match {
    /// Relative to the project root, for display.
    pub name: String,
    /// Byte offsets of the matched characters in `name`.
    pub positions: Vec<usize>,
    pub path: PathBuf,
    /// Set for buffers that are already loaded, with the position to go to if there is one.
    pub location: Option<(Entity<Buffer>, Option<Point>)>,
    /// Shown in place of `name`.
    pub text: Option<popup::Text>,
    /// Set for one of the project's symbols, whose file may not be loaded.
    pub symbol: Option<project::Symbol>,
}

pub struct Symbol {
    pub text: popup::Text,
    pub rows: Range<u32>,
}

#[derive(Default)]
pub struct Picker {
    pub query: String,
    pub matches: Vec<Match>,
    /// Open buffers or language server results to filter, instead of the project's files.
    locations: Option<Vec<Match>>,
    pub selected: usize,
    /// Enter was pressed before the matches for the current query arrived.
    confirm: bool,
    cancel: Arc<AtomicBool>,
    search: Option<Task<()>>,
    /// A project search that is still adding to `locations`.
    pub stream: Option<Task<()>>,
    /// Lists files with uncommitted changes, kept up to date while open.
    pub changes: bool,
    /// Lists errors and warnings, kept up to date while open.
    pub problems: bool,
    /// Lists the symbols that language servers find in the whole project.
    project_symbols: bool,
    /// The active file's symbols, by position. These are listed over the code, not in its place.
    pub symbols: BTreeMap<Point, Symbol>,
    /// The symbol that the code was last scrolled to.
    pub previewed: Option<Point>,
    /// Where the code was before.
    origin: Option<gpui::Point<f64>>,
    /// Where the list of symbols was last drawn.
    pub area: render::PopupArea,
    /// Set when choosing the agent that gets the comments.
    pub agents: Vec<crate::comments::Agent>,
    /// The project search stopped early.
    pub limited: bool,
}

impl Picker {
    pub fn locations(locations: Vec<Match>) -> Self {
        let mut picker = Self::default();
        picker.matches = locations.clone();
        picker.locations = Some(locations);
        picker
    }

    pub fn add_locations(&mut self, found: Vec<Match>) {
        self.locations.get_or_insert_default().extend(found);
    }

    /// The index in the list's first row, on a screen of `rows`.
    pub fn first_shown(&self, rows: u16) -> usize {
        let list_rows = usize::from(rows).saturating_sub(1).max(1);
        (self.selected + 1).saturating_sub(list_rows)
    }

    /// The selected symbol and its position.
    pub fn symbol(&self) -> Option<(Point, &Symbol)> {
        let (_, point) = self.matches.get(self.selected)?.location.as_ref()?;
        let point = (*point)?;
        Some((point, self.symbols.get(&point)?))
    }

    pub fn count(&self) -> String {
        let kind = if self.changes {
            "changed files"
        } else if self.problems {
            "errors and warnings"
        } else if !self.agents.is_empty() {
            "agents, choose who gets the comments"
        } else if self.project_symbols || !self.symbols.is_empty() {
            "symbols"
        } else if self.locations.is_some() {
            "results"
        } else {
            "files"
        };
        let more = if self.stream.is_some() || (self.project_symbols && self.search.is_some()) {
            ", searching"
        } else if self.limited {
            ", more not shown"
        } else {
            ""
        };
        format!(" {} {kind}{more} ", self.matches.len())
    }
}

/// For example `modified +3 -1, staged`.
fn describe(entry: &StatusEntry) -> String {
    let status = entry.status;
    let mut text = String::from(if status.is_conflicted() {
        "conflict"
    } else if status.is_untracked() {
        "untracked"
    } else if status.is_deleted() {
        "deleted"
    } else if status.is_created() {
        "added"
    } else {
        "modified"
    });
    if let Some(stat) = &entry.diff_stat {
        text += &format!(" +{} -{}", stat.added, stat.deleted);
    }
    match status.staging() {
        StageStatus::Staged => text += ", staged",
        StageStatus::PartiallyStaged => text += ", partly staged",
        StageStatus::Unstaged => {}
    }
    text
}

impl Drop for Picker {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
    }
}

impl Root {
    pub fn open_picker(&mut self, cx: &mut Context<Self>) {
        self.picker = Some(Picker::default());
        self.refresh_picker(cx);
        // Files outside a repository have no index yet. This is a no-op once the root is open.
        let root = self.search_root.clone();
        let index = self.project.update(cx, |project, cx| {
            project.find_or_create_worktree(root, true, cx)
        });
        cx.spawn(async move |this, cx| {
            index.await?;
            this.update(cx, |this, cx| this.refresh_picker(cx))
        })
        .detach_and_log_err(cx);
    }

    pub fn pick_change(&mut self, cx: &mut Context<Self>) {
        let mut picker = Picker::default();
        picker.changes = true;
        self.picker = Some(picker);
        self.refresh_picker(cx);
    }

    /// Lists the functions, types and so on in the active file, starting at the cursor's.
    pub fn pick_symbol(&mut self, cx: &mut Context<Self>) {
        cx.notify();
        let row = lsp::cursor_row(self, cx);
        let tab = self.tab();
        let buffer = tab.buffer.read(cx).snapshot();
        let path = tab.path.clone().unwrap_or_default();
        let mut texts = BTreeMap::new();
        let symbols = buffer
            .outline(Some(cx.theme().syntax()))
            .items
            .iter()
            .map(|item| {
                let point = item.selection_range.start.to_point(&buffer);
                let start = item.range.start.to_point(&buffer).row;
                let end = item.range.end.to_point(&buffer).row;
                let mut text = popup::text(&"  ".repeat(item.depth), Look::default());
                text.extend(item.text.char_indices().map(|(at, character)| {
                    let mut styles = item.highlight_ranges.iter();
                    let style = styles.find(|(range, _)| range.contains(&at));
                    let look = style.map_or_else(Look::default, |(_, style)| (*style).into());
                    (character, look)
                }));
                let symbol = Symbol {
                    text,
                    rows: start..end + 1,
                };
                texts.insert(point, symbol);
                Match {
                    name: item.text.to_string(),
                    path: path.clone(),
                    location: Some((tab.buffer.clone(), Some(point))),
                    ..Match::default()
                }
            })
            .collect::<Vec<_>>();
        if symbols.is_empty() {
            self.notice = "no symbols in this file".into();
            return;
        }
        let before = |found: &Match| {
            let point = found.location.as_ref().and_then(|(_, point)| *point);
            point.is_some_and(|point| point.row <= row)
        };
        let selected = symbols.iter().rposition(before).unwrap_or(0);
        let mut picker = Picker::locations(symbols);
        picker.symbols = texts;
        picker.origin = Some(
            tab.editor
                .clone()
                .update(cx, |editor, cx| editor.scroll_position(cx)),
        );
        picker.selected = selected;
        self.picker = Some(picker);
    }

    pub fn pick_problem(&mut self, cx: &mut Context<Self>) {
        let mut picker = Picker::locations(Vec::new());
        picker.problems = true;
        self.picker = Some(picker);
        self.list_problems(cx);
        // rust-analyzer only checks other files on a save, and an agent does not save in here.
        run_flycheck(self.project.clone(), None, cx).detach_and_log_err(cx);
    }

    /// Fills the list of errors and warnings, if it is open.
    pub fn list_problems(&mut self, cx: &mut Context<Self>) {
        cx.notify();
        if !self.picker.as_ref().is_some_and(|picker| picker.problems) {
            return;
        }
        let paths = self
            .project
            .read(cx)
            .diagnostic_summaries(false, cx)
            .filter(|(_, _, summary)| summary.error_count + summary.warning_count > 0)
            .map(|(path, _, _)| path)
            .collect::<BTreeSet<_>>();
        let limited = paths.len() > LIMIT;
        // Only an open file knows where its problems are.
        let buffers = self.project.update(cx, |project, cx| {
            let open = |path| project.open_buffer(path, cx);
            paths.into_iter().take(LIMIT).map(open).collect::<Vec<_>>()
        });
        let listing = cx.spawn(async move |this, cx| {
            let buffers = futures::future::join_all(buffers).await;
            this.update(cx, |this, cx| {
                let mut found = buffers
                    .into_iter()
                    .flatten()
                    .flat_map(|buffer| this.problems(buffer, cx))
                    .collect::<Vec<_>>();
                // Errors first. Files are already in order, and lines within them.
                found.sort_by_key(|(severity, _)| *severity);
                let mut found = found
                    .into_iter()
                    .map(|(_, found)| found)
                    .collect::<Vec<_>>();
                // cargo and rust-analyzer can both report the same one.
                found.dedup_by(|a, b| a.name == b.name);
                if let Some(picker) = this.picker.as_mut().filter(|picker| picker.problems) {
                    picker.locations = Some(found);
                    picker.limited = limited;
                    picker.stream = None;
                    this.refresh_picker(cx);
                }
            })
            .ok();
        });
        if let Some(picker) = self.picker.as_mut() {
            picker.stream = Some(listing);
        }
    }

    fn problems(&self, buffer: Entity<Buffer>, cx: &App) -> Vec<(DiagnosticSeverity, Match)> {
        let snapshot = buffer.read(cx).snapshot();
        let entries = snapshot
            .diagnostics_in_range::<_, Point>(Point::zero()..snapshot.max_point(), false)
            .filter(|entry| entry.diagnostic.is_primary)
            .collect::<Vec<_>>();
        entries
            .iter()
            .filter(|entry| !lsp::is_repeat(entry, &entries))
            .filter_map(|entry| {
                let severity = entry.diagnostic.severity;
                let kind = lsp::problem_kind(severity)?;
                let mut found = self.location(buffer.clone(), entry.range.start, cx)?;
                let place = found.name.split("  ").next()?;
                let message = entry.diagnostic.message.as_str().lines().next()?;
                found.name = format!("{place}  {kind}: {message}");
                Some((severity, found))
            })
            .collect()
    }

    fn changed_files(&self, cx: &App) -> Vec<Match> {
        let store = self.project.read(cx).git_store().read(cx);
        let mut files = store
            .repositories()
            .values()
            .flat_map(|repository| {
                let repository = repository.read(cx);
                repository.cached_status().filter_map(|entry| {
                    entry.status.has_changes().then(|| {
                        let path = repository.repo_path_to_abs_path(&entry.repo_path);
                        let shown = path.strip_prefix(&self.search_root).unwrap_or(&path);
                        Match {
                            name: format!("{}  {}", shown.display(), describe(&entry)),
                            path,
                            ..Match::default()
                        }
                    })
                })
            })
            .collect::<Vec<_>>();
        files.sort_by(|a, b| a.path.cmp(&b.path));
        files
    }

    /// Recomputes the matches, after typing or when the index changes.
    pub fn refresh_picker(&mut self, cx: &mut Context<Self>) {
        let changes = match &self.picker {
            Some(picker) if picker.changes => Some(self.changed_files(cx)),
            _ => None,
        };
        let Some(picker) = self.picker.as_mut() else {
            return;
        };
        if picker.project_symbols {
            self.find_symbols(cx);
            return;
        }
        if changes.is_some() {
            picker.locations = changes;
        }
        cx.notify();
        if let Some(locations) = &picker.locations {
            let query = picker.query.to_lowercase();
            picker.matches = locations
                .iter()
                .filter(|found| found.name.to_lowercase().contains(&query))
                .cloned()
                .collect();
            picker.selected = picker.selected.min(picker.matches.len().saturating_sub(1));
            return;
        }
        let worktrees = self
            .project
            .read(cx)
            .visible_worktrees(cx)
            .map(|worktree| worktree.read(cx).snapshot())
            .collect::<Vec<_>>();

        picker.cancel.store(true, Ordering::Release);
        if picker.query.trim().is_empty() {
            picker.search = None;
            picker.matches = worktrees
                .iter()
                .flat_map(|worktree| {
                    worktree.files(false, 0).map(|entry| Match {
                        name: entry.path.as_unix_str().to_string(),
                        path: worktree.absolutize(&entry.path),
                        ..Match::default()
                    })
                })
                .take(LIMIT)
                .collect();
            picker.selected = picker.selected.min(picker.matches.len().saturating_sub(1));
            return;
        }

        picker.cancel = Arc::new(AtomicBool::new(false));
        let cancel = picker.cancel.clone();
        let query = picker.query.clone();
        let executor = cx.background_executor().clone();
        picker.search = Some(cx.spawn(async move |this, cx| {
            let sets = worktrees
                .iter()
                .map(|snapshot| PathMatchCandidateSet {
                    snapshot: snapshot.clone(),
                    include_ignored: false,
                    include_root_name: false,
                    candidates: Candidates::Files,
                })
                .collect();
            let options = fuzzy_nucleo::PathMatchOptions {
                max_results: fuzzy_nucleo::MaxResults::limit::<LIMIT>(),
                cancel_flag: Some(cancel.clone()),
                ..Default::default()
            };
            let found = fuzzy_nucleo::match_path_sets(sets, &query, &None, options, executor).await;
            if cancel.load(Ordering::Acquire) {
                return;
            }
            let matches = found
                .into_iter()
                .filter_map(|found| {
                    let worktree = worktrees
                        .iter()
                        .find(|worktree| worktree.id().to_usize() == found.worktree_id)?;
                    Some(Match {
                        name: found.path.as_unix_str().to_string(),
                        positions: found.positions,
                        path: worktree.absolutize(&found.path),
                        ..Match::default()
                    })
                })
                .collect::<Vec<_>>();
            this.update(cx, |this, cx| this.found(matches, cx)).ok();
        }));
    }

    fn found(&mut self, matches: Vec<Match>, cx: &mut Context<Self>) {
        if let Some(picker) = self.picker.as_mut() {
            picker.selected = picker.selected.min(matches.len().saturating_sub(1));
            picker.matches = matches;
            picker.search = None;
            if std::mem::take(&mut picker.confirm) {
                self.confirm_picker(cx);
            }
            cx.notify();
        }
    }

    pub fn pick_project_symbol(&mut self, cx: &mut Context<Self>) {
        cx.notify();
        let project = self.project.read(cx);
        if project.language_server_statuses(cx).next().is_none() {
            self.notice = "no language server yet: open a file of the project first".into();
            return;
        }
        let mut picker = Picker::default();
        picker.project_symbols = true;
        self.picker = Some(picker);
        self.refresh_picker(cx);
    }

    fn find_symbols(&mut self, cx: &mut Context<Self>) {
        let Some(picker) = self.picker.as_mut() else {
            return;
        };
        let query = picker.query.clone();
        let symbols = self
            .project
            .update(cx, |project, cx| project.symbols(&query, cx));
        picker.search = Some(cx.spawn(async move |this, cx| {
            let symbols = symbols.await;
            this.update(cx, |this, cx| {
                let symbols = symbols.unwrap_or_else(|error| {
                    this.notice = format!("{error:#}");
                    Vec::new()
                });
                let matches = this.symbol_matches(symbols, &query, cx);
                this.found(matches, cx);
            })
            .ok();
        }));
    }

    /// The best matches first, as in Zed. Servers have an order of their own.
    fn symbol_matches(&self, symbols: Vec<project::Symbol>, query: &str, cx: &App) -> Vec<Match> {
        let project = self.project.read(cx);
        let symbols = symbols
            .into_iter()
            .filter_map(|symbol| {
                let SymbolLocation::InProject(path) = &symbol.path else {
                    return None;
                };
                let entry = project.entry_for_path(path, cx)?;
                let path = project.absolute_path(path, cx)?;
                (!entry.is_ignored).then_some((symbol, path))
            })
            .collect::<Vec<_>>();
        let candidates = symbols
            .iter()
            .enumerate()
            .map(|(id, (symbol, _))| StringMatchCandidate::new(id, symbol.label.filter_text()))
            .collect::<Vec<_>>();
        // rust-analyzer takes paths, such as `stock::Item`, and returns names.
        let name = query.rsplit("::").next().unwrap_or(query);
        let options = StringMatchOptions {
            max_results: MaxResults::limit::<LIMIT>(),
            ..Default::default()
        };
        let muted = Look {
            color: Some(cx.theme().colors().text_muted),
            ..Look::default()
        };
        fuzzy_nucleo::match_strings(&candidates, name, options)
            .into_iter()
            .filter_map(|found| {
                let (symbol, path) = symbols.get(found.candidate_id)?;
                let start = symbol.label.filter_range.start;
                let positions = found.positions.iter().map(|at| at + start);
                let mut text = popup::label(&symbol.label, &positions.collect::<Vec<_>>(), cx);
                let shown = path.strip_prefix(&self.search_root).unwrap_or(path);
                let row = symbol.range.start.0.row + 1;
                let place = format!("  {}:{row}", shown.display());
                text.extend(popup::text(&place, muted));
                Some(Match {
                    path: path.clone(),
                    text: Some(text),
                    symbol: Some(symbol.clone()),
                    ..Match::default()
                })
            })
            .collect()
    }

    fn open_symbol(&mut self, symbol: project::Symbol, path: PathBuf, cx: &mut Context<Self>) {
        let buffer = self.project.update(cx, |project, cx| {
            project.open_buffer_for_symbol(&symbol, cx)
        });
        let window = self.window;
        cx.spawn(async move |this, cx| {
            let buffer = buffer.await;
            window.update(cx, |_, window, cx| {
                this.update(cx, |this, cx| {
                    match buffer {
                        Ok(buffer) => {
                            let text = buffer.read(cx);
                            let start = text.clip_point_utf16(symbol.range.start, Bias::Left);
                            let point = text.point_utf16_to_point(start);
                            this.jump(buffer, path, Some(point), window, cx);
                        }
                        Err(error) => this.notice = format!("{error:#}"),
                    }
                    cx.notify();
                })
            })?
        })
        .detach_and_log_err(cx);
    }

    fn confirm_picker(&mut self, cx: &mut Context<Self>) {
        let Some(picker) = self.picker.as_mut() else {
            return;
        };
        if picker.search.is_some() {
            picker.confirm = true;
            return;
        }
        if let Some(chosen) = picker.matches.get(picker.selected) {
            let Match {
                path,
                location,
                symbol,
                ..
            } = chosen.clone();
            let review = picker.changes;
            self.explain = picker.problems;
            let agents = std::mem::take(&mut picker.agents);
            self.picker = None;
            if !agents.is_empty() {
                self.agent_picked(&agents, &path, cx);
                return;
            }
            if let Some(symbol) = symbol {
                self.open_symbol(symbol, path, cx);
                return;
            }
            match location {
                Some((buffer, point)) => {
                    let window = self.window;
                    // The window is already being updated while a key is handled.
                    cx.spawn(async move |this, cx| {
                        window.update(cx, |_, window, cx| {
                            this.update(cx, |this, cx| this.jump(buffer, path, point, window, cx))
                        })?
                    })
                    .detach_and_log_err(cx);
                }
                None => self.open_file(path, review, cx),
            }
        }
    }

    fn close_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let origin = self.picker.take().and_then(|picker| picker.origin);
        if let Some(origin) = origin {
            self.tab().editor.clone().update(cx, |editor, cx| {
                editor.set_scroll_position(origin, window, cx);
            });
        }
    }

    pub fn picker_click(
        &mut self,
        (column, row): (u16, u16),
        rows: u16,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(picker) = self
            .picker
            .as_mut()
            .filter(|picker| !picker.symbols.is_empty())
        {
            let (area, row) = (&picker.area, usize::from(row));
            if !area.columns.contains(&usize::from(column)) || !area.rows.contains(&row) {
                self.close_picker(window, cx);
            } else if let Some(row) = row.checked_sub(area.rows.start + render::SYMBOL_LIST_TOP)
                && row < area.step
            {
                picker.selected = area.scrolled + row;
                self.confirm_picker(cx);
            }
            return;
        }
        if let Some(picker) = self.picker.as_mut()
            && let Some(row) = usize::from(row).checked_sub(1)
            && picker.first_shown(rows) + row < picker.matches.len()
        {
            picker.selected = picker.first_shown(rows) + row;
            self.confirm_picker(cx);
        }
    }

    pub fn picker_key(&mut self, key: KeyEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(picker) = self.picker.as_mut() else {
            return;
        };
        cx.notify();
        let control = key.modifiers.contains(KeyModifiers::CONTROL);
        let last = picker.matches.len().saturating_sub(1);
        match key.code {
            KeyCode::Esc => self.close_picker(window, cx),
            KeyCode::Char('c') if control => self.close_picker(window, cx),
            KeyCode::Enter => self.confirm_picker(cx),
            KeyCode::Up | KeyCode::BackTab => {
                picker.selected = picker.selected.checked_sub(1).unwrap_or(last)
            }
            KeyCode::Char('p' | 'k') if control => {
                picker.selected = picker.selected.checked_sub(1).unwrap_or(last)
            }
            KeyCode::Down | KeyCode::Tab => {
                picker.selected = if picker.selected >= last {
                    0
                } else {
                    picker.selected + 1
                }
            }
            KeyCode::Char('n' | 'j') if control => {
                picker.selected = if picker.selected >= last {
                    0
                } else {
                    picker.selected + 1
                }
            }
            KeyCode::Backspace => {
                picker.query.pop();
                self.picker_query_changed(cx);
            }
            KeyCode::Char('u') if control => {
                picker.query.clear();
                self.picker_query_changed(cx);
            }
            KeyCode::Char(character) if !control && !key.modifiers.contains(KeyModifiers::ALT) => {
                picker.query.push(character);
                self.picker_query_changed(cx);
            }
            _ => {}
        }
    }

    pub fn picker_query_changed(&mut self, cx: &mut Context<Self>) {
        if let Some(picker) = self.picker.as_mut() {
            picker.selected = 0;
            picker.confirm = false;
        }
        self.refresh_picker(cx);
    }
}
