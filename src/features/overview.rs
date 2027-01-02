use std::{
    collections::{BTreeMap, BTreeSet},
    ops::Range,
    path::PathBuf,
    sync::Arc,
    time::Duration,
};

use anyhow::Result;
use buffer_diff::BufferDiff;
use editor::{
    Editor, HiddenDiffHunkRenderer, SelectionEffects, ToPoint as _, multibuffer_context_lines,
    scroll::Autoscroll,
};
use futures::future::join_all;
use git::status::{DiffTreeType, TreeDiffStatus};
use gpui::{App, AppContext as _, Context, Entity, SharedString, Subscription, Task, Window};
use language::{Buffer, Capability, Point, ToPoint as _};
use multi_buffer::{Event, MultiBuffer, PathKey};
use project::{Location, git_store::Repository};

use crate::{
    app::{
        Root,
        tabs::{Tab, TabId},
    },
    picker::Target,
    zed::mode::Keys,
};

use super::{navigation::path_of, only::Only};

/// Switching to another commit changes many files, one after the other.
const PAUSE: Duration = Duration::from_millis(200);

struct Changed {
    files: Vec<Result<(Entity<Buffer>, Entity<BufferDiff>)>>,
    /// Also those that the filter of the page leaves out.
    all: BTreeSet<PathBuf>,
}

/// Where the changes on a page start, which can be many commits ago.
#[derive(Clone, PartialEq, Eq)]
pub struct Since {
    pub repository: Entity<Repository>,
    /// Anything that git knows a commit by.
    pub base: SharedString,
    /// Starts where HEAD left `base`, which can move. Otherwise `base` itself is compared.
    pub from_fork: bool,
    pub name: String,
}

#[derive(Clone, PartialEq, Eq)]
pub enum Page {
    /// Since the last commit.
    Changes,
    Since(Since),
    Results {
        limited: bool,
    },
    References,
    Discussions {
        archived: bool,
    },
    Diff {
        title: Option<String>,
    },
}

pub struct Listed {
    pub buffer: Entity<Buffer>,
    pub ranges: Vec<Range<Point>>,
    pub diff: Option<Entity<BufferDiff>>,
}

/// Parts of several files on one page: the changes since a commit, what a search found, the
/// references to a symbol, or the discussions.
pub struct Overview {
    pub kind: Page,
    page: Entity<MultiBuffer>,
    files: BTreeSet<PathKey>,
    only: Only,
    /// How many changed files there are, also those that it does not show.
    total: usize,
    /// The filter was changed, and files that it shows may not be here yet.
    loading: bool,
    /// Also those of files without changes. Opening one again updates the others of the same file,
    /// which would refresh all pages again, and so on.
    diffs: Vec<Entity<BufferDiff>>,
    _edits: Option<Subscription>,
    refresh: Option<Task<()>>,
    /// The pause before a refresh is over, and now the files are being opened.
    opening: bool,
    /// Something changed in the meantime.
    outdated: bool,
}

impl Root {
    pub fn show_only(&mut self, only: &str, window: &mut Window, cx: &mut Context<Self>) {
        cx.notify();
        let tab = self.tab().id();
        let page = self.tabs.current_mut().page_mut();
        let Some(page) = page.filter(|page| page.kind.has_changes()) else {
            self.notice = format!(
                "no page with changes here ({} or {} opens one)",
                Keys::name("space G", cx),
                Keys::name("space L", cx)
            );
            return;
        };
        match Only::parse(only) {
            Ok(only) => {
                // Without an earlier filter everything is here already.
                page.loading |= !page.only.text.is_empty();
                page.only = only;
                let kind = page.kind.clone();
                // The next command must not reach the others, so this cannot wait.
                self.leave_out(tab, window, cx);
                self.refresh_page(tab, kind, cx);
            }
            Err(error) => self.notice = format!("{error:#}"),
        }
    }

    /// The filter of a page that is open already.
    fn only_on(&self, kind: &Page) -> Only {
        let page = self.tabs.with_page(|page| page.kind == *kind);
        let page = page.and_then(Tab::page);
        page.map_or_else(Only::default, |page| page.only.clone())
    }

    /// Removes the files from a page that its filter does not show.
    fn leave_out(&mut self, tab: TabId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(overview) = self.tabs.get(tab).and_then(Tab::page) else {
            return;
        };
        let buffers = overview.page.read(cx).all_buffers().into_iter();
        let files = buffers
            .filter_map(|buffer| Some((path_of(&buffer, cx)?, PathKey::for_buffer(&buffer, cx))));
        let mut files = files.collect::<BTreeMap<_, _>>();
        for path in self.filter_changed(files.keys().cloned().collect(), &overview.only, cx) {
            files.remove(&path);
        }
        if let Some(overview) = self.tabs.get_mut(tab).and_then(Tab::page_mut) {
            overview.remove(files.into_values(), cx);
        }
        if let Some(tab) = self.tabs.get(tab) {
            tab.editor
                .update(cx, |editor, cx| leave_gone_line(editor, window, cx));
        }
    }

    /// Leaves out what the filter does not show, except for files with unsaved edits.
    fn filter_changed(&self, mut paths: Vec<PathBuf>, only: &Only, cx: &App) -> Vec<PathBuf> {
        let unsaved = self.tabs.iter().filter(|tab| tab.is_dirty(cx));
        let unsaved = unsaved.filter_map(|tab| tab.path().map(|path| path.to_path_buf()));
        let unsaved = unsaved.collect::<BTreeSet<_>>();
        paths.retain(|path| {
            let local = path.strip_prefix(&self.search_root).unwrap_or(path);
            only.shows(local) || unsaved.contains(path)
        });
        paths
    }

    pub fn show_overview(&mut self, cx: &mut Context<Self>) {
        cx.notify();
        let Some(files) = self.open_changed(&self.only_on(&Page::Changes), cx) else {
            let since = Keys::name("space L", cx);
            self.notice = format!("no changes since the last commit ({since}: since another)");
            return;
        };
        self.after(files, cx, |this, files, window, cx| {
            this.fill_overview(Page::Changes, files, window, cx);
            cx.notify();
        })
        .detach();
    }

    pub fn show_since(&mut self, since: Since, cx: &mut Context<Self>) {
        let only = self.only_on(&Page::Since(since.clone()));
        let files = self.open_since(&since, &only, cx);
        self.after(files, cx, |this, files, window, cx| {
            cx.notify();
            match files {
                Ok(changed) if changed.all.is_empty() => {
                    this.notice = format!("no changes since {}", since.name);
                }
                Ok(files) => this.fill_overview(Page::Since(since), files, window, cx),
                Err(error) => {
                    this.notice = format!("no changes since {} to show: {error:#}", since.name);
                }
            }
        })
        .detach();
    }

    /// Also what is not committed yet.
    fn open_since(
        &self,
        since: &Since,
        only: &Only,
        cx: &mut Context<Self>,
    ) -> Task<Result<Changed>> {
        let only = only.clone();
        let repository = since.repository.clone();
        let (base, head) = (since.base.clone(), "HEAD".into());
        let commits = if since.from_fork {
            DiffTreeType::MergeBase { base, head }
        } else {
            DiffTreeType::Since { base, head }
        };
        let changed = repository.update(cx, |repository, cx| repository.diff_tree(commits, cx));
        cx.spawn(async move |this, cx| {
            let changed = changed.await??;
            let (files, all) = this.update(cx, |this, cx| {
                let old = changed.entries.into_iter().map(|(path, status)| {
                    let old = match status {
                        TreeDiffStatus::Added => None,
                        TreeDiffStatus::Modified { old } | TreeDiffStatus::Deleted { old } => {
                            Some(old)
                        }
                    };
                    (path, Some(old))
                });
                let mut files = old.collect::<BTreeMap<_, _>>();
                // No commit changed the others, so their old version is the one of the last commit.
                for entry in repository.read(cx).cached_status() {
                    if entry.status.has_changes() {
                        files.entry(entry.repo_path).or_insert(None);
                    }
                }
                let files = files.into_iter().filter_map(|(path, old)| {
                    let path = repository.read(cx).repo_path_to_abs_path(&path);
                    // A symlink would open the file it leads to, with a diff that is not its own.
                    (!path.is_dir() && !path.is_symlink()).then_some((path, old))
                });
                let mut files = files.collect::<BTreeMap<_, _>>();
                let all = files.keys().cloned().collect::<BTreeSet<_>>();
                let paths = this.filter_changed(all.iter().cloned().collect(), &only, cx);
                let files = paths.into_iter().filter_map(|path| {
                    let old = files.remove(&path)?;
                    let store = this.project.read(cx).git_store().clone();
                    let repository = repository.clone();
                    let open = this.open_buffer(path, cx);
                    Some(cx.spawn(async move |_, cx| {
                        let buffer = open.await?;
                        let diff = store.update(cx, |store, cx| match old {
                            Some(old) => store.open_diff_since(old, buffer.clone(), repository, cx),
                            None => store.open_uncommitted_diff(buffer.clone(), cx),
                        });
                        anyhow::Ok((buffer, diff.await?))
                    }))
                });
                (files.collect::<Vec<_>>(), all)
            })?;
            let files = join_all(files).await;
            Ok(Changed { files, all })
        })
    }

    fn open_changed(
        &self,
        only: &Only,
        cx: &mut Context<Self>,
    ) -> Option<impl Future<Output = Changed> + use<>> {
        let changed = self.changed_files(cx).into_iter();
        let paths = changed.filter_map(|found| match found.target {
            Target::File(path) if !path.is_dir() => Some(path),
            _ => None,
        });
        let paths = paths.collect::<Vec<PathBuf>>();
        if paths.is_empty() {
            return None;
        }
        let all = paths.iter().cloned().collect();
        let paths = self.filter_changed(paths, only, cx);
        let files = paths.into_iter().map(|path| {
            let project = self.project.clone();
            let open = self.open_buffer(path, cx);
            cx.spawn(async move |_, cx| {
                let buffer = open.await?;
                let diff = project.update(cx, |project, cx| {
                    project.open_uncommitted_diff(buffer.clone(), cx)
                });
                anyhow::Ok((buffer, diff.await?))
            })
        });
        let files = join_all(files.collect::<Vec<_>>());
        Some(async move {
            let files = files.await;
            Changed { files, all }
        })
    }

    /// Keeps the pages with changes up to date, also while another tab is shown.
    pub fn refresh_overview(&mut self, cx: &mut Context<Self>) {
        let pages = self.tabs.iter().filter_map(|tab| {
            let kind = &tab.page()?.kind;
            kind.has_changes().then(|| (tab.id(), kind.clone()))
        });
        for (tab, kind) in pages.collect::<Vec<_>>() {
            // Starting over each time could go on forever, as opening files can change things too.
            match self.tabs.get_mut(tab).and_then(Tab::page_mut) {
                Some(page) if page.opening => page.outdated = true,
                _ => self.refresh_page(tab, kind, cx),
            }
        }
    }

    fn refresh_page(&mut self, tab: TabId, kind: Page, cx: &mut Context<Self>) {
        let only = self.tabs.get(tab).and_then(Tab::page);
        let only = only.map_or_else(Only::default, |page| page.only.clone());
        let again = kind.clone();
        let files = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(PAUSE).await;
            this.update(cx, |this, _| {
                if let Some(page) = this.tabs.get_mut(tab).and_then(Tab::page_mut) {
                    page.opening = true;
                }
            })?;
            if let Page::Since(since) = &kind {
                return this
                    .update(cx, |this, cx| this.open_since(since, &only, cx))?
                    .await;
            }
            Ok(
                match this.update(cx, |this, cx| this.open_changed(&only, cx))? {
                    Some(files) => files.await,
                    None => Changed {
                        files: Vec::new(),
                        all: BTreeSet::new(),
                    },
                },
            )
        });
        let refresh = self.after(files, cx, move |this, files, window, cx| {
            if let Some(overview) = this.tabs.get_mut(tab).and_then(Tab::page_mut) {
                overview.loading = false;
                overview.opening = false;
                if std::mem::take(&mut overview.outdated) {
                    this.refresh_page(tab, again, cx);
                }
            }
            let Changed { files, all } = match files {
                Ok(changed) => changed,
                // What it shows is better than nothing.
                Err(error) => {
                    this.notice = format!("changes not up to date: {error:#}");
                    cx.notify();
                    return;
                }
            };
            this.update_page(tab, list_changed(files.into_iter().flatten(), cx), all, cx);
            this.refresh_changes_picker(cx);
            if let Some(tab) = this.tabs.get(tab) {
                tab.editor
                    .update(cx, |editor, cx| leave_gone_line(editor, window, cx));
            }
            this.start_page(tab, window, cx);
        });
        if let Some(overview) = self.tabs.get_mut(tab).and_then(Tab::page_mut) {
            overview.refresh = Some(refresh);
            overview.opening = false;
            overview.outdated = false;
        }
    }

    /// Edits stay where they are, whatever happens around them.
    fn update_page(
        &mut self,
        tab: TabId,
        mut files: Vec<Listed>,
        mut all: BTreeSet<PathBuf>,
        cx: &mut Context<Self>,
    ) {
        let Some(overview) = self.tabs.get_mut(tab).and_then(Tab::page_mut) else {
            return;
        };
        let edited = overview.page.read(cx).all_buffers().into_iter();
        let edited = edited.filter(|buffer| buffer.read(cx).is_dirty());
        let edited = edited.map(|buffer| {
            // Git does not list one that is back to what it was on disk.
            all.extend(path_of(&buffer, cx));
            PathKey::for_buffer(&buffer, cx)
        });
        let edited = edited.collect::<BTreeSet<_>>();
        files.retain(|file| !edited.contains(&PathKey::for_buffer(&file.buffer, cx)));
        overview.fill(files, edited, cx);
        overview.total = all.len();
    }

    fn fill_overview(
        &mut self,
        kind: Page,
        Changed { files, all }: Changed,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let opened = files.len();
        let is_filtered = opened < all.len();
        let files = files.into_iter().flatten().collect::<Vec<_>>();
        if files.len() < opened {
            let left_out = opened - files.len();
            self.notice = format!("{left_out} of {opened} changed files cannot be shown");
        }
        if files.is_empty() && !is_filtered {
            return;
        }
        let files = list_changed(files, cx);
        // A new symlink has none, as it opens the file that it leads to.
        if !is_filtered && files.iter().all(|file| file.ranges.is_empty()) {
            let since = match &kind {
                Page::Since(since) => &since.name,
                _ => "the last commit",
            };
            self.notice = format!("no changed lines since {since}");
            return;
        }
        self.remember_position(cx);
        let again = kind.clone();
        if let Some(open) = self.page_of(&kind) {
            self.tabs.activate(open);
            self.update_page(open, files, all, cx);
            self.focus_active(window, cx);
        } else {
            self.fill_page(None, kind, files, window, cx);
            if let Some(page) = self.tabs.current_mut().page_mut() {
                page.total = all.len();
            }
        }
        let tab = self.tab().id();
        // The filter can be another one by now.
        self.leave_out(tab, window, cx);
        self.start_page(tab, window, cx);
        // Git can have found more while these files opened, when there was no page yet to refresh.
        self.refresh_page(tab, again, cx);
    }

    pub fn page_of(&self, kind: &Page) -> Option<TabId> {
        self.tabs.with_page(|page| page.kind == *kind).map(Tab::id)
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
        self.start_page(self.tab().id(), window, cx);
    }

    /// Reuses the page in the tab `open`, or adds a tab.
    pub fn fill_page(
        &mut self,
        open: Option<TabId>,
        kind: Page,
        files: Vec<Listed>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let has_own_diffs = kind != Page::Changes && files.iter().any(|file| file.diff.is_some());
        match open {
            Some(tab) => {
                self.tabs.activate(tab);
                if let Some(overview) = self.tabs.current_mut().page_mut() {
                    overview.fill(files, BTreeSet::new(), cx);
                    overview.kind = kind;
                }
            }
            None => {
                let page = cx.new(|cx| {
                    let mut page = MultiBuffer::new(Capability::ReadWrite);
                    // A discussion can be about a removed line.
                    if kind.has_changes() || matches!(kind, Page::Discussions { .. }) {
                        page.set_all_diff_hunks_expanded(cx);
                    }
                    page
                });
                let edits = cx.subscribe_in(&page, window, |this, _, event, window, cx| {
                    if matches!(event, Event::Edited { .. } | Event::DirtyChanged) {
                        this.open_edited(window, cx);
                    }
                    // A file can be on the page only because of its unsaved edits.
                    if matches!(
                        event,
                        Event::BufferDiffChanged | Event::DirtyChanged | Event::Saved
                    ) {
                        this.refresh_overview(cx);
                    }
                });
                let is_results = matches!(kind, Page::Results { .. });
                let mut overview = Overview {
                    kind,
                    page,
                    files: BTreeSet::new(),
                    only: Only::default(),
                    total: 0,
                    loading: false,
                    diffs: Vec::new(),
                    _edits: Some(edits),
                    refresh: None,
                    opening: false,
                    outdated: false,
                };
                overview.fill(files, BTreeSet::new(), cx);
                let tab = Tab::overview(self.project.clone(), overview, window, cx);
                // A search can still be cancelled, which goes back to a blank tab too.
                if is_results {
                    self.tabs.open_beside(tab);
                } else {
                    self.tabs.open(tab, cx);
                }
            }
        }
        if has_own_diffs {
            // Without one, the editor puts the changes since the last commit there.
            let renderer = Some(Arc::new(HiddenDiffHunkRenderer) as _);
            self.tab().editor.update(cx, |editor, cx| {
                editor.set_diff_hunk_renderer(renderer, cx);
            });
        }
        self.focus_active(window, cx);
    }

    pub fn start_page(&mut self, page: TabId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(overview) = self.tabs.get(page).and_then(Tab::page) else {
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
        self.tabs.settle_hidden(cx);
    }

    /// Files edited on the page get a hidden tab, which is what saves them, warns before quitting and
    /// brings unsaved edits back.
    fn open_edited(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Both pages can show the same file.
        let edited = self.tabs.edited_on_pages(cx).into_iter();
        let edited = edited.map(|buffer| (path_of(&buffer, cx), buffer));
        for (path, buffer) in edited.collect::<BTreeMap<_, _>>() {
            let project = self.project.clone();
            let tab = Tab::new(project, buffer, path, window, cx);
            self.tabs.add_hidden(tab);
            self.unsaved_changed(cx);
        }
        cx.notify();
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

/// The cursor stays at a line that the page no longer has, unless it is moved.
fn leave_gone_line(editor: &mut Editor, window: &mut Window, cx: &mut Context<Editor>) {
    let page = editor.buffer().read(cx);
    let text = page.snapshot(cx);
    let head = editor.selections.newest_anchor().head();
    let nearest = text.anchor_before(head.to_point(&text));
    let place = |anchor| {
        let (anchor, buffer) = text.anchor_to_buffer_anchor(anchor)?;
        Some((anchor.buffer_id, anchor.to_point(buffer)))
    };
    let was = place(head);
    if was == place(nearest) {
        return;
    }
    let file = was.and_then(|(buffer, _)| page.buffer(buffer));
    let file = file.and_then(|file| page.location_for_path(&PathKey::for_buffer(&file, cx), cx));
    let to = file.unwrap_or(nearest);
    let effects = SelectionEffects::scroll(Autoscroll::fit());
    editor.change_selections(effects, window, cx, |selections| {
        selections.select_anchor_ranges([to..to])
    });
}

fn list_changed(
    files: impl IntoIterator<Item = (Entity<Buffer>, Entity<BufferDiff>)>,
    cx: &App,
) -> Vec<Listed> {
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
    files.collect()
}

impl Page {
    pub fn has_changes(&self) -> bool {
        matches!(self, Self::Changes | Self::Since(_))
    }
}

impl Overview {
    pub fn read_only(kind: Page, page: Entity<MultiBuffer>, files: BTreeSet<PathKey>) -> Self {
        Self {
            kind,
            page,
            files,
            only: Only::default(),
            total: 0,
            loading: false,
            diffs: Vec::new(),
            _edits: None,
            refresh: None,
            opening: false,
            outdated: false,
        }
    }

    /// Shows these files, and leaves the ones in `kept` as they are.
    fn fill(&mut self, files: Vec<Listed>, kept: BTreeSet<PathKey>, cx: &mut App) {
        let mut shown = kept;
        self.diffs = files.iter().filter_map(|file| file.diff.clone()).collect();
        self.page.update(cx, |page, cx| {
            let context = multibuffer_context_lines(cx);
            for Listed {
                buffer,
                ranges,
                diff,
            } in files
            {
                if ranges.is_empty() {
                    continue;
                }
                let mut file = PathKey::for_buffer(&buffer, cx);
                // An old version from a diff has the same path as the file.
                let mut last = u64::MAX;
                while shown.contains(&file) {
                    file.sort_prefix = Some(last);
                    last -= 1;
                }
                page.set_excerpts_for_path(file.clone(), buffer, ranges, context, cx);
                if let Some(diff) = diff {
                    page.add_diff(diff, cx);
                }
                shown.insert(file);
            }
            let gone = self.files.difference(&shown).cloned().collect::<Vec<_>>();
            page.remove_excerpts_for_paths(gone, cx);
        });
        self.files = shown;
    }

    fn remove(&mut self, files: impl IntoIterator<Item = PathKey>, cx: &mut App) {
        let gone = files.into_iter().filter(|file| self.files.remove(file));
        let gone = gone.collect::<Vec<_>>();
        self.page
            .update(cx, |page, cx| page.remove_excerpts_for_paths(gone, cx));
    }

    pub fn is_loading(&self) -> bool {
        self.loading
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
        let filtered = || {
            let (only, shown) = (&self.only.text, self.files.len());
            format!("{only}, {shown} of {} files", self.total)
        };
        let is_filtered = !self.only.text.is_empty();
        match &self.kind {
            Page::Changes if is_filtered => format!("[all changes: {}]", filtered()),
            Page::Since(since) if is_filtered => format!("[since {}: {}]", since.name, filtered()),
            Page::Changes if self.files.is_empty() => "[no changes]".into(),
            Page::Changes => "[all changes]".into(),
            Page::Since(since) if self.files.is_empty() => {
                format!("[no changes since {}]", since.name)
            }
            Page::Since(since) => format!("[since {}]", since.name),
            Page::Results { .. } => "[search results]".into(),
            Page::References => "[references]".into(),
            Page::Discussions { archived: false } => "[discussions]".into(),
            Page::Discussions { archived: true } => "[archived discussions]".into(),
            Page::Diff { title: Some(title) } => format!("[diff: {title}]"),
            Page::Diff { title: None } => "[diff]".into(),
        }
    }

    pub fn has(&self, buffer: &Entity<Buffer>, cx: &App) -> bool {
        let id = buffer.read(cx).remote_id();
        self.page.read(cx).buffer(id).is_some()
    }
}
