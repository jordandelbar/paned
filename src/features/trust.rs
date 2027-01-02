use std::{
    collections::{BTreeSet, HashMap, HashSet},
    path::{Path, PathBuf},
};

use anyhow::{Context as _, Result};
use gpui::{App, AsyncApp, Context, Entity, Task};
use language::Buffer;
use project::{
    Project,
    project_settings::ProjectSettings,
    trusted_worktrees::{self, DbTrustedPaths, PathTrust, TrustedWorktrees},
};
use settings::Settings as _;

use super::{files::resolve, state};
use crate::app::Root;

const FILE: &str = "trusted.json";

fn update_stored(mutate: impl FnOnce(&mut BTreeSet<PathBuf>)) -> Result<()> {
    let path = state::path(FILE).context("no folder to save trusted projects in")?;
    let mut trusted = state::load(&path)?;
    mutate(&mut trusted);
    state::store(&path, &trusted)
}

/// Loads persisted trusted paths relevant to `target`.
///
/// Only ancestors of `target` are loaded into Zed's store so trusting an unrelated repository
/// does not auto-trust loose files (such as an unpacked tarball) outside that repository.
pub fn init(target: &Path, cx: &mut App) -> Option<String> {
    let mut notice = None;
    let paths = match state::path(FILE) {
        Some(path) => match state::load(&path) {
            Ok(paths) => paths,
            Err(error) => {
                notice = Some(format!("trusted projects ignored: {error:#}"));
                BTreeSet::new()
            }
        },
        None => BTreeSet::new(),
    };
    let relevant: Vec<PathBuf> = paths
        .into_iter()
        .filter(|trusted| target.starts_with(trusted))
        .collect();
    let mut db_trusted_paths: DbTrustedPaths = HashMap::default();
    if !relevant.is_empty() {
        db_trusted_paths.insert(None, relevant.into_iter().collect());
    }
    trusted_worktrees::init(db_trusted_paths, cx);
    notice
}

pub fn trust_for_session(path: &Path, project: &Entity<Project>, cx: &mut App) {
    let Some(trusted_worktrees) = TrustedWorktrees::try_get_global(cx) else {
        return;
    };
    let worktree_store = project.read(cx).worktree_store();
    let paths = HashSet::from_iter([PathTrust::AbsPath(path.to_path_buf())]);
    trusted_worktrees.update(cx, |store, cx| {
        store.trust(&worktree_store, paths, cx);
    });
}

pub fn sync_setting(cx: &mut App) {
    if ProjectSettings::get_global(cx).session.trust_all_worktrees
        && let Some(trusted_worktrees) = TrustedWorktrees::try_get_global(cx)
    {
        trusted_worktrees.update(cx, |store, cx| store.auto_trust_all(cx));
    }
}

/// Like `Project::open_local_buffer`, but opens any newly created worktree as visible so Zed
/// enforces trust checks instead of skipping them for an invisible worktree.
///
/// A symlink to a file in an open worktree opens that file, so that both have the same buffer. One
/// that leads out of the project is opened as it is, and stays a part of the project.
pub fn open_local_buffer(
    project: &Entity<Project>,
    path: PathBuf,
    cx: &mut App,
) -> Task<Result<Entity<Buffer>>> {
    let project = project.clone();
    let real = resolve(&path).ok();
    let real = real.filter(|real| project.read(cx).find_worktree(real, cx).is_some());
    let path = real.unwrap_or(path);
    let worktree = project.update(cx, |project, cx| {
        project.find_or_create_worktree(&path, true, cx)
    });
    cx.spawn(async move |cx| {
        let (worktree, relative_path) = worktree.await?;
        let open = |cx: &mut AsyncApp| {
            project.update(cx, |project, cx| {
                let id = worktree.read(cx).id();
                project.open_buffer((id, relative_path.clone()), cx)
            })
        };
        let opened = open(cx).await;
        if opened.is_ok() {
            return opened;
        }
        // Of files that open together during the first scan, Zed can say that one is missing just
        // before it gets the list that has it.
        let scanned = worktree.read_with(cx, |worktree, _| {
            worktree.as_local().map(|worktree| worktree.scan_complete())
        });
        if let Some(scanned) = scanned {
            scanned.await;
        }
        open(cx).await
    })
}

impl Root {
    pub fn is_restricted(&self, cx: &App) -> bool {
        TrustedWorktrees::has_restricted_worktrees(&self.project.read(cx).worktree_store(), cx)
    }

    /// Unlike `is_restricted`, this also knows about a project that nothing has asked about yet.
    pub fn trusts_project(&self, cx: &mut Context<Self>) -> bool {
        let project = self.project.read(cx);
        let worktree_store = project.worktree_store();
        let root = project.find_worktree(&self.search_root, cx);
        let id = root.map(|(worktree, _)| worktree.read(cx).id());
        let Some((id, trusted)) = id.zip(TrustedWorktrees::try_get_global(cx)) else {
            return false;
        };
        trusted.update(cx, |store, cx| store.can_trust(&worktree_store, id, cx))
    }

    pub fn trust_project(&mut self, cx: &mut Context<Self>) {
        let Some(trusted_worktrees) = TrustedWorktrees::try_get_global(cx) else {
            return;
        };
        let worktree_store = self.project.read(cx).worktree_store();
        let restricted = trusted_worktrees
            .read(cx)
            .restricted_worktrees(&worktree_store, cx);
        if !self.has_project_root {
            // Never persist a loose file's parent folder (e.g. `~` for `~/notes.txt`).
            let paths = restricted
                .into_iter()
                .map(|(id, _)| PathTrust::Worktree(id))
                .collect();
            trusted_worktrees.update(cx, |store, cx| {
                store.trust(&worktree_store, paths, cx);
            });
            self.notice = "trusted for this session (no project folder to save)".into();
            cx.notify();
            return;
        }
        let mut paths = HashSet::from_iter([PathTrust::AbsPath(self.search_root.clone())]);
        paths.extend(
            restricted
                .into_iter()
                .map(|(id, _)| PathTrust::Worktree(id)),
        );
        trusted_worktrees.update(cx, |store, cx| {
            store.trust(&worktree_store, paths, cx);
        });
        let root = self.search_root.clone();
        self.notice = match update_stored(|trusted| {
            trusted.insert(root);
        }) {
            Ok(()) => "project trusted".into(),
            Err(error) => format!("trusted for this session only: {error:#}"),
        };
        cx.notify();
    }

    pub fn untrust_project(&mut self, cx: &mut Context<Self>) {
        let root = self.search_root.clone();
        if let Some(trusted_worktrees) = TrustedWorktrees::try_get_global(cx) {
            let worktree_store = self.project.read(cx).worktree_store();
            let worktree_ids = worktree_store
                .read(cx)
                .worktrees()
                .map(|worktree| PathTrust::Worktree(worktree.read(cx).id()))
                .collect();
            trusted_worktrees.update(cx, |store, cx| {
                store.restrict(worktree_store.downgrade(), worktree_ids, cx);
            });
        }
        if !self.has_project_root {
            self.notice = "restricted (restart to stop running servers)".into();
            cx.notify();
            return;
        }
        self.notice = match update_stored(|trusted| {
            trusted.retain(|path| !root.starts_with(path));
        }) {
            Ok(()) => "project untrusted (restart to stop running servers)".into(),
            Err(error) => format!("could not update trusted projects: {error:#}"),
        };
        cx.notify();
    }
}
