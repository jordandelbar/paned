use std::{
    collections::{HashMap, HashSet},
    ops::Range,
    path::PathBuf,
    time::Duration,
};

use anyhow::Result;
use editor::Direction;
use gpui::{Context, Entity, Task, Window};
use language::{Buffer, Point, ToPoint as _};
use project::search::{SearchQuery, SearchResult};

use crate::app::{
    Root,
    prompt::{Prompt, PromptKind},
};

use super::{
    navigation::path_of,
    overview::{Listed, Page},
    search::{Case, Query, bad_pattern, build},
};

/// Every file with a match is loaded, which for 10,000 of them can take gigabytes.
const TYPING_LIMIT: usize = 1000;
/// As in Zed. Only searched for once, after Enter.
const LIMIT: usize = 10_000;
/// Keys typed faster than this share one search.
const PAUSE: Duration = Duration::from_millis(60);

/// Lasts until its results are kept with Enter, or thrown away.
pub struct ProjectSearch {
    from: Entity<Buffer>,
    query: Option<Query>,
    page: Option<Entity<Buffer>>,
    searching: Option<Task<()>>,
    confirmed: bool,
    limited: bool,
}

struct Found {
    files: Vec<(Entity<Buffer>, Vec<Range<Point>>)>,
    limited: bool,
}

impl Root {
    pub fn start_project_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.cancel_project_search(window, cx);
        self.search.project = Some(ProjectSearch {
            from: self.tab().buffer.clone(),
            query: self.search.query.take(),
            page: None,
            searching: None,
            confirmed: false,
            limited: false,
        });
        self.prompt = Some(Prompt::new(PromptKind::ProjectSearch, String::new()));
        cx.notify();
    }

    pub fn preview_project_search(
        &mut self,
        text: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.notify();
        if text.is_empty() {
            self.leave_results(window, cx);
            return;
        }
        let query = build(&text, Case::Smart);
        let Some(search) = self.search.project.as_mut() else {
            return;
        };
        // A half typed pattern is often invalid: what the last valid one found stays.
        search.searching = None;
        let Ok(query) = query else {
            return;
        };
        let limit = if search.confirmed {
            LIMIT
        } else {
            TYPING_LIMIT
        };
        let found = self.search_files(query, limit, cx);
        let searching = self.after(found, cx, move |this, found, window, cx| {
            match found {
                Ok(found) => this.show_results(&text, found, window, cx),
                Err(error) => {
                    this.cancel_project_search(window, cx);
                    this.notice = format!("{error:#}");
                }
            }
            cx.notify();
        });
        if let Some(search) = self.search.project.as_mut() {
            search.searching = Some(searching);
        }
    }

    fn search_files(
        &self,
        query: SearchQuery,
        limit: usize,
        cx: &mut Context<Self>,
    ) -> Task<Result<Found>> {
        let root = self.search_root.clone();
        let project = self.project.clone();
        // A file opened outside a repository lives in its own single-file worktree; when search
        // later opens the folder worktree, reuse the already-open buffer so edits cannot diverge.
        let open_tabs = self
            .tabs
            .iter()
            .filter_map(|tab| Some((tab.path.clone()?, tab.buffer.clone())))
            .collect::<HashMap<PathBuf, Entity<Buffer>>>();
        cx.spawn(async move |_, cx| {
            cx.background_executor().timer(PAUSE).await;
            let index = project.update(cx, |project, cx| {
                project.find_or_create_worktree(root.clone(), true, cx)
            });
            let (root_worktree, _) = index.await?;
            let root_id = root_worktree.read_with(cx, |worktree, _| worktree.id());
            let local_query = query.clone();
            let results = project.update(cx, |project, cx| project.search(query, cx));
            let mut found = Found {
                files: Vec::new(),
                limited: false,
            };
            let mut matched_open = HashSet::new();
            let mut left = limit;
            while let Ok(result) = results.rx.recv().await {
                match result {
                    SearchResult::Buffer { buffer, ranges } => {
                        let in_root = buffer.read_with(cx, |buffer, cx| {
                            buffer
                                .file()
                                .is_some_and(|file| file.worktree_id(cx) == root_id)
                        });
                        if !in_root {
                            continue;
                        }
                        let path = cx.update(|cx| path_of(&buffer, cx));
                        if let Some(ref path) = path
                            && let Some(open) = open_tabs.get(path)
                            && *open != buffer
                        {
                            if !matched_open.insert(path.clone()) {
                                continue;
                            }
                            let snapshot = open.read_with(cx, |text, _| text.snapshot());
                            let offsets = local_query
                                .search_with_limit(&snapshot, None, left + 1)
                                .await;
                            found.limited |= offsets.len() > left;
                            let points = offsets
                                .into_iter()
                                .take(left)
                                .map(|range| {
                                    snapshot.offset_to_point(range.start)
                                        ..snapshot.offset_to_point(range.end)
                                })
                                .collect::<Vec<_>>();
                            left -= points.len();
                            if !points.is_empty() {
                                found.files.push((open.clone(), points));
                            }
                        } else {
                            if let Some(path) = path
                                && open_tabs.contains_key(&path)
                            {
                                matched_open.insert(path);
                            }
                            found.limited |= ranges.len() > left;
                            let points = buffer.read_with(cx, |text, _| {
                                let ranges = ranges.iter().take(left);
                                let points = ranges.map(|range| {
                                    range.start.to_point(text)..range.end.to_point(text)
                                });
                                points.collect::<Vec<_>>()
                            });
                            left -= points.len();
                            if !points.is_empty() {
                                found.files.push((buffer, points));
                            }
                        }
                    }
                    SearchResult::LimitReached => found.limited = true,
                    SearchResult::WaitingForScan | SearchResult::Searching => {}
                }
                if found.limited {
                    break;
                }
            }
            if !found.limited {
                for (path, open) in open_tabs {
                    if !path.starts_with(&root) || matched_open.contains(&path) {
                        continue;
                    }
                    // Buffers already in the root worktree were searched (or intentionally
                    // skipped, e.g. gitignored files) by `project.search`.
                    let in_root_worktree = open.read_with(cx, |buffer, cx| {
                        buffer
                            .file()
                            .is_some_and(|file| file.worktree_id(cx) == root_id)
                    });
                    if in_root_worktree {
                        continue;
                    }
                    let snapshot = open.read_with(cx, |text, _| text.snapshot());
                    let offsets = local_query
                        .search_with_limit(&snapshot, None, left + 1)
                        .await;
                    found.limited |= offsets.len() > left;
                    let points = offsets
                        .into_iter()
                        .take(left)
                        .map(|range| {
                            snapshot.offset_to_point(range.start)
                                ..snapshot.offset_to_point(range.end)
                        })
                        .collect::<Vec<_>>();
                    left -= points.len();
                    if !points.is_empty() {
                        found.files.push((open, points));
                    }
                    if found.limited {
                        break;
                    }
                }
            }
            Ok(found)
        })
    }

    fn show_results(
        &mut self,
        text: &str,
        found: Found,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(search) = self.search.project.as_mut() else {
            return;
        };
        search.searching = None;
        search.limited = found.limited;
        let confirmed = search.confirmed;
        let page = search.page.clone();
        let index = page.and_then(|page| self.tabs.position(&page));
        let files = found.files.into_iter();
        let files = files.map(|(buffer, ranges)| Listed {
            buffer,
            ranges,
            diff: None,
        });
        let kind = Page::Results {
            limited: found.limited,
        };
        self.fill_page(index, kind, files.collect(), window, cx);
        let page = self.tab().buffer.clone();
        if let Some(search) = self.search.project.as_mut() {
            search.page = Some(page);
        }
        self.set_search(text, Direction::Next, Case::Smart);
        self.first_match(window, cx);
        if confirmed {
            self.keep_results(text, window, cx);
        }
    }

    pub fn confirm_project_search(
        &mut self,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let invalid = build(text, Case::Smart).err();
        if text.is_empty() || invalid.is_some() {
            self.cancel_project_search(window, cx);
            if let Some(error) = invalid {
                self.notice = bad_pattern(&error);
            }
        } else if let Some(search) = self.search.project.as_mut() {
            search.confirmed = true;
            if search.searching.is_some() || search.limited {
                self.notice = "searching the project".into();
                self.preview_project_search(text.into(), window, cx);
            } else {
                self.keep_results(text, window, cx);
            }
        }
    }

    fn keep_results(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.notice.clear();
        if self.matches(cx).is_empty() {
            self.cancel_project_search(window, cx);
            self.notice = format!("not found in the project: {text}");
            return;
        }
        let Some(ProjectSearch {
            from,
            page: Some(page),
            ..
        }) = self.search.project.take()
        else {
            return;
        };
        if let Some(index) = self.tabs.position(&from) {
            self.tabs.activate(index);
            self.remember_position(cx);
            if self.tab().is_blank(cx) {
                self.tabs.remove(index);
            }
        }
        let results = self.tabs.iter().filter(|tab| {
            let overview = tab.overview.as_ref();
            tab.buffer != page
                && overview.is_some_and(|page| matches!(page.kind, Page::Results { .. }))
        });
        for old in results.map(|tab| tab.buffer.clone()).collect::<Vec<_>>() {
            self.remove_page(&old);
        }
        if let Some(index) = self.tabs.position(&page) {
            self.tabs.activate(index);
        }
        self.focus_active(window, cx);
        self.start_page(window, cx);
    }

    pub fn cancel_project_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.leave_results(window, cx);
        if let Some(search) = self.search.project.take() {
            self.search.query = search.query;
        }
    }

    fn leave_results(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(search) = self.search.project.as_mut() else {
            return;
        };
        search.searching = None;
        let from = search.from.clone();
        let Some(page) = search.page.take() else {
            return;
        };
        self.search.query = None;
        self.remove_page(&page);
        if let Some(index) = self.tabs.position(&from) {
            self.tabs.activate(index);
        }
        self.focus_active(window, cx);
    }

    fn remove_page(&mut self, page: &Entity<Buffer>) {
        if let Some(index) = self.tabs.position(page) {
            self.tabs.remove(index);
        }
        self.jumps.retain(|(buffer, _)| buffer != page);
    }
}
