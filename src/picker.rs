mod changes;
mod commits;
mod files;
mod problems;
mod symbols;

use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use gpui::{Context, Entity, Task, Window};
use language::{Buffer, Point};

use crate::{
    app::{Root, tabs::TabId},
    features::{comments::Agent, overview::Since},
    render::{self, Cell, popup},
};
pub use symbols::{Outline, Symbol};

const LIMIT: usize = 100;

#[derive(Clone)]
pub enum Target {
    File(PathBuf),
    Tab(TabId),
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
    entries: Vec<Match>,
    pub selected: usize,
    /// Enter was pressed before the matches for the current query arrived.
    confirm: bool,
    cancel: Arc<AtomicBool>,
    search: Option<Task<()>>,
    pub stream: Option<Task<()>>,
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

    pub fn scroll(&mut self, rows: isize) {
        self.selected = self.selected.saturating_add_signed(rows).min(self.last());
    }

    fn show(&mut self, matches: Vec<Match>) {
        self.matches = matches;
        self.selected = self.selected.min(self.last());
    }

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
            Kind::Agents { question: Some(_) } => "agents, choose who gets the question",
            Kind::Agents { question: None } => "agents, choose who gets the comments",
            Kind::Commits => "commits, show what changed since",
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
                let files = self.changed_files(cx);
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
