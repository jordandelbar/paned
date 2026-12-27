use std::{collections::BTreeSet, path::PathBuf};

use anyhow::Result;
use buffer_diff::BufferDiff;
use editor::multibuffer_context_lines;
use futures::future::join_all;
use gpui::{App, AppContext as _, Context, Entity, Subscription, Window};
use language::{Buffer, Capability};
use multi_buffer::{Event, MultiBuffer, PathKey};

use crate::{
    app::{Root, tabs::Tab},
    picker::Target,
};

use super::navigation::path_of;

/// Every change since the last commit, on one page.
pub struct Overview {
    page: Entity<MultiBuffer>,
    files: BTreeSet<PathKey>,
    _edits: Subscription,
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
        let open = self.tabs.iter().position(|tab| tab.overview.is_some());
        let page = open
            .and_then(|index| self.tabs.iter().nth(index)?.overview.as_ref())
            .map(|overview| overview.page.clone())
            .unwrap_or_else(|| {
                cx.new(|cx| {
                    let mut page = MultiBuffer::new(Capability::ReadWrite);
                    page.set_all_diff_hunks_expanded(cx);
                    page
                })
            });
        let shown = page.update(cx, |page, cx| {
            let context = multibuffer_context_lines(cx);
            let mut shown = BTreeSet::new();
            for (buffer, diff) in &files {
                let text = buffer.read(cx).snapshot();
                let hunks = diff.read(cx).snapshot(cx);
                let hunks = hunks.hunks(&text).map(|hunk| hunk.range);
                let hunks = hunks.collect::<Vec<_>>();
                if hunks.is_empty() {
                    continue;
                }
                let file = PathKey::for_buffer(buffer, cx);
                page.set_excerpts_for_path(file.clone(), buffer.clone(), hunks, context, cx);
                page.add_diff(diff.clone(), cx);
                shown.insert(file);
            }
            shown
        });
        for (buffer, _) in &files {
            if let Some(language) = buffer.read(cx).language().map(|language| language.name()) {
                self.start_extensions(&language, cx);
            }
        }
        self.remember_position(cx);
        match open {
            Some(index) => {
                self.tabs.activate(index);
                if let Some(overview) = &mut self.tabs.current_mut().overview {
                    let gone = overview.files.difference(&shown).cloned();
                    let gone = gone.collect::<Vec<_>>();
                    page.update(cx, |page, cx| page.remove_excerpts_for_paths(gone, cx));
                    overview.files = shown;
                }
            }
            None => {
                let edits = cx.subscribe_in(&page, window, |this, _, event, window, cx| {
                    if matches!(event, Event::Edited { .. } | Event::DirtyChanged) {
                        this.open_edited(window, cx);
                    }
                });
                let overview = Overview {
                    page,
                    files: shown,
                    _edits: edits,
                };
                let tab = Tab::overview(self.project.clone(), overview, window, cx);
                self.tabs.open(tab, cx);
            }
        }
        self.focus_active(window, cx);
        for (buffer, _) in &files {
            if let Some(path) = path_of(buffer, cx) {
                self.restore_unsaved(buffer, &path, cx);
            }
        }
        self.open_edited(window, cx);
    }

    /// Files edited on the page get a tab, which is what saves them, warns before quitting and
    /// brings unsaved edits back.
    fn open_edited(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut overviews = self.tabs.iter().filter_map(|tab| tab.overview.as_ref());
        let Some(overview) = overviews.next() else {
            return;
        };
        let buffers = overview.page.read(cx).all_buffers_iter();
        let edited = buffers.filter(|buffer| buffer.read(cx).is_dirty() && !self.tabs.has(buffer));
        for buffer in edited.collect::<Vec<_>>() {
            let path = path_of(&buffer, cx);
            let project = self.project.clone();
            self.tabs.add(Tab::new(project, buffer, path, window, cx));
            self.unsaved_changed(cx);
        }
        cx.notify();
    }

    pub fn open_from_overview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((buffer, path)) = self.tab().file_under_cursor(cx) {
            let point = self.tab().cursor(cx);
            self.jump(buffer, path, Some(point), window, cx);
        }
    }
}

impl Overview {
    pub fn page(&self) -> Entity<MultiBuffer> {
        self.page.clone()
    }

    pub fn has(&self, buffer: &Entity<Buffer>, cx: &App) -> bool {
        let id = buffer.read(cx).remote_id();
        self.page.read(cx).buffer(id).is_some()
    }
}
