use std::{
    collections::{HashMap, HashSet},
    ops::Range,
    time::Duration,
};

use anyhow::Result;
use editor::Direction;
use gpui::{AsyncApp, Context, Entity, Task, Window};
use language::{Buffer, Point, ToPoint as _};
use project::{
    WorktreeId,
    search::{SearchQuery, SearchResult},
};

use crate::app::{
    Root,
    prompt::{Prompt, PromptKind},
    tabs::{Tab, TabId},
};

use super::{
    files::FileIdentity,
    navigation::path_of,
    overview::{Listed, Overview, Page},
    search::{Pattern, Query, bad_pattern},
    trust,
};

/// Every file with a match is loaded, which for 10,000 of them can take gigabytes.
const TYPING_LIMIT: usize = 1000;
/// As in Zed. Only searched for once, after Enter.
const LIMIT: usize = 10_000;
/// Keys typed faster than this share one search.
const PAUSE: Duration = Duration::from_millis(60);

/// Lasts until its results are kept with Enter, or thrown away.
pub struct ProjectSearch {
    from: TabId,
    query: Option<Query>,
    page: Option<TabId>,
    searching: Option<Task<()>>,
    confirmed: bool,
    limited: bool,
}

struct Found {
    files: Vec<(Entity<Buffer>, Vec<Range<Point>>)>,
    left: usize,
    limited: bool,
}

impl Found {
    fn new(limit: usize) -> Self {
        Self {
            files: Vec::new(),
            left: limit,
            limited: false,
        }
    }

    fn add(
        &mut self,
        buffer: &Entity<Buffer>,
        matches: impl ExactSizeIterator<Item = Range<Point>>,
    ) {
        self.limited |= matches.len() > self.left;
        let matches = matches.take(self.left).collect::<Vec<_>>();
        self.left -= matches.len();
        if !matches.is_empty() {
            self.files.push((buffer.clone(), matches));
        }
    }

    async fn search(&mut self, query: &SearchQuery, buffer: &Entity<Buffer>, cx: &AsyncApp) {
        let text = buffer.read_with(cx, |buffer, _| buffer.snapshot());
        let matches = query.search_with_limit(&text, None, self.left + 1).await;
        let point = |at| text.offset_to_point(at);
        let matches = matches.into_iter();
        self.add(buffer, matches.map(|at| point(at.start)..point(at.end)));
    }
}

fn is_in(worktree: WorktreeId, buffer: &Entity<Buffer>, cx: &AsyncApp) -> bool {
    buffer.read_with(cx, |buffer, cx| {
        let file = buffer.file();
        file.is_some_and(|file| file.worktree_id(cx) == worktree)
    })
}

impl Root {
    pub fn start_project_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.cancel_project_search(window, cx);
        self.search.project = Some(ProjectSearch {
            from: self.tab().id(),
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
        let query = Pattern::smart(&*text).query();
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
            .filter_map(|tab| Some((tab.path()?.identity().clone(), tab.buffer()?.clone())))
            .collect::<HashMap<FileIdentity, Entity<Buffer>>>();
        cx.spawn(async move |_, cx| {
            cx.background_executor().timer(PAUSE).await;
            let index = project.update(cx, |project, cx| {
                project.find_or_create_worktree(root.clone(), true, cx)
            });
            let (root_worktree, _) = index.await?;
            let root_id = root_worktree.read_with(cx, |worktree, _| worktree.id());
            let local_query = query.clone();
            let results = project.update(cx, |project, cx| project.search(query, cx));
            let mut found = Found::new(limit);
            let mut seen = HashSet::new();
            while !found.limited
                && let Ok(result) = results.rx.recv().await
            {
                match result {
                    SearchResult::Buffer { buffer, ranges } => {
                        if !is_in(root_id, &buffer, cx) {
                            continue;
                        }
                        let path = cx.update(|cx| path_of(&buffer, cx));
                        let file = path.as_deref().map(FileIdentity::of);
                        if let Some(file) = &file
                            && !seen.insert(file.clone())
                        {
                            continue;
                        }
                        let mut open = file.as_ref().and_then(|file| open_tabs.get(file)).cloned();
                        if open.is_none()
                            && let Some((path, file)) = path.zip(file)
                            && !file.is_at(&path)
                        {
                            let real = cx.update(|cx| trust::open_local_buffer(&project, path, cx));
                            open = real.await.ok();
                        }
                        match open.filter(|open| *open != buffer) {
                            Some(open) => found.search(&local_query, &open, cx).await,
                            None => buffer.read_with(cx, |text, _| {
                                let point = |at: &language::Anchor| at.to_point(text);
                                let ranges = ranges.iter();
                                found.add(
                                    &buffer,
                                    ranges.map(|at| point(&at.start)..point(&at.end)),
                                );
                            }),
                        }
                    }
                    SearchResult::LimitReached => found.limited = true,
                    SearchResult::WaitingForScan | SearchResult::Searching => {}
                }
            }
            for (file, open) in open_tabs {
                if found.limited {
                    break;
                }
                if file.is_inside(&root) && !seen.contains(&file) && !is_in(root_id, &open, cx) {
                    found.search(&local_query, &open, cx).await;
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
        let page = search.page;
        let files = found.files.into_iter();
        let files = files.map(|(buffer, ranges)| Listed {
            buffer,
            ranges,
            diff: None,
        });
        let kind = Page::Results {
            limited: found.limited,
        };
        self.fill_page(page, kind, files.collect(), window, cx);
        let page = self.tab().id();
        if let Some(search) = self.search.project.as_mut() {
            search.page = Some(page);
        }
        self.set_search(Pattern::smart(text), Direction::Next);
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
        let invalid = Pattern::smart(text).query().err();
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
        self.tabs.activate(from);
        self.remember_position(cx);
        self.tabs.activate(page);
        if self.tabs.get(from).is_some_and(|tab| tab.is_blank(cx)) {
            self.tabs.remove(from);
        }
        let old = |tab: &Tab| {
            let is_results = |page: &Overview| matches!(page.kind, Page::Results { .. });
            tab.id() != page && tab.page().is_some_and(is_results)
        };
        let old = self.tabs.iter().filter(|tab| old(tab)).map(Tab::id);
        for old in old.collect::<Vec<_>>() {
            self.remove_page(old);
        }
        self.focus_active(window, cx);
        self.start_page(page, window, cx);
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
        let from = search.from;
        let Some(page) = search.page.take() else {
            return;
        };
        self.search.query = None;
        self.tabs.activate(from);
        self.remove_page(page);
        self.focus_active(window, cx);
    }

    fn remove_page(&mut self, page: TabId) {
        if let Some(tab) = self.tabs.get(page) {
            self.jumps.retain(|jump| !jump.is_to(tab));
        }
        self.tabs.remove(page);
    }
}
