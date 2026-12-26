//! Follow mode: shows each change on disk as it happens, such as an agent's edits.

use std::{ops::Range, path::PathBuf, time::Duration};

use editor::actions::ExpandAllDiffHunks;
use gpui::{App, Context, Entity, Task, TaskExt as _, Window};
use language::{Buffer, ToOffset as _, ToPoint as _};
use project::{PathChange, UpdatedEntriesSet, WorktreeId};

use crate::Root;

/// Changes are collected for this long, so that quick edits do not make the screen flicker.
const DELAY: Duration = Duration::from_millis(400);
/// More files than this at once is a checkout or a formatter, not an edit to watch.
const BURST: usize = 20;

#[derive(Default)]
pub struct Follow {
    changed: Vec<PathBuf>,
    timer: Option<Task<()>>,
    /// The change on screen. Without a position, the file's first hunk is shown.
    target: Option<(Entity<Buffer>, Option<language::Anchor>)>,
    /// The hunks that are already expanded, as diffs are updated after their file.
    shown: Vec<Range<language::Anchor>>,
}

impl Root {
    pub fn start_follow(&mut self, cx: &mut Context<Self>) {
        self.remember_position(cx);
        for tab in &mut self.tabs {
            tab.seen = tab.buffer.read(cx).version();
            tab.news = false;
        }
        self.follow = Some(Follow::default());
        self.notice = "waiting for changes, any key stops".into();
        cx.notify();
    }

    pub fn stop_follow(&mut self) {
        if self.follow.take().is_some() {
            self.notice = "stopped following (space F resumes)".into();
        }
    }

    /// The text that arrived with the change shown last.
    pub fn fresh(&self, cx: &App) -> Vec<Range<usize>> {
        let tab = self.tab();
        let buffer = tab.buffer.read(cx);
        tab.fresh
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
        let Some(tab) = self.tabs.iter_mut().find(|tab| tab.buffer == *buffer) else {
            return;
        };
        let buffer = buffer.read(cx);
        let fresh = buffer
            .edits_since::<usize>(&tab.seen)
            .map(|edit| buffer.anchor_after(edit.new.start)..buffer.anchor_before(edit.new.end))
            .collect::<Vec<_>>();
        tab.seen = buffer.version();
        if !fresh.is_empty() {
            tab.fresh = fresh;
            tab.news = true;
        }
        let path = tab.path.clone();
        self.files_changed(path.into_iter().collect(), cx);
    }

    pub fn files_changed(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        let window = self.window;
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
        follow.timer = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(DELAY).await;
            window
                .update(cx, |_, window, cx| {
                    this.update(cx, |this, cx| this.follow_latest(window, cx))
                })
                .ok();
        }));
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
                "{} files changed at once (space g lists them)",
                changed.len()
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

        let open = |tab: &crate::Tab| tab.path.as_ref() == Some(&path);
        let Some(index) = self.tabs.iter().position(open) else {
            self.follow_into(path, cx);
            return;
        };
        let tab = &mut self.tabs[index];
        let buffer = tab.buffer.read(cx);
        if buffer.has_conflict() {
            let name = tab.name(&self.search_root);
            self.notice = format!("{name} has unsaved edits here, and changed on disk");
            return;
        }
        // Without news the file is still being reloaded, which reports a change again.
        if !std::mem::take(&mut tab.news) {
            return;
        }
        let Some(first) = tab.fresh.first() else {
            return;
        };
        let target = (tab.buffer.clone(), Some(first.start));
        self.active = index;
        self.focus_active(window, cx);
        self.follow_target(target, window, cx);
    }

    fn follow_into(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let open = self
            .project
            .update(cx, |project, cx| project.open_local_buffer(&path, cx));
        let window = self.window;
        cx.spawn(async move |this, cx| {
            // Images and other files that are not text cannot be shown.
            let Ok(buffer) = open.await else {
                return anyhow::Ok(());
            };
            window.update(cx, |_, window, cx| {
                this.update(cx, |this, cx| {
                    // A key may have been pressed while the file was loading.
                    if this.follow.is_some() {
                        this.show(buffer.clone(), Some(path), window, cx);
                        this.follow_target((buffer, None), window, cx);
                    }
                })
            })?
        })
        .detach_and_log_err(cx);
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
            self.tab().editor.clone().update(cx, |editor, cx| {
                editor.go_to_singleton_buffer_point(point, window, cx)
            });
        }
        self.expand_followed(window, cx);
    }

    /// Runs whenever the editor changes, and expands hunks that were not there before.
    pub fn expand_followed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let editor = self.tab().editor.clone();
        let buffer = self.tab().buffer.clone();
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
