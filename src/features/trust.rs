use std::{
    collections::{BTreeSet, HashMap, HashSet},
    io::Write as _,
    os::unix::fs::OpenOptionsExt as _,
    path::{Path, PathBuf},
};

use anyhow::{Context as _, Result};
use gpui::{App, Context, Entity, Task};
use language::Buffer;
use project::{
    Project,
    project_settings::ProjectSettings,
    trusted_worktrees::{self, DbTrustedPaths, PathTrust, TrustedWorktrees},
};
use settings::Settings as _;

use crate::app::Root;

fn file() -> Option<PathBuf> {
    let state = std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| Some(std::env::home_dir()?.join(".local/state")))?;
    Some(state.join("paned").join("trusted.json"))
}

fn load_from(path: &Path) -> Result<BTreeSet<PathBuf>> {
    match std::fs::read(path) {
        Ok(text) => {
            serde_json::from_slice(&text).with_context(|| format!("reading {}", path.display()))
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(BTreeSet::new()),
        Err(error) => Err(error).with_context(|| format!("reading {}", path.display())),
    }
}

fn store_to(path: &Path, trusted: &BTreeSet<PathBuf>) -> Result<()> {
    std::fs::create_dir_all(path.parent().unwrap_or(path))?;
    let half = path.with_extension(format!("{}.tmp", std::process::id()));
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&half)?;
    file.write_all(&serde_json::to_vec_pretty(trusted)?)?;
    std::fs::rename(&half, path)?;
    Ok(())
}

fn update_stored(mutate: impl FnOnce(&mut BTreeSet<PathBuf>)) -> Result<()> {
    let path = file().context("no folder to save trusted projects in")?;
    let mut trusted = load_from(&path)?;
    mutate(&mut trusted);
    store_to(&path, &trusted)
}

/// Loads persisted trusted paths relevant to `target`.
///
/// Only ancestors of `target` are loaded into Zed's store so trusting an unrelated repository
/// does not auto-trust loose files (such as an unpacked tarball) outside that repository.
pub fn init(target: &Path, cx: &mut App) -> Option<String> {
    let mut notice = None;
    let paths = match file() {
        Some(path) => match load_from(&path) {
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
pub fn open_local_buffer(
    project: &Entity<Project>,
    path: PathBuf,
    cx: &mut App,
) -> Task<Result<Entity<Buffer>>> {
    let project = project.clone();
    let worktree = project.update(cx, |project, cx| {
        project.find_or_create_worktree(&path, true, cx)
    });
    cx.spawn(async move |cx| {
        let (worktree, relative_path) = worktree.await?;
        let open = project.update(cx, |project, cx| {
            let id = worktree.read(cx).id();
            project.open_buffer((id, relative_path), cx)
        });
        open.await
    })
}

impl Root {
    pub fn is_restricted(&self, cx: &App) -> bool {
        TrustedWorktrees::has_restricted_worktrees(&self.project.read(cx).worktree_store(), cx)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_trusted_paths() {
        let dir = std::env::temp_dir().join(format!("paned-trust-test-{}", std::process::id()));
        let path = dir.join("trusted.json");
        let _ = std::fs::remove_dir_all(&dir);

        assert!(load_from(&path).unwrap().is_empty());

        let mut paths = BTreeSet::new();
        paths.insert(PathBuf::from("/tmp/project-a"));
        paths.insert(PathBuf::from("/tmp/project-b"));
        store_to(&path, &paths).unwrap();
        assert_eq!(load_from(&path).unwrap(), paths);

        std::fs::write(&path, "{ invalid").unwrap();
        assert!(load_from(&path).is_err());

        let _ = std::fs::remove_dir_all(&dir);
    }
}
