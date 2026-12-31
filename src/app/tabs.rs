use std::path::{Path, PathBuf};

use editor::{Direction, Editor};
use gpui::{App, AppContext as _, Context, Entity, Subscription, TaskExt as _, Window};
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

/// Tabs stay open so that undo history and unsaved changes survive switching.
pub struct Tab {
    pub editor: Entity<Editor>,
    pub buffer: Entity<Buffer>,
    pub path: Option<FilePath>,
    /// Set for a page with parts of several files. Its `buffer` stays empty and only identifies the tab.
    pub overview: Option<Overview>,
    /// Opened by an edit on such a page, to keep that safe, and not looked at since.
    pub hidden: bool,
    pub news: News,
    _subscriptions: [Subscription; 2],
}

impl Tab {
    pub fn new(
        project: Entity<Project>,
        buffer: Entity<Buffer>,
        path: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Root>,
    ) -> Self {
        let page = cx.new(|cx| MultiBuffer::singleton(buffer.clone(), cx));
        Self::showing(page, project, buffer, path, window, cx)
    }

    pub fn overview(
        project: Entity<Project>,
        overview: Overview,
        window: &mut Window,
        cx: &mut Context<Root>,
    ) -> Self {
        let buffer = cx.new(|cx| Buffer::local("", cx));
        let mut tab = Self::showing(overview.page(), project, buffer, None, window, cx);
        tab.overview = Some(overview);
        tab
    }

    fn showing(
        page: Entity<MultiBuffer>,
        project: Entity<Project>,
        buffer: Entity<Buffer>,
        path: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Root>,
    ) -> Self {
        let editor = cx.new(|cx| {
            let mut editor = Editor::for_multibuffer(page, Some(project), window, cx);
            editor.set_show_gutter(false, cx);
            editor.disable_scrollbars_and_minimap(window, cx);
            editor
        });
        let language = |buffer: &Entity<Buffer>, cx: &App| Some(buffer.read(cx).language()?.name());
        if let Some(language) = language(&buffer, cx) {
            // `Root` may still be under construction here.
            let root = cx.weak_entity();
            cx.defer(move |cx| {
                root.update(cx, |this, cx| this.start_extensions(&language, cx))
                    .ok();
            });
        }
        Self {
            _subscriptions: [
                cx.observe_in(&editor, window, |this, _, window, cx| {
                    this.show_review(window, cx);
                    this.expand_followed(window, cx);
                    this.pending_keys_changed(window, cx);
                    cx.notify();
                }),
                cx.subscribe(&buffer, move |this, buffer, event, cx| {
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
                }),
            ],
            editor,
            news: News::new(buffer.read(cx)),
            buffer,
            path: path.map(FilePath::from),
            overview: None,
            hidden: false,
        }
    }

    pub fn is_dirty(&self, cx: &App) -> bool {
        self.buffer.read(cx).is_dirty()
    }

    pub fn is_blank(&self, cx: &App) -> bool {
        self.path.is_none() && self.overview.is_none() && !self.is_dirty(cx)
    }

    pub fn is_read_only(&self) -> bool {
        self.overview.as_ref().is_some_and(|page| page.is_diff())
    }

    pub fn dirty_mark(&self, cx: &App) -> &'static str {
        dirty_mark(self.buffer.read(cx))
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
        if let Some(overview) = &self.overview {
            return overview.name();
        }
        self.path.as_ref().map_or_else(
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

/// Never empty, so there always is a current one.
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

    pub fn iter_mut(&mut self) -> std::slice::IterMut<'_, Tab> {
        self.all.iter_mut()
    }

    pub fn active(&self) -> usize {
        self.active
    }

    pub fn activate(&mut self, index: usize) {
        self.active = index.min(self.all.len().saturating_sub(1));
    }

    pub fn position(&self, buffer: &Entity<Buffer>) -> Option<usize> {
        self.all.iter().position(|tab| tab.buffer == *buffer)
    }

    pub fn with_file(&self, file: &FileIdentity) -> Option<(usize, &Tab)> {
        let mut tabs = self.all.iter().enumerate();
        tabs.find(|(_, tab)| tab.path.as_ref().map(FilePath::identity) == Some(file))
    }

    /// Only for a tab that is not the last one left.
    pub fn remove(&mut self, index: usize) {
        self.all.remove(index);
        self.activate(self.active - usize::from(index < self.active));
    }

    pub fn add(&mut self, tab: Tab) {
        self.all.push(tab);
    }

    pub fn open(&mut self, tab: Tab, cx: &App) {
        if self.current().is_blank(cx) {
            self.all[self.active] = tab;
        } else {
            self.all.push(tab);
            self.active = self.all.len() - 1;
        }
    }

    pub fn shown(&self) -> impl Iterator<Item = (usize, &Tab)> {
        self.all.iter().enumerate().filter(|(_, tab)| !tab.hidden)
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
        let file_name = |tab: &Tab| Some(tab.path.as_ref()?.file_name()?.to_owned());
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

    pub fn cursor(&self, cx: &App) -> (Entity<Buffer>, Point) {
        let tab = self.tab();
        let shown = tab
            .overview
            .as_ref()
            .and_then(|_| tab.file_under_cursor(cx));
        let buffer = shown.map_or_else(|| tab.buffer.clone(), |(buffer, _)| buffer);
        (buffer, tab.cursor(cx))
    }

    pub fn show(
        &mut self,
        buffer: Entity<Buffer>,
        path: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The project returns the same buffer for a file that is already open.
        match self.tabs.position(&buffer) {
            Some(index) => self.tabs.activate(index),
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
        self.tabs.current_mut().hidden = false;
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
        let entry = |tab: &Tab| {
            let target = Target::Buffer {
                buffer: tab.buffer.clone(),
                path: tab.path.clone().map(PathBuf::from).unwrap_or_default(),
                point: None,
            };
            Match::new(tab.label(&self.search_root, cx), target)
        };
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
        let closed = self.tabs.all.remove(self.tabs.active);
        self.settle_hidden(cx);
        let shown = self.tabs.shown().map(|(index, _)| index);
        let shown = shown.collect::<Vec<_>>();
        let active = self.tabs.active;
        let next = shown.iter().find(|index| **index >= active);
        self.tabs.active = match next.or(shown.last()) {
            Some(index) => *index,
            None => {
                let buffer = cx.new(|cx| Buffer::local("", cx));
                self.tabs.add(Tab::new(project, buffer, None, window, cx));
                self.tabs.all.len() - 1
            }
        };
        // Going back must not bring a discarded version of the file to life again.
        self.jumps.retain(|(buffer, _)| *buffer != closed.buffer);
        // Nor must opening the file again, as a comment or an open change can keep it loaded.
        if closed.is_dirty(cx) && closed.path.is_some() {
            let buffers = [closed.buffer].into_iter().collect();
            self.project
                .update(cx, |project, cx| project.reload_buffers(buffers, false, cx))
                .detach_and_log_err(cx);
        }
        self.focus_active(window, cx);
    }

    pub fn bar_rows(&self) -> u16 {
        u16::from(self.tabs.shown().count() > 1)
    }
}
