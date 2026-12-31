use std::{ops::Range, path::PathBuf, time::Duration};

use editor::actions::ExpandAllDiffHunks;
use gpui::{App, Context, Entity, Task, TaskExt as _, Window};
use language::{Buffer, ToOffset as _, ToPoint as _};
use project::{PathChange, UpdatedEntriesSet, WorktreeId};

use super::files::{FileIdentity, FilePath};
use crate::{
    app::{Root, tabs::OpenFile},
    zed::mode::Keys,
};

/// Changes are collected for this long, so that quick edits do not make the screen flicker.
const DELAY: Duration = Duration::from_millis(400);
/// More files than this at once is a checkout or a formatter, not an edit to watch.
const BURST: usize = 20;

#[derive(Default)]
pub struct Follow {
    changed: Vec<PathBuf>,
    timer: Option<Task<()>>,
    target: Option<(Entity<Buffer>, Option<language::Anchor>)>,
    shown: Vec<Range<language::Anchor>>,
}

pub struct News {
    seen: clock::Global,
    unread: bool,
    added: Vec<Range<language::Anchor>>,
}

impl News {
    pub fn new(buffer: &Buffer) -> Self {
        Self {
            seen: buffer.version(),
            unread: false,
            added: Vec::new(),
        }
    }

    fn restart(&mut self, buffer: &Buffer) {
        self.seen = buffer.version();
        self.unread = false;
    }

    fn reloaded(&mut self, buffer: &Buffer) {
        let added = buffer
            .edits_since::<usize>(&self.seen)
            .map(|edit| buffer.anchor_after(edit.new.start)..buffer.anchor_before(edit.new.end))
            .collect::<Vec<_>>();
        self.seen = buffer.version();
        if !added.is_empty() {
            self.added = added;
            self.unread = true;
        }
    }

    pub fn clear(&mut self) {
        self.added.clear();
    }
}

impl Root {
    pub fn start_follow(&mut self, cx: &mut Context<Self>) {
        self.remember_position(cx);
        for file in self.tabs.files_mut() {
            file.news.restart(file.buffer.read(cx));
        }
        self.follow = Some(Follow::default());
        self.notice = "waiting for changes, any key stops".into();
        cx.notify();
    }

    pub fn stop_follow(&mut self, cx: &App) {
        if self.follow.take().is_some() {
            self.notice = format!("stopped following ({} resumes)", Keys::name("space F", cx));
        }
    }

    pub fn fresh(&self, cx: &App) -> Vec<Range<usize>> {
        let Some(file) = self.tab().file() else {
            return Vec::new();
        };
        let buffer = file.buffer.read(cx);
        file.news
            .added
            .iter()
            .map(|range| range.start.to_offset(buffer)..range.end.to_offset(buffer))
            .filter(|range| !range.is_empty())
            .collect()
    }

    pub fn entries_changed(
        &mut self,
        worktree: WorktreeId,
        changes: &UpdatedEntriesSet,
        cx: &mut Context<Self>,
    ) {
        if self.follow.is_none() {
            return;
        }
        let Some(worktree) = self.project.read(cx).worktree_for_id(worktree, cx) else {
            return;
        };
        let worktree = worktree.read(cx).snapshot();
        let paths = changes
            .iter()
            .filter(|(_, _, change)| !matches!(change, PathChange::Loaded | PathChange::Removed))
            .filter_map(|(_, id, _)| worktree.entry_for_id(*id))
            .filter(|entry| entry.is_file() && !entry.is_ignored)
            .map(|entry| worktree.absolutize(&entry.path))
            .collect();
        self.files_changed(paths, cx);
    }

    /// Notes what each reload brought, even for files that are not shown because another one changed
    /// at the same time. Otherwise their next change would lead to this one.
    pub fn reloaded(&mut self, buffer: &Entity<Buffer>, cx: &mut Context<Self>) {
        if self.follow.is_none() {
            return;
        }
        let Some(file) = self.tabs.files_mut().find(|file| file.buffer == *buffer) else {
            return;
        };
        file.news.reloaded(buffer.read(cx));
        let path = file.path.clone();
        self.files_changed(path.into_iter().map(PathBuf::from).collect(), cx);
    }

    pub fn files_changed(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        let Some(follow) = self.follow.as_mut() else {
            return;
        };
        for path in paths {
            if !follow.changed.contains(&path) {
                follow.changed.push(path);
            }
        }
        if follow.changed.is_empty() || follow.timer.is_some() {
            return;
        }
        let delay = cx.background_executor().timer(DELAY);
        let timer = self.after(delay, cx, |this, (), window, cx| {
            this.follow_latest(window, cx);
        });
        if let Some(follow) = self.follow.as_mut() {
            follow.timer = Some(timer);
        }
    }

    fn follow_latest(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(follow) = self.follow.as_mut() else {
            return;
        };
        follow.timer = None;
        let changed = std::mem::take(&mut follow.changed);
        cx.notify();
        if changed.len() > BURST {
            self.notice = format!(
                "{} files changed at once ({} lists them)",
                changed.len(),
                Keys::name("space g", cx)
            );
            return;
        }
        // Many programs write a temporary file first, which is gone by now.
        let latest = changed
            .into_iter()
            .filter_map(|path| Some((path.metadata().ok()?.modified().ok()?, path)))
            .max();
        let Some((_, path)) = latest else {
            return;
        };

        let identity = FileIdentity::of(&path);
        let Some(tab) = self.tabs.with_file(&identity) else {
            self.follow_into(path, cx);
            return;
        };
        let (id, name) = (tab.id(), tab.name(&self.search_root));
        let has_identity =
            |file: &&mut OpenFile| file.path.as_ref().map(FilePath::identity) == Some(&identity);
        let Some(file) = self.tabs.files_mut().find(has_identity) else {
            return;
        };
        // Zed only watches the symlink itself, not the file it leads to.
        let through_symlink = file.path.as_deref() != Some(&path);
        let buffer = file.buffer.read(cx);
        if buffer.has_conflict() || through_symlink && buffer.is_dirty() {
            self.notice = format!("{name} has unsaved edits here, and changed on disk");
            return;
        }
        // Without news the file is still being reloaded, which reports a change again.
        if !std::mem::take(&mut file.news.unread) {
            if through_symlink {
                let buffers = [file.buffer.clone()].into_iter().collect();
                self.project
                    .update(cx, |project, cx| project.reload_buffers(buffers, false, cx))
                    .detach_and_log_err(cx);
            }
            return;
        }
        let Some(first) = file.news.added.first() else {
            return;
        };
        let target = (file.buffer.clone(), Some(first.start));
        self.tabs.activate(id);
        self.focus_active(window, cx);
        self.follow_target(target, window, cx);
    }

    fn follow_into(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let open = self
            .project
            .update(cx, |project, cx| project.open_local_buffer(&path, cx));
        self.after(open, cx, |this, opened, window, cx| {
            // Images and other files that are not text cannot be shown. A key may have been pressed
            // while the file was loading.
            if let Ok(buffer) = opened
                && this.follow.is_some()
            {
                this.show(buffer.clone(), Some(path), window, cx);
                this.follow_target((buffer, None), window, cx);
            }
        })
        .detach();
    }

    fn follow_target(
        &mut self,
        target: (Entity<Buffer>, Option<language::Anchor>),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let point = target.1.map(|anchor| anchor.to_point(target.0.read(cx)));
        if let Some(follow) = self.follow.as_mut() {
            follow.target = Some(target);
            follow.shown.clear();
        }
        self.notice.clear();
        if let Some(point) = point {
            self.tab().go_to(point, window, cx);
        }
        self.expand_followed(window, cx);
    }

    pub fn expand_followed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let editor = self.tab().editor.clone();
        let Some(buffer) = self.tab().buffer().cloned() else {
            return;
        };
        let Some(follow) = self.follow.as_mut() else {
            return;
        };
        let Some((_, position)) = follow.target.as_ref().filter(|(shown, _)| *shown == buffer)
        else {
            return;
        };
        let snapshot = editor.read(cx).buffer().read(cx).snapshot(cx);
        let hunks = snapshot
            .diff_hunks()
            .map(|hunk| hunk.buffer_range)
            .collect::<Vec<_>>();
        if hunks.is_empty() || hunks == follow.shown {
            return;
        }
        let position = position.unwrap_or(hunks[0].start);
        follow.shown = hunks;
        let point = position.to_point(buffer.read(cx));
        editor.update(cx, |editor, cx| {
            editor.expand_all_diff_hunks(&ExpandAllDiffHunks, window, cx);
            // Old lines may have pushed the change off the screen.
            editor.go_to_singleton_buffer_point(point, window, cx);
        });
    }
}
