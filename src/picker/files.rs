use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use gpui::{Context, TaskExt as _};
use project::{Candidates, PathMatchCandidateSet};

use super::{Kind, LIMIT, Match, Picker, Target};
use crate::app::Root;

impl Root {
    pub fn open_picker(&mut self, cx: &mut Context<Self>) {
        self.picker = Some(Picker::new(Kind::Files, Vec::new()));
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

    pub fn find_files(&mut self, cx: &mut Context<Self>) {
        let Some(picker) = self.picker.as_mut() else {
            return;
        };
        cx.notify();
        let all_worktrees = self
            .project
            .read(cx)
            .visible_worktrees(cx)
            .map(|worktree| {
                let worktree = worktree.read(cx);
                (worktree.is_single_file(), worktree.snapshot())
            })
            .collect::<Vec<_>>();
        // When a directory worktree is open, skip single-file worktrees (e.g. files opened
        // outside the project or the initial loose file) so they do not pollute or duplicate `space f`.
        let has_directory = all_worktrees.iter().any(|(single, _)| !*single);
        let worktrees = all_worktrees
            .into_iter()
            .filter(|(single, _)| !has_directory || !*single)
            .map(|(_, snapshot)| snapshot)
            .collect::<Vec<_>>();

        picker.cancel.store(true, Ordering::Release);
        if picker.query.trim().is_empty() {
            picker.search = None;
            let files = worktrees.iter().flat_map(|worktree| {
                worktree.files(false, 0).map(|entry| {
                    let target = Target::File(worktree.absolutize(&entry.path));
                    Match::new(entry.path.as_unix_str().to_string(), target)
                })
            });
            picker.show(files.take(LIMIT).collect());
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
                    let target = Target::File(worktree.absolutize(&found.path));
                    Some(Match {
                        positions: found.positions,
                        ..Match::new(found.path.as_unix_str().to_string(), target)
                    })
                })
                .collect::<Vec<_>>();
            this.update(cx, |this, cx| this.found(matches, cx)).ok();
        }));
    }
}
