mod changes;
mod commits;
mod files;
mod problems;
mod symbols;

use std::{
    ops::Range,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use gpui::{Context, Entity, Task, Window};
use language::{Buffer, Point};
use multi_buffer::Anchor;

use crate::{
    app::{Root, tabs::TabId},
    features::{comments::Agent, overview::Since},
    render::{Cell, MAX_ROWS, PopupArea, popup},
};
pub use symbols::Outline;

const LIMIT: usize = 100;
const MAX_WIDTH: usize = 100;
/// The lines around what is typed and the matches.
const FRAME_ROWS: usize = 3;

#[derive(Clone)]
pub enum Target {
    File(PathBuf),
    Tab(TabId),
    /// A change on the page that is shown.
    Change(Anchor),
    Buffer {
        buffer: Entity<Buffer>,
        path: PathBuf,
        point: Option<Point>,
    },
    Symbol {
        symbol: Box<project::Symbol>,
        path: PathBuf,
    },
    Agent(Agent),
    Since(Since),
}

#[derive(Clone)]
pub struct Match {
    pub name: String,
    pub positions: Vec<usize>,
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

    fn contains(&self, query: &str) -> bool {
        let details = self.details.iter().map(|(character, _)| character);
        let text = format!("{}  {}", self.name, details.collect::<String>());
        text.to_lowercase().contains(query)
    }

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

pub enum Kind {
    Files,
    Changes,
    Problems,
    Results,
    Agents { question: Option<String> },
    Commits,
    Outline(Outline),
    ProjectSymbols,
}

pub struct Picker {
    pub kind: Kind,
    pub query: String,
    pub matches: Vec<Match>,
    /// The most matches there were since it opened.
    most: usize,
    entries: Vec<Match>,
    pub selected: usize,
    /// Enter was pressed before the matches for the current query arrived.
    confirm: bool,
    cancel: Arc<AtomicBool>,
    search: Option<Task<()>>,
    pub stream: Option<Task<()>>,
    pub limited: bool,
    /// Where it was last drawn.
    pub area: PopupArea,
    /// And the matches within it.
    pub list: PopupArea,
}

impl Picker {
    pub fn new(kind: Kind, entries: Vec<Match>) -> Self {
        Self {
            kind,
            query: String::new(),
            matches: entries.clone(),
            most: entries.len(),
            entries,
            selected: 0,
            confirm: false,
            cancel: Arc::default(),
            search: None,
            stream: None,
            limited: false,
            area: PopupArea::default(),
            list: PopupArea::default(),
        }
    }

    /// In a short pane the matches need the room.
    pub fn frame_rows(text_rows: usize) -> usize {
        if text_rows > FRAME_ROWS + 1 {
            FRAME_ROWS
        } else {
            0
        }
    }

    /// How many rows it takes up in total.
    pub fn height(&self, text_rows: usize) -> usize {
        self.rows(text_rows) + 1 + Self::frame_rows(text_rows)
    }

    /// How many rows the matches get. Never fewer while typing, so that the box stays in place.
    pub fn rows(&self, text_rows: usize) -> usize {
        let (limit, height) = match self.kind {
            // The code below has to stay in view.
            Kind::Outline(_) => (12, text_rows / 2 + 1),
            _ => (MAX_ROWS, text_rows),
        };
        let room = height
            .saturating_sub(Self::frame_rows(text_rows) + 1)
            .min(limit);
        self.most.min(room).max(1)
    }

    pub fn width(&self) -> usize {
        if !matches!(self.kind, Kind::Outline(_)) {
            return MAX_WIDTH;
        }
        let widths = self
            .entries
            .iter()
            .map(|found| popup::width(&found.details));
        (widths.max().unwrap_or(0) + 3).clamp(36, 60)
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

    pub fn scroll(&mut self, rows: isize) {
        self.selected = self.selected.saturating_add_signed(rows).min(self.last());
    }

    fn show(&mut self, matches: Vec<Match>) {
        self.matches = matches;
        self.most = self.most.max(self.matches.len());
        self.selected = self.selected.min(self.last());
    }

    /// The selected symbol, and the rows that it takes up.
    pub fn symbol(&self) -> Option<(Point, Range<u32>)> {
        let Kind::Outline(outline) = &self.kind else {
            return None;
        };
        let point = self.matches.get(self.selected)?.point()?;
        Some((point, outline.symbols.get(&point)?.clone()))
    }

    fn noun(&self) -> &'static str {
        match self.kind {
            Kind::Files => "files",
            Kind::Changes => "changed files",
            Kind::Problems => "errors and warnings",
            Kind::Results => "results",
            Kind::Agents { .. } => "agents",
            Kind::Commits => "commits",
            Kind::Outline(_) | Kind::ProjectSymbols => "symbols",
        }
    }

    pub fn placeholder(&self) -> String {
        format!("Search {}", self.noun())
    }

    pub fn count(&self) -> String {
        let purpose = match self.kind {
            Kind::Agents { question: Some(_) } => ", choose who gets the question",
            Kind::Agents { question: None } => ", choose who gets the comments",
            Kind::Commits => ", show what changed since",
            _ => "",
        };
        let asking = matches!(self.kind, Kind::ProjectSymbols) && self.search.is_some();
        let more = if self.stream.is_some() || asking {
            ", searching"
        } else if self.limited {
            ", more not shown"
        } else {
            ""
        };
        format!(" {} {}{purpose}{more} ", self.matches.len(), self.noun())
    }
}

impl Drop for Picker {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
    }
}

impl Root {
    pub fn refresh_picker(&mut self, cx: &mut Context<Self>) {
        let Some(picker) = &self.picker else {
            return;
        };
        match picker.kind {
            Kind::Files => self.find_files(cx),
            Kind::ProjectSymbols => self.find_symbols(cx),
            Kind::Changes => {
                let files = self.changes_on_page(cx);
                let files = files.unwrap_or_else(|| self.changed_files(cx));
                self.filter_entries(Some(files), cx);
            }
            Kind::Problems
            | Kind::Results
            | Kind::Agents { .. }
            | Kind::Commits
            | Kind::Outline(_) => {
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
        let question = match &picker.kind {
            Kind::Agents { question } => question.clone(),
            _ => None,
        };
        let review = matches!(picker.kind, Kind::Changes);
        self.explain = matches!(picker.kind, Kind::Problems);
        self.picker = None;
        match target {
            Target::File(path) if review => self.review_file(path, cx),
            Target::File(path) => self.open_file(path, cx),
            Target::Symbol { symbol, path } => self.open_symbol(*symbol, path, cx),
            Target::Agent(agent) => self.send_to(agent, question, cx),
            Target::Since(since) => self.show_since(since, cx),
            // The window is already being updated while a key is handled.
            Target::Tab(tab) => {
                self.after(async {}, cx, move |this, (), window, cx| {
                    this.jump_to_tab(tab, window, cx);
                })
                .detach();
            }
            Target::Change(at) => {
                self.after(async {}, cx, move |this, (), window, cx| {
                    this.go_to_change_at(at, window, cx);
                })
                .detach();
            }
            Target::Buffer {
                buffer,
                path,
                point,
            } => {
                self.after(async {}, cx, move |this, (), window, cx| {
                    this.jump(buffer, path, point, window, cx);
                })
                .detach();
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

    pub fn picker_click(&mut self, at: Cell, window: &mut Window, cx: &mut Context<Self>) {
        let Some(picker) = self.picker.as_mut() else {
            return;
        };
        if picker.list.contains(at) {
            picker.selected = picker.list.scrolled + at.y - picker.list.rows.start;
            self.confirm_picker(cx);
        } else if !picker.area.contains(at) {
            self.close_picker(window, cx);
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
