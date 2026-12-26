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

use theme::{ActiveTheme as _, StatusColors};

use crate::{
    Root,
    comments::Agent,
    lsp,
    popup::{self, Look},
    render::{self, Cell},
};

const LIMIT: usize = 100;

/// What Enter does with an entry.
#[derive(Clone)]
pub enum Target {
    /// Not loaded yet.
    File(PathBuf),
    Buffer {
        buffer: Entity<Buffer>,
        path: PathBuf,
        /// Stays where the cursor was if not set.
        point: Option<Point>,
    },
    /// One of the project's symbols, whose file may not be loaded.
    Symbol {
        symbol: Box<project::Symbol>,
        path: PathBuf,
    },
    Agent(Agent),
}

#[derive(Clone)]
pub struct Match {
    /// Relative to the project root if it is a path. Empty if `details` say it all.
    pub name: String,
    /// Byte offsets of the matched characters in `name`.
    pub positions: Vec<usize>,
    /// Shown after the name.
    pub details: popup::Text,
    pub target: Target,
}

impl Match {
    pub fn new(name: String, target: Target) -> Self {
        Self {
            name,
            positions: Vec::new(),
            details: popup::Text::new(),
            target,
        }
    }

    pub fn with_details(self, details: popup::Text) -> Self {
        Self { details, ..self }
    }

    /// Whether it has the lowercase `query` in the text that is shown.
    fn contains(&self, query: &str) -> bool {
        let details = self.details.iter().map(|(character, _)| character);
        let text = format!("{}  {}", self.name, details.collect::<String>());
        text.to_lowercase().contains(query)
    }

    /// The position in a file that is loaded.
    pub fn point(&self) -> Option<Point> {
        match &self.target {
            Target::Buffer { point, .. } => *point,
            _ => None,
        }
    }

    pub fn is_same(&self, other: &Self) -> bool {
        self.name == other.name && self.details == other.details
    }
}

pub struct Symbol {
    pub text: popup::Text,
    pub rows: Range<u32>,
}

/// The active file's symbols, which are listed over the code and not in its place.
pub struct Outline {
    pub symbols: BTreeMap<Point, Symbol>,
    /// The symbol that the code was last scrolled to.
    pub previewed: Option<Point>,
    /// Where the code was before.
    origin: gpui::Point<f64>,
    /// Where the list was last drawn.
    pub area: render::PopupArea,
}

pub enum Kind {
    /// The project's files, by fuzzy search.
    Files,
    /// Files with uncommitted changes, kept up to date while open.
    Changes,
    /// Errors and warnings, kept up to date while open.
    Problems,
    /// Open buffers, or places in files.
    Results,
    /// Who gets the comments.
    Agents,
    Outline(Outline),
    /// The symbols that language servers find in the whole project.
    ProjectSymbols,
}

pub struct Picker {
    pub kind: Kind,
    pub query: String,
    pub matches: Vec<Match>,
    /// What `query` filters, for the kinds that do not search on their own.
    entries: Vec<Match>,
    pub selected: usize,
    /// Enter was pressed before the matches for the current query arrived.
    confirm: bool,
    cancel: Arc<AtomicBool>,
    search: Option<Task<()>>,
    /// Still adding to `entries`.
    pub stream: Option<Task<()>>,
    /// There are more than those in `entries`.
    pub limited: bool,
}

impl Picker {
    pub fn new(kind: Kind, entries: Vec<Match>) -> Self {
        Self {
            kind,
            query: String::new(),
            matches: entries.clone(),
            entries,
            selected: 0,
            confirm: false,
            cancel: Arc::default(),
            search: None,
            stream: None,
            limited: false,
        }
    }

    pub fn add(&mut self, found: Vec<Match>) {
        self.entries.extend(found);
    }

    /// The index in the list's first row, on a screen of `rows`.
    pub fn first_shown(&self, rows: u16) -> usize {
        let list_rows = usize::from(rows).saturating_sub(1).max(1);
        (self.selected + 1).saturating_sub(list_rows)
    }

    fn last(&self) -> usize {
        self.matches.len().saturating_sub(1)
    }

    fn select_previous(&mut self) {
        self.selected = self.selected.checked_sub(1).unwrap_or(self.last());
    }

    fn select_next(&mut self) {
        self.selected = if self.selected >= self.last() {
            0
        } else {
            self.selected + 1
        };
    }

    /// Without going around the ends, as for the wheel.
    pub fn scroll(&mut self, rows: isize) {
        self.selected = self.selected.saturating_add_signed(rows).min(self.last());
    }

    /// Replaces the matches, and stays on the same row if there still is one.
    fn show(&mut self, matches: Vec<Match>) {
        self.matches = matches;
        self.selected = self.selected.min(self.last());
    }

    /// The selected symbol of the active file, and its position.
    pub fn symbol(&self) -> Option<(Point, &Symbol)> {
        let Kind::Outline(outline) = &self.kind else {
            return None;
        };
        let point = self.matches.get(self.selected)?.point()?;
        Some((point, outline.symbols.get(&point)?))
    }

    pub fn count(&self) -> String {
        let kind = match self.kind {
            Kind::Files => "files",
            Kind::Changes => "changed files",
            Kind::Problems => "errors and warnings",
            Kind::Results => "results",
            Kind::Agents => "agents, choose who gets the comments",
            Kind::Outline(_) | Kind::ProjectSymbols => "symbols",
        };
        let asking = matches!(self.kind, Kind::ProjectSymbols) && self.search.is_some();
        let more = if self.stream.is_some() || asking {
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
fn describe(entry: &StatusEntry, colors: &StatusColors) -> popup::Text {
    let status = entry.status;
    let plain = Look::default();
    let kind = if status.is_conflicted() {
        "conflict"
    } else if status.is_untracked() {
        "untracked"
    } else if status.is_deleted() {
        "deleted"
    } else if status.is_created() {
        "added"
    } else {
        "modified"
    };
    let mut text = popup::text(kind, plain);
    if let Some(stat) = &entry.diff_stat {
        let (added, deleted) = (format!("+{}", stat.added), format!("-{}", stat.deleted));
        text.push((' ', plain));
        text.extend(popup::text(&added, Look::colored(colors.created)));
        text.push((' ', plain));
        text.extend(popup::text(&deleted, Look::colored(colors.deleted)));
    }
    let staged = match status.staging() {
        StageStatus::Staged => ", staged",
        StageStatus::PartiallyStaged => ", partly staged",
        StageStatus::Unstaged => "",
    };
    text.extend(popup::text(staged, plain));
    text
}

impl Drop for Picker {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
    }
}

impl Root {
    pub fn open_picker(&mut self, cx: &mut Context<Self>) {
        self.picker = Some(Picker::new(Kind::Files, Vec::new()));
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
        self.picker = Some(Picker::new(Kind::Changes, Vec::new()));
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
                let target = Target::Buffer {
                    buffer: tab.buffer.clone(),
                    path: path.clone(),
                    point: Some(point),
                };
                Match::new(item.text.to_string(), target)
            })
            .collect::<Vec<_>>();
        if symbols.is_empty() {
            self.notice = "no symbols in this file".into();
            return;
        }
        let before = |found: &Match| found.point().is_some_and(|point| point.row <= row);
        let selected = symbols.iter().rposition(before).unwrap_or(0);
        let editor = tab.editor.clone();
        let outline = Outline {
            symbols: texts,
            previewed: None,
            origin: editor.update(cx, |editor, cx| editor.scroll_position(cx)),
            area: render::PopupArea::default(),
        };
        let mut picker = Picker::new(Kind::Outline(outline), symbols);
        picker.selected = selected;
        self.picker = Some(picker);
    }

    pub fn pick_problem(&mut self, cx: &mut Context<Self>) {
        self.picker = Some(Picker::new(Kind::Problems, Vec::new()));
        self.list_problems(cx);
        // rust-analyzer only checks other files on a save, and an agent does not save in here.
        run_flycheck(self.project.clone(), None, cx).detach_and_log_err(cx);
    }

    /// Fills the list of errors and warnings, if it is open.
    pub fn list_problems(&mut self, cx: &mut Context<Self>) {
        cx.notify();
        let listed = |picker: &Picker| matches!(picker.kind, Kind::Problems);
        if !self.picker.as_ref().is_some_and(listed) {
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
                found.dedup_by(|a, b| a.is_same(b));
                if let Some(picker) = this.picker.as_mut().filter(|picker| listed(picker)) {
                    picker.entries = found;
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
                let found = self.location(buffer.clone(), entry.range.start, cx)?;
                let message = entry.diagnostic.message.as_str().lines().next()?;
                let color = lsp::severity_color(severity, cx.theme().status());
                let mut details = popup::text(&format!("{kind}:"), Look::colored(color));
                details.extend(popup::text(&format!(" {message}"), Look::default()));
                Some((severity, found.with_details(details)))
            })
            .collect()
    }

    fn changed_files(&self, cx: &App) -> Vec<Match> {
        let store = self.project.read(cx).git_store().read(cx);
        let colors = cx.theme().status();
        let mut files = store
            .repositories()
            .values()
            .flat_map(|repository| {
                let repository = repository.read(cx);
                repository.cached_status().filter_map(|entry| {
                    entry.status.has_changes().then(|| {
                        let path = repository.repo_path_to_abs_path(&entry.repo_path);
                        let shown = path.strip_prefix(&self.search_root).unwrap_or(&path);
                        let found =
                            Match::new(shown.display().to_string(), Target::File(path.clone()));
                        (path, found.with_details(describe(&entry, colors)))
                    })
                })
            })
            .collect::<Vec<_>>();
        files.sort_by(|(a, _), (b, _)| a.cmp(b));
        files.into_iter().map(|(_, found)| found).collect()
    }

    /// Recomputes the matches, after typing or when the index changes.
    pub fn refresh_picker(&mut self, cx: &mut Context<Self>) {
        let Some(picker) = &self.picker else {
            return;
        };
        match picker.kind {
            Kind::Files => self.find_files(cx),
            Kind::ProjectSymbols => self.find_symbols(cx),
            Kind::Changes => {
                let files = self.changed_files(cx);
                self.filter_entries(Some(files), cx);
            }
            Kind::Problems | Kind::Results | Kind::Agents | Kind::Outline(_) => {
                self.filter_entries(None, cx);
            }
        }
    }

    fn filter_entries(&mut self, new: Option<Vec<Match>>, cx: &mut Context<Self>) {
        let Some(picker) = self.picker.as_mut() else {
            return;
        };
        if let Some(entries) = new {
            picker.entries = entries;
        }
        let query = picker.query.to_lowercase();
        let entries = picker.entries.iter();
        let matches = entries.filter(|found| found.contains(&query));
        picker.show(matches.cloned().collect());
        cx.notify();
    }

    fn find_files(&mut self, cx: &mut Context<Self>) {
        let Some(picker) = self.picker.as_mut() else {
            return;
        };
        cx.notify();
        let worktrees = self
            .project
            .read(cx)
            .visible_worktrees(cx)
            .map(|worktree| worktree.read(cx).snapshot())
            .collect::<Vec<_>>();

        picker.cancel.store(true, Ordering::Release);
        if picker.query.trim().is_empty() {
            picker.search = None;
            let files = worktrees.iter().flat_map(|worktree| {
                worktree.files(false, 0).map(|entry| {
                    let target = Target::File(worktree.absolutize(&entry.path));
                    Match::new(entry.path.as_unix_str().to_string(), target)
                })
            });
            picker.show(files.take(LIMIT).collect());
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
                    let target = Target::File(worktree.absolutize(&found.path));
                    Some(Match {
                        positions: found.positions,
                        ..Match::new(found.path.as_unix_str().to_string(), target)
                    })
                })
                .collect::<Vec<_>>();
            this.update(cx, |this, cx| this.found(matches, cx)).ok();
        }));
    }

    fn found(&mut self, matches: Vec<Match>, cx: &mut Context<Self>) {
        if let Some(picker) = self.picker.as_mut() {
            picker.show(matches);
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
        self.picker = Some(Picker::new(Kind::ProjectSymbols, Vec::new()));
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
        let muted = Look::colored(cx.theme().colors().text_muted);
        fuzzy_nucleo::match_strings(&candidates, name, options)
            .into_iter()
            .filter_map(|found| {
                let (symbol, path) = symbols.get(found.candidate_id)?;
                let start = symbol.label.filter_range.start;
                let positions = found.positions.iter().map(|at| at + start);
                let mut text = popup::label(&symbol.label, &positions.collect::<Vec<_>>(), cx);
                let place = self.place(path, symbol.range.start.0.row);
                text.extend(popup::text(&format!("  {place}"), muted));
                let target = Target::Symbol {
                    symbol: Box::new(symbol.clone()),
                    path: path.clone(),
                };
                Some(Match::new(String::new(), target).with_details(text))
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
        let Some(chosen) = picker.matches.get(picker.selected) else {
            return;
        };
        let target = chosen.target.clone();
        let review = matches!(picker.kind, Kind::Changes);
        self.explain = matches!(picker.kind, Kind::Problems);
        self.picker = None;
        match target {
            Target::File(path) => self.open_file(path, review, cx),
            Target::Symbol { symbol, path } => self.open_symbol(*symbol, path, cx),
            Target::Agent(agent) => self.send_comments_to(agent, cx),
            Target::Buffer {
                buffer,
                path,
                point,
            } => {
                let window = self.window;
                // The window is already being updated while a key is handled.
                cx.spawn(async move |this, cx| {
                    window.update(cx, |_, window, cx| {
                        this.update(cx, |this, cx| this.jump(buffer, path, point, window, cx))
                    })?
                })
                .detach_and_log_err(cx);
            }
        }
    }

    fn close_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(picker) = self.picker.take() else {
            return;
        };
        if let Kind::Outline(outline) = &picker.kind {
            self.tab().editor.clone().update(cx, |editor, cx| {
                editor.set_scroll_position(outline.origin, window, cx);
            });
        }
    }

    pub fn picker_click(
        &mut self,
        at: Cell,
        rows: u16,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(picker) = self.picker.as_mut() else {
            return;
        };
        if let Kind::Outline(Outline { area, .. }) = &picker.kind {
            if !area.contains(at) {
                self.close_picker(window, cx);
            } else if let Some(row) = at.y.checked_sub(area.rows.start + render::SYMBOL_LIST_TOP)
                && row < area.step
            {
                picker.selected = area.scrolled + row;
                self.confirm_picker(cx);
            }
            return;
        }
        if let Some(row) = at.y.checked_sub(1)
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
        match key.code {
            KeyCode::Esc => self.close_picker(window, cx),
            KeyCode::Char('c') if control => self.close_picker(window, cx),
            KeyCode::Enter => self.confirm_picker(cx),
            KeyCode::Up | KeyCode::BackTab => picker.select_previous(),
            KeyCode::Char('p' | 'k') if control => picker.select_previous(),
            KeyCode::Down | KeyCode::Tab => picker.select_next(),
            KeyCode::Char('n' | 'j') if control => picker.select_next(),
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
