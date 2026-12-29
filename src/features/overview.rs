use std::{
    collections::{BTreeMap, BTreeSet},
    ops::Range,
    path::PathBuf,
};

use anyhow::Result;
use buffer_diff::BufferDiff;
use editor::multibuffer_context_lines;
use futures::future::join_all;
use gpui::{App, AppContext as _, Context, Entity, Subscription, Window};
use language::{Buffer, Capability, Point, ToPoint as _};
use multi_buffer::{Event, MultiBuffer, PathKey};
use project::Location;

use crate::{
    app::{Root, tabs::Tab},
    picker::Target,
};

use super::navigation::path_of;

#[derive(Clone, PartialEq, Eq)]
pub enum Page {
    Changes,
    Results { limited: bool },
    References,
    Diff { title: Option<String> },
}

pub struct Listed {
    pub buffer: Entity<Buffer>,
    pub ranges: Vec<Range<Point>>,
    pub diff: Option<Entity<BufferDiff>>,
}

/// Parts of several files on one page: the changes since the last commit, what a search found, or
/// the references to a symbol.
pub struct Overview {
    pub kind: Page,
    page: Entity<MultiBuffer>,
    files: BTreeSet<PathKey>,
    _edits: Option<Subscription>,
}

impl Root {
    pub fn show_overview(&mut self, cx: &mut Context<Self>) {
        cx.notify();
        let changed = self.changed_files(cx).into_iter();
        let paths = changed.filter_map(|found| match found.target {
            Target::File(path) if !path.is_dir() => Some(path),
            _ => None,
        });
        let paths = paths.collect::<Vec<PathBuf>>();
        if paths.is_empty() {
            self.notice = "no changes since the last commit".into();
            return;
        }
        let files = paths.into_iter().map(|path| {
            let project = self.project.clone();
            let open = project.update(cx, |project, cx| project.open_local_buffer(&path, cx));
            cx.spawn(async move |_, cx| {
                let buffer = open.await?;
                let diff = project.update(cx, |project, cx| {
                    project.open_uncommitted_diff(buffer.clone(), cx)
                });
                anyhow::Ok((buffer, diff.await?))
            })
        });
        let files = join_all(files.collect::<Vec<_>>());
        self.after(files, cx, |this, files, window, cx| {
            this.fill_overview(files, window, cx);
            cx.notify();
        })
        .detach();
    }

    fn fill_overview(
        &mut self,
        files: Vec<Result<(Entity<Buffer>, Entity<BufferDiff>)>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let all = files.len();
        let files = files.into_iter().flatten().collect::<Vec<_>>();
        if files.len() < all {
            let left_out = all - files.len();
            self.notice = format!("{left_out} of {all} changed files cannot be shown");
        }
        if files.is_empty() {
            return;
        }
        let files = files.into_iter().map(|(buffer, diff)| {
            let text = buffer.read(cx).snapshot();
            let hunks = diff.read(cx).snapshot(cx);
            let ranges = hunks.hunks(&text).map(|hunk| hunk.range).collect();
            Listed {
                buffer,
                ranges,
                diff: Some(diff),
            }
        });
        let files = files.collect::<Vec<_>>();
        self.remember_position(cx);
        self.fill_page(
            self.page_of(&Page::Changes),
            Page::Changes,
            files,
            window,
            cx,
        );
        self.start_page(window, cx);
    }

    fn page_of(&self, kind: &Page) -> Option<usize> {
        let is_kind = |tab: &Tab| tab.overview.as_ref().is_some_and(|page| page.kind == *kind);
        self.tabs.iter().position(is_kind)
    }

    pub fn show_references(
        &mut self,
        references: Vec<Location>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut files = BTreeMap::new();
        for Location { buffer, range } in references {
            let text = buffer.read(cx);
            let range = range.start.to_point(text)..range.end.to_point(text);
            let (_, ranges) = files
                .entry(PathKey::for_buffer(&buffer, cx))
                .or_insert_with(|| (buffer, Vec::new()));
            ranges.push(range);
        }
        let files = files.into_values().map(|(buffer, mut ranges)| {
            ranges.sort_by_key(|range| (range.start, range.end));
            Listed {
                buffer,
                ranges,
                diff: None,
            }
        });
        let files = files.collect::<Vec<_>>();
        let first = files.first().and_then(|file| {
            let start = file.ranges.first()?.start;
            Some(file.buffer.read(cx).anchor_before(start))
        });
        self.remember_position(cx);
        let open = self.page_of(&Page::References);
        self.fill_page(open, Page::References, files, window, cx);
        if let Some(first) = first {
            self.search_reference(first, window, cx);
        }
        self.start_page(window, cx);
    }

    /// Reuses the page in the tab `open`, or adds a tab.
    pub fn fill_page(
        &mut self,
        open: Option<usize>,
        kind: Page,
        files: Vec<Listed>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let page = open
            .and_then(|index| self.tabs.iter().nth(index)?.overview.as_ref())
            .map(|overview| overview.page.clone())
            .unwrap_or_else(|| {
                cx.new(|cx| {
                    let mut page = MultiBuffer::new(Capability::ReadWrite);
                    if kind == Page::Changes {
                        page.set_all_diff_hunks_expanded(cx);
                    }
                    page
                })
            });
        let shown = page.update(cx, |page, cx| {
            let context = multibuffer_context_lines(cx);
            let mut shown = BTreeSet::new();
            for Listed {
                buffer,
                ranges,
                diff,
            } in files
            {
                if ranges.is_empty() {
                    continue;
                }
                let file = PathKey::for_buffer(&buffer, cx);
                page.set_excerpts_for_path(file.clone(), buffer, ranges, context, cx);
                if let Some(diff) = diff {
                    page.add_diff(diff, cx);
                }
                shown.insert(file);
            }
            shown
        });
        match open {
            Some(index) => {
                self.tabs.activate(index);
                if let Some(overview) = &mut self.tabs.current_mut().overview {
                    let gone = overview.files.difference(&shown).cloned();
                    let gone = gone.collect::<Vec<_>>();
                    page.update(cx, |page, cx| page.remove_excerpts_for_paths(gone, cx));
                    overview.files = shown;
                    overview.kind = kind;
                }
            }
            None => {
                let edits = cx.subscribe_in(&page, window, |this, _, event, window, cx| {
                    if matches!(event, Event::Edited { .. } | Event::DirtyChanged) {
                        this.open_edited(window, cx);
                    }
                });
                let is_results = matches!(kind, Page::Results { .. });
                let overview = Overview {
                    kind,
                    page,
                    files: shown,
                    _edits: Some(edits),
                };
                let tab = Tab::overview(self.project.clone(), overview, window, cx);
                // A search can still be cancelled, which goes back to a blank tab too.
                if is_results {
                    self.tabs.add(tab);
                    self.tabs.activate(usize::MAX);
                } else {
                    self.tabs.open(tab, cx);
                }
            }
        }
        self.focus_active(window, cx);
    }

    pub fn start_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(overview) = &self.tab().overview else {
            return;
        };
        for buffer in overview.page.read(cx).all_buffers() {
            if let Some(language) = buffer.read(cx).language().map(|language| language.name()) {
                self.start_extensions(&language, cx);
            }
            if let Some(path) = path_of(&buffer, cx) {
                self.restore_unsaved(&buffer, &path, cx);
            }
        }
        self.open_edited(window, cx);
        self.settle_hidden(cx);
    }

    /// Files edited on the page get a hidden tab, which is what saves them, warns before quitting and
    /// brings unsaved edits back.
    fn open_edited(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let overviews = self.tabs.iter().filter_map(|tab| tab.overview.as_ref());
        let buffers = overviews.flat_map(|overview| overview.page.read(cx).all_buffers_iter());
        let edited = buffers
            .filter(|buffer| buffer.read(cx).is_dirty() && self.tabs.position(buffer).is_none());
        // Both pages can show the same file.
        let edited = edited.map(|buffer| (path_of(&buffer, cx), buffer));
        for (path, buffer) in edited.collect::<BTreeMap<_, _>>() {
            let project = self.project.clone();
            let mut tab = Tab::new(project, buffer, path, window, cx);
            tab.hidden = true;
            self.tabs.add(tab);
            self.unsaved_changed(cx);
        }
        cx.notify();
    }

    /// Undoing on the page brings a hidden tab back, so it can go once its file is saved. Without
    /// the page only the tab can undo, save or discard the edits, so then it has to show.
    pub fn settle_hidden(&mut self, cx: &App) {
        let hidden = self.tabs.iter().enumerate().filter(|(_, tab)| tab.hidden);
        let (unsaved, saved) = hidden.partition::<Vec<_>, _>(|(_, tab)| tab.is_dirty(cx));
        let on_page = |tab: &Tab| {
            let mut overviews = self.tabs.iter().filter_map(|tab| tab.overview.as_ref());
            overviews.any(|overview| overview.has(&tab.buffer, cx))
        };
        let alone = unsaved.into_iter().filter(|(_, tab)| !on_page(tab));
        let alone = alone.map(|(index, _)| index).collect::<Vec<_>>();
        let saved = saved.into_iter().map(|(index, _)| index);
        let saved = saved.collect::<Vec<_>>();
        for (index, tab) in self.tabs.iter_mut().enumerate() {
            tab.hidden &= !alone.contains(&index);
        }
        for index in saved.into_iter().rev() {
            self.tabs.remove(index);
        }
    }

    pub fn open_from_overview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((buffer, path)) = self.tab().file_under_cursor(cx) {
            let point = self.tab().cursor(cx);
            self.jump(buffer, path, Some(point), window, cx);
            return;
        }
        if self.tab().is_read_only()
            && let Some(rel) = self.tab().display_path_under_cursor(cx)
        {
            let point = self.tab().cursor(cx);
            let full = if rel.is_absolute() {
                rel.clone()
            } else {
                self.search_root.join(&rel)
            };
            if !full.exists() {
                self.notice = format!("{} does not exist on disk", rel.display());
                cx.notify();
                return;
            }
            self.open_at(full, point, cx);
        }
    }
}

impl Overview {
    pub fn read_only(kind: Page, page: Entity<MultiBuffer>, files: BTreeSet<PathKey>) -> Self {
        Self {
            kind,
            page,
            files,
            _edits: None,
        }
    }

    pub fn page(&self) -> Entity<MultiBuffer> {
        self.page.clone()
    }

    pub fn files(&self) -> impl Iterator<Item = &PathKey> {
        self.files.iter()
    }

    pub fn replace_files(&mut self, files: BTreeSet<PathKey>, kind: Page) {
        self.files = files;
        self.kind = kind;
    }

    pub fn is_diff(&self) -> bool {
        matches!(self.kind, Page::Diff { .. })
    }

    pub fn diff_context(&self) -> Option<String> {
        match &self.kind {
            Page::Diff { title: Some(title) } => Some(title.clone()),
            Page::Diff { title: None } => Some("read-only diff".into()),
            _ => None,
        }
    }

    pub fn is_cut_off(&self) -> bool {
        self.kind == Page::Results { limited: true }
    }

    pub fn name(&self) -> String {
        match &self.kind {
            Page::Changes => "[all changes]".into(),
            Page::Results { .. } => "[search results]".into(),
            Page::References => "[references]".into(),
            Page::Diff { title: Some(title) } => format!("[diff: {title}]"),
            Page::Diff { title: None } => "[diff]".into(),
        }
    }

    pub fn has(&self, buffer: &Entity<Buffer>, cx: &App) -> bool {
        let id = buffer.read(cx).remote_id();
        self.page.read(cx).buffer(id).is_some()
    }
}
