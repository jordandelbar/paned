use std::path::{Path, PathBuf};

use editor::{Direction, Editor};
use gpui::{App, AppContext as _, Context, Entity, EntityId, Subscription, TaskExt as _, Window};
use language::{Buffer, BufferEvent, Point};
use multi_buffer::MultiBuffer;
use project::Project;

use super::Root;
use crate::{
    features::{
        files::{FileIdentity, FilePath},
        follow::News,
        navigation::path_of,
        overview::Overview,
    },
    picker::{Kind, Match, Picker, Target},
    render,
    zed::mode::Keys,
};

pub fn dirty_mark(buffer: &Buffer) -> &'static str {
    if buffer.is_dirty() { " [+]" } else { "" }
}

/// Which tab, wherever it is in the list by now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TabId(EntityId);

pub struct OpenFile {
    pub buffer: Entity<Buffer>,
    pub path: Option<FilePath>,
    pub news: News,
}

impl OpenFile {
    pub fn is_replaced(&self, cx: &App) -> bool {
        let real = path_of(&self.buffer, cx).map(|path| FileIdentity::of(&path));
        real.is_some() && real.as_ref() != self.path.as_ref().map(FilePath::identity)
    }

    pub fn identify(&mut self, cx: &App) {
        if let Some((path, real)) = self.path.as_mut().zip(path_of(&self.buffer, cx)) {
            path.set_real(&real);
        }
    }
}

enum Content {
    File(OpenFile),
    /// Parts of several files.
    Page(Box<Overview>),
}

/// Tabs stay open so that undo history and unsaved changes survive switching.
pub struct Tab {
    pub editor: Entity<Editor>,
    content: Content,
    /// Opened by an edit on a page, to keep that safe, and not looked at since.
    hidden: bool,
    _subscriptions: Vec<Subscription>,
}

impl Tab {
    pub fn new(
        project: Entity<Project>,
        buffer: Entity<Buffer>,
        path: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Root>,
    ) -> Self {
        let language = |buffer: &Entity<Buffer>, cx: &App| Some(buffer.read(cx).language()?.name());
        if let Some(language) = language(&buffer, cx) {
            // `Root` may still be under construction here.
            let root = cx.weak_entity();
            cx.defer(move |cx| {
                root.update(cx, |this, cx| this.start_extensions(&language, cx))
                    .ok();
            });
        }
        let edits = cx.subscribe(&buffer, move |this, buffer, event, cx| {
            if matches!(event, BufferEvent::LanguageChanged(_))
                && let Some(language) = language(&buffer, cx)
            {
                this.start_extensions(&language, cx);
            }
            if matches!(event, BufferEvent::Reloaded) {
                this.reloaded(&buffer, cx);
            }
            if matches!(
                event,
                BufferEvent::Edited { .. } | BufferEvent::Saved | BufferEvent::Reloaded
            ) {
                this.unsaved_changed(cx);
            }
        });
        let page = cx.new(|cx| MultiBuffer::singleton(buffer.clone(), cx));
        let content = Content::File(OpenFile {
            news: News::new(buffer.read(cx)),
            buffer,
            path: path.map(FilePath::from),
        });
        let mut tab = Self::showing(page, content, project, window, cx);
        tab._subscriptions.push(edits);
        tab
    }

    pub fn overview(
        project: Entity<Project>,
        overview: Overview,
        window: &mut Window,
        cx: &mut Context<Root>,
    ) -> Self {
        let page = overview.page();
        Self::showing(page, Content::Page(Box::new(overview)), project, window, cx)
    }

    fn showing(
        page: Entity<MultiBuffer>,
        content: Content,
        project: Entity<Project>,
        window: &mut Window,
        cx: &mut Context<Root>,
    ) -> Self {
        let editor = cx.new(|cx| {
            let mut editor = Editor::for_multibuffer(page, Some(project), window, cx);
            editor.set_show_gutter(false, cx);
            editor.disable_scrollbars_and_minimap(window, cx);
            editor
        });
        let moves = cx.observe_in(&editor, window, |this, _, window, cx| {
            this.show_review(window, cx);
            this.expand_followed(window, cx);
            this.pending_keys_changed(window, cx);
            cx.notify();
        });
        Self {
            editor,
            content,
            hidden: false,
            _subscriptions: vec![moves],
        }
    }

    pub fn id(&self) -> TabId {
        TabId(self.editor.entity_id())
    }

    pub fn file(&self) -> Option<&OpenFile> {
        match &self.content {
            Content::File(file) => Some(file),
            Content::Page(_) => None,
        }
    }

    pub fn file_mut(&mut self) -> Option<&mut OpenFile> {
        match &mut self.content {
            Content::File(file) => Some(file),
            Content::Page(_) => None,
        }
    }

    pub fn page(&self) -> Option<&Overview> {
        match &self.content {
            Content::Page(page) => Some(page),
            Content::File(_) => None,
        }
    }

    pub fn page_mut(&mut self) -> Option<&mut Overview> {
        match &mut self.content {
            Content::Page(page) => Some(page),
            Content::File(_) => None,
        }
    }

    pub fn buffer(&self) -> Option<&Entity<Buffer>> {
        self.file().map(|file| &file.buffer)
    }

    pub fn path(&self) -> Option<&FilePath> {
        self.file()?.path.as_ref()
    }

    pub fn is_dirty(&self, cx: &App) -> bool {
        self.buffer()
            .is_some_and(|buffer| buffer.read(cx).is_dirty())
    }

    pub fn is_blank(&self, cx: &App) -> bool {
        self.page().is_none() && self.path().is_none() && !self.is_dirty(cx)
    }

    pub fn is_read_only(&self) -> bool {
        self.page().is_some_and(Overview::is_diff)
    }

    pub fn dirty_mark(&self, cx: &App) -> &'static str {
        self.buffer()
            .map_or("", |buffer| dirty_mark(buffer.read(cx)))
    }

    pub fn cursor(&self, cx: &App) -> Point {
        render::buffer_head(self.editor.read(cx), cx)
    }

    /// On a page with several files, this is the file that the line under the cursor is from.
    pub fn file_under_cursor(&self, cx: &App) -> Option<(Entity<Buffer>, PathBuf)> {
        let editor = self.editor.read(cx);
        let page = editor.buffer().read(cx);
        let head = editor.selections.newest_anchor().head();
        let (head, _) = page.snapshot(cx).anchor_to_buffer_anchor(head)?;
        let buffer = page.buffer(head.buffer_id)?;
        let path = path_of(&buffer, cx)?;
        Some((buffer, path))
    }

    /// File path under the cursor for any overview buffer, including read-only historic diffs.
    pub fn display_path_under_cursor(&self, cx: &App) -> Option<PathBuf> {
        let editor = self.editor.read(cx);
        let page = editor.buffer().read(cx);
        let head = editor.selections.newest_anchor().head();
        let (head, _) = page.snapshot(cx).anchor_to_buffer_anchor(head)?;
        let buffer = page.buffer(head.buffer_id)?;
        path_of(&buffer, cx).or_else(|| buffer.read(cx).file().map(|file| file.full_path(cx)))
    }

    pub fn go_to(&self, point: Point, window: &mut Window, cx: &mut App) {
        self.editor.update(cx, |editor, cx| {
            editor.go_to_singleton_buffer_point(point, window, cx)
        });
    }

    fn label(&self, root: &Path, cx: &App) -> String {
        format!("{}{}", self.name(root), self.dirty_mark(cx))
    }

    pub fn name(&self, root: &Path) -> String {
        if let Some(page) = self.page() {
            return page.name();
        }
        self.path().map_or_else(
            || "[no file]".into(),
            |path| {
                path.strip_prefix(root)
                    .unwrap_or(path)
                    .display()
                    .to_string()
            },
        )
    }
}

/// Never empty, so there always is a current one, which is not hidden.
pub struct Tabs {
    all: Vec<Tab>,
    active: usize,
}

impl Tabs {
    pub fn new(first: Tab) -> Self {
        Self {
            all: vec![first],
            active: 0,
        }
    }

    pub fn current(&self) -> &Tab {
        &self.all[self.active]
    }

    pub fn current_mut(&mut self) -> &mut Tab {
        &mut self.all[self.active]
    }

    pub fn iter(&self) -> std::slice::Iter<'_, Tab> {
        self.all.iter()
    }

    pub fn files_mut(&mut self) -> impl Iterator<Item = &mut OpenFile> {
        self.all.iter_mut().filter_map(Tab::file_mut)
    }

    fn index(&self, id: TabId) -> Option<usize> {
        self.all.iter().position(|tab| tab.id() == id)
    }

    pub fn get(&self, id: TabId) -> Option<&Tab> {
        self.all.iter().find(|tab| tab.id() == id)
    }

    pub fn get_mut(&mut self, id: TabId) -> Option<&mut Tab> {
        self.all.iter_mut().find(|tab| tab.id() == id)
    }

    pub fn with_buffer(&self, buffer: &Entity<Buffer>) -> Option<&Tab> {
        self.all.iter().find(|tab| tab.buffer() == Some(buffer))
    }

    pub fn with_file(&self, file: &FileIdentity) -> Option<&Tab> {
        let mut tabs = self.all.iter();
        tabs.find(|tab| tab.path().map(FilePath::identity) == Some(file))
    }

    pub fn with_page(&self, is_wanted: impl Fn(&Overview) -> bool) -> Option<&Tab> {
        self.all
            .iter()
            .find(|tab| tab.page().is_some_and(&is_wanted))
    }

    fn show(&mut self, index: usize) {
        self.active = index;
        self.all[index].hidden = false;
    }

    /// Leaves everything as it is if the tab is gone.
    pub fn activate(&mut self, id: TabId) {
        if let Some(index) = self.index(id) {
            self.show(index);
        }
    }

    /// Only for a tab that is not the last one left.
    pub fn remove(&mut self, id: TabId) {
        if let Some(index) = self.index(id) {
            self.all.remove(index);
            let active = self.active - usize::from(index < self.active);
            self.show(active.min(self.all.len() - 1));
        }
    }

    /// Adds a tab without going to it.
    pub fn add(&mut self, tab: Tab) {
        self.all.push(tab);
    }

    pub fn add_hidden(&mut self, tab: Tab) {
        self.all.push(Tab {
            hidden: true,
            ..tab
        });
    }

    /// Goes to a new tab, and keeps a blank one to come back to.
    pub fn open_beside(&mut self, tab: Tab) {
        self.all.push(tab);
        self.show(self.all.len() - 1);
    }

    /// Goes to a new tab, which takes the place of a blank one.
    pub fn open(&mut self, tab: Tab, cx: &App) {
        if self.current().is_blank(cx) {
            self.all[self.active] = tab;
        } else {
            self.open_beside(tab);
        }
    }

    /// Closes the current tab and goes to the next one, or to a blank one after the last.
    pub fn close(
        &mut self,
        cx: &mut Context<Root>,
        blank: impl FnOnce(&mut Context<Root>) -> Tab,
    ) -> Tab {
        let closed = self.all.remove(self.active);
        self.settle_hidden(cx);
        let mut shown = self.shown().map(|(index, _)| index).collect::<Vec<_>>();
        if shown.is_empty() {
            shown.push(self.all.len());
            self.all.push(blank(cx));
        }
        let next = shown.iter().find(|index| **index >= self.active);
        self.show(next.or(shown.last()).copied().unwrap_or_default());
        closed
    }

    /// Undoing on a page brings a hidden tab back, so it can go once its file is saved. Without
    /// a page only the tab can undo, save or discard the edits, so then it has to show.
    pub fn settle_hidden(&mut self, cx: &App) {
        let pages = self.all.iter().filter_map(Tab::page);
        let pages = pages.map(Overview::page).collect::<Vec<_>>();
        let mut index = 0;
        let mut active = self.active;
        self.all.retain_mut(|tab| {
            let unsaved = tab.is_dirty(cx);
            let on_page = |buffer: &Entity<Buffer>| {
                let id = buffer.read(cx).remote_id();
                pages.iter().any(|page| page.read(cx).buffer(id).is_some())
            };
            let keep = !tab.hidden || unsaved;
            tab.hidden &= tab.buffer().is_some_and(on_page);
            active -= usize::from(!keep && index < self.active);
            index += 1;
            keep
        });
        self.active = active;
    }

    /// The files with edits that only a page shows so far.
    pub fn edited_on_pages(&self, cx: &App) -> Vec<Entity<Buffer>> {
        let pages = self.all.iter().filter_map(Tab::page);
        let buffers = pages.flat_map(|page| page.page().read(cx).all_buffers());
        let is_edited = |buffer: &Entity<Buffer>| {
            buffer.read(cx).is_dirty() && self.with_buffer(buffer).is_none()
        };
        buffers.filter(is_edited).collect()
    }

    pub fn hidden_unsaved(&self, cx: &App) -> usize {
        let hidden = self.all.iter().filter(|tab| tab.hidden && tab.is_dirty(cx));
        hidden.count()
    }

    fn shown(&self) -> impl Iterator<Item = (usize, &Tab)> {
        self.all.iter().enumerate().filter(|(_, tab)| !tab.hidden)
    }

    pub fn count_shown(&self) -> usize {
        self.shown().count()
    }

    pub fn at_label(&self, label: usize) -> Option<TabId> {
        self.shown().nth(label).map(|(_, tab)| tab.id())
    }

    /// Counted without the hidden ones, as the labels are.
    pub fn active_label(&self) -> usize {
        self.shown()
            .take_while(|(index, _)| *index < self.active)
            .count()
    }

    fn cycle(&mut self, to: Direction, wrap: bool) {
        let shown = self.shown().map(|(index, _)| index).collect::<Vec<_>>();
        let last = shown.len() - 1;
        let next = match (to, self.active_label()) {
            (Direction::Next, active) if active < last => active + 1,
            (Direction::Next, _) if wrap => 0,
            (Direction::Prev, active) if active > 0 => active - 1,
            (Direction::Prev, _) if wrap => last,
            (_, active) => active,
        };
        self.active = shown[next];
    }

    pub fn labels(&self, root: &Path, cx: &App) -> Vec<String> {
        let file_name = |tab: &Tab| Some(tab.path()?.file_name()?.to_owned());
        let label = |tab: &Tab| {
            let name = file_name(tab);
            let same = self.shown().filter(|(_, other)| file_name(other) == name);
            match &name {
                Some(name) if same.count() == 1 => {
                    format!("{}{}", name.display(), tab.dirty_mark(cx))
                }
                _ => tab.label(root, cx),
            }
        };
        self.shown().map(|(_, tab)| label(tab)).collect()
    }
}

impl Root {
    pub fn tab(&self) -> &Tab {
        self.tabs.current()
    }

    /// On a page with several files, the one that the cursor is in, if it is on disk.
    pub fn cursor(&self, cx: &App) -> Option<(Entity<Buffer>, Point)> {
        let tab = self.tab();
        let buffer = match tab.buffer() {
            Some(buffer) => buffer.clone(),
            None => tab.file_under_cursor(cx)?.0,
        };
        Some((buffer, tab.cursor(cx)))
    }

    pub fn show(
        &mut self,
        buffer: Entity<Buffer>,
        path: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The project returns the same buffer for a file that is already open.
        match self.tabs.with_buffer(&buffer).map(Tab::id) {
            Some(id) => {
                if let Some(path) = path.filter(|_| !buffer.read(cx).is_dirty()) {
                    self.restore_unsaved(&buffer, &path, cx);
                }
                self.tabs.activate(id);
            }
            None => {
                if let Some(path) = &path {
                    self.restore_unsaved(&buffer, path, cx);
                }
                let tab = Tab::new(self.project.clone(), buffer, path, window, cx);
                self.tabs.open(tab, cx);
            }
        }
        self.focus_active(window, cx);
    }

    pub fn focus_active(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let focus_handle = gpui::Focusable::focus_handle(&self.tab().editor, cx);
        window.focus(&focus_handle, cx);
        cx.notify();
    }

    pub fn cycle(
        &mut self,
        to: Direction,
        wrap: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.tabs.cycle(to, wrap);
        self.focus_active(window, cx);
    }

    pub fn pick_buffer(&mut self, cx: &mut Context<Self>) {
        let entry = |tab: &Tab| Match::new(tab.label(&self.search_root, cx), Target::Tab(tab.id()));
        let buffers = self.tabs.shown().map(|(_, tab)| entry(tab)).collect();
        self.picker = Some(Picker::new(Kind::Results, buffers));
        cx.notify();
    }

    pub fn close_buffer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.tab().is_dirty(cx) {
            self.notice = format!("unsaved changes ({} discards them)", Keys::name(":bc!", cx));
        } else {
            self.discard_buffer(window, cx);
        }
    }

    pub fn discard_buffer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let project = self.project.clone();
        let closed = self.tabs.close(cx, |cx| {
            let buffer = cx.new(|cx| Buffer::local("", cx));
            Tab::new(project, buffer, None, window, cx)
        });
        // Going back must not bring a discarded version of the file to life again.
        self.jumps.retain(|jump| !jump.is_to(&closed));
        // Nor must opening the file again, as a comment or an open change can keep it loaded.
        if closed.is_dirty(cx)
            && closed.path().is_some()
            && let Some(buffer) = closed.buffer()
        {
            let buffers = [buffer.clone()].into_iter().collect();
            self.project
                .update(cx, |project, cx| project.reload_buffers(buffers, false, cx))
                .detach_and_log_err(cx);
        }
        self.focus_active(window, cx);
    }

    pub fn bar_rows(&self) -> u16 {
        u16::from(self.tabs.count_shown() > 1)
    }
}
