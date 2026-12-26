//! The fuzzy file picker, using the same matcher and file index as Zed's file finder.

use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use gpui::{App, Context, Entity, Task, TaskExt as _, Window};
use language::{Buffer, Point};
use project::{Candidates, PathMatchCandidateSet, git_store::StatusEntry};

use git::status::StageStatus;

use crate::Root;

const LIMIT: usize = 100;

#[derive(Clone)]
pub struct Match {
    /// Relative to the project root, for display.
    pub name: String,
    /// Byte offsets of the matched characters in `name`.
    pub positions: Vec<usize>,
    pub path: PathBuf,
    /// Set for buffers that are already loaded, with the position to go to if there is one.
    pub location: Option<(Entity<Buffer>, Option<Point>)>,
}

#[derive(Default)]
pub struct Picker {
    pub query: String,
    pub matches: Vec<Match>,
    /// Open buffers or language server results to filter, instead of the project's files.
    locations: Option<Vec<Match>>,
    pub selected: usize,
    /// Enter was pressed before the matches for the current query arrived.
    confirm: bool,
    cancel: Arc<AtomicBool>,
    search: Option<Task<()>>,
    /// A project search that is still adding to `locations`.
    pub stream: Option<Task<()>>,
    /// Lists files with uncommitted changes, kept up to date while open.
    pub changes: bool,
    /// Set when choosing the agent that gets the comments.
    pub agents: Vec<crate::comments::Agent>,
    /// The project search stopped early.
    pub limited: bool,
}

impl Picker {
    pub fn locations(locations: Vec<Match>) -> Self {
        let mut picker = Self::default();
        picker.matches = locations.clone();
        picker.locations = Some(locations);
        picker
    }

    pub fn add_locations(&mut self, found: Vec<Match>) {
        self.locations.get_or_insert_default().extend(found);
    }

    /// The index in the list's first row, on a screen of `rows`.
    pub fn first_shown(&self, rows: u16) -> usize {
        let list_rows = usize::from(rows).saturating_sub(1).max(1);
        (self.selected + 1).saturating_sub(list_rows)
    }

    pub fn count(&self) -> String {
        let kind = if self.changes {
            "changed files"
        } else if !self.agents.is_empty() {
            "agents, choose who gets the comments"
        } else if self.locations.is_some() {
            "results"
        } else {
            "files"
        };
        let more = if self.stream.is_some() {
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
fn describe(entry: &StatusEntry) -> String {
    let status = entry.status;
    let mut text = String::from(if status.is_conflicted() {
        "conflict"
    } else if status.is_untracked() {
        "untracked"
    } else if status.is_deleted() {
        "deleted"
    } else if status.is_created() {
        "added"
    } else {
        "modified"
    });
    if let Some(stat) = &entry.diff_stat {
        text += &format!(" +{} -{}", stat.added, stat.deleted);
    }
    match status.staging() {
        StageStatus::Staged => text += ", staged",
        StageStatus::PartiallyStaged => text += ", partly staged",
        StageStatus::Unstaged => {}
    }
    text
}

impl Drop for Picker {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
    }
}

impl Root {
    pub fn open_picker(&mut self, cx: &mut Context<Self>) {
        self.picker = Some(Picker::default());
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
        let mut picker = Picker::default();
        picker.changes = true;
        self.picker = Some(picker);
        self.refresh_picker(cx);
    }

    fn changed_files(&self, cx: &App) -> Vec<Match> {
        let store = self.project.read(cx).git_store().read(cx);
        let mut files = store
            .repositories()
            .values()
            .flat_map(|repository| {
                let repository = repository.read(cx);
                repository.cached_status().filter_map(|entry| {
                    entry.status.has_changes().then(|| {
                        let path = repository.repo_path_to_abs_path(&entry.repo_path);
                        let shown = path.strip_prefix(&self.search_root).unwrap_or(&path);
                        Match {
                            name: format!("{}  {}", shown.display(), describe(&entry)),
                            positions: Vec::new(),
                            path,
                            location: None,
                        }
                    })
                })
            })
            .collect::<Vec<_>>();
        files.sort_by(|a, b| a.path.cmp(&b.path));
        files
    }

    /// Recomputes the matches, after typing or when the index changes.
    pub fn refresh_picker(&mut self, cx: &mut Context<Self>) {
        let changes = match &self.picker {
            Some(picker) if picker.changes => Some(self.changed_files(cx)),
            _ => None,
        };
        let Some(picker) = self.picker.as_mut() else {
            return;
        };
        if changes.is_some() {
            picker.locations = changes;
        }
        cx.notify();
        if let Some(locations) = &picker.locations {
            let query = picker.query.to_lowercase();
            picker.matches = locations
                .iter()
                .filter(|found| found.name.to_lowercase().contains(&query))
                .cloned()
                .collect();
            picker.selected = picker.selected.min(picker.matches.len().saturating_sub(1));
            return;
        }
        let worktrees = self
            .project
            .read(cx)
            .visible_worktrees(cx)
            .map(|worktree| worktree.read(cx).snapshot())
            .collect::<Vec<_>>();

        picker.cancel.store(true, Ordering::Release);
        if picker.query.trim().is_empty() {
            picker.search = None;
            picker.matches = worktrees
                .iter()
                .flat_map(|worktree| {
                    worktree.files(false, 0).map(|entry| Match {
                        name: entry.path.as_unix_str().to_string(),
                        positions: Vec::new(),
                        path: worktree.absolutize(&entry.path),
                        location: None,
                    })
                })
                .take(LIMIT)
                .collect();
            picker.selected = picker.selected.min(picker.matches.len().saturating_sub(1));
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
                    Some(Match {
                        name: found.path.as_unix_str().to_string(),
                        positions: found.positions,
                        path: worktree.absolutize(&found.path),
                        location: None,
                    })
                })
                .collect::<Vec<_>>();
            this.update(cx, |this, cx| {
                if let Some(picker) = this.picker.as_mut() {
                    picker.selected = picker.selected.min(matches.len().saturating_sub(1));
                    picker.matches = matches;
                    picker.search = None;
                    if std::mem::take(&mut picker.confirm) {
                        this.confirm_picker(cx);
                    }
                    cx.notify();
                }
            })
            .ok();
        }));
    }

    fn confirm_picker(&mut self, cx: &mut Context<Self>) {
        let Some(picker) = self.picker.as_mut() else {
            return;
        };
        if picker.search.is_some() {
            picker.confirm = true;
            return;
        }
        if let Some(chosen) = picker.matches.get(picker.selected) {
            let Match { path, location, .. } = chosen.clone();
            let review = picker.changes;
            let agents = std::mem::take(&mut picker.agents);
            self.picker = None;
            if !agents.is_empty() {
                self.agent_picked(&agents, &path, cx);
                return;
            }
            match location {
                Some((buffer, point)) => {
                    let window = self.window;
                    // The window is already being updated while a key is handled.
                    cx.spawn(async move |this, cx| {
                        window.update(cx, |_, window, cx| {
                            this.update(cx, |this, cx| this.jump(buffer, path, point, window, cx))
                        })?
                    })
                    .detach_and_log_err(cx);
                }
                None => self.open_file(path, review, cx),
            }
        }
    }

    pub fn picker_click(&mut self, row: u16, rows: u16, cx: &mut Context<Self>) {
        if let Some(picker) = self.picker.as_mut()
            && let Some(row) = usize::from(row).checked_sub(1)
            && picker.first_shown(rows) + row < picker.matches.len()
        {
            picker.selected = picker.first_shown(rows) + row;
            self.confirm_picker(cx);
        }
    }

    pub fn picker_key(&mut self, key: KeyEvent, _: &mut Window, cx: &mut Context<Self>) {
        let Some(picker) = self.picker.as_mut() else {
            return;
        };
        cx.notify();
        let control = key.modifiers.contains(KeyModifiers::CONTROL);
        let last = picker.matches.len().saturating_sub(1);
        match key.code {
            KeyCode::Esc => self.picker = None,
            KeyCode::Char('c') if control => self.picker = None,
            KeyCode::Enter => self.confirm_picker(cx),
            KeyCode::Up | KeyCode::BackTab => {
                picker.selected = picker.selected.checked_sub(1).unwrap_or(last)
            }
            KeyCode::Char('p' | 'k') if control => {
                picker.selected = picker.selected.checked_sub(1).unwrap_or(last)
            }
            KeyCode::Down | KeyCode::Tab => {
                picker.selected = if picker.selected >= last {
                    0
                } else {
                    picker.selected + 1
                }
            }
            KeyCode::Char('n' | 'j') if control => {
                picker.selected = if picker.selected >= last {
                    0
                } else {
                    picker.selected + 1
                }
            }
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
