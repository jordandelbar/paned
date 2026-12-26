//! Files with uncommitted changes.

use git::status::StageStatus;
use gpui::{App, Context};
use project::git_store::StatusEntry;
use theme::{ActiveTheme as _, StatusColors};

use super::{Kind, Match, Picker, Target};
use crate::{
    app::Root,
    render::popup::{self, Look},
};

/// For example `modified +3 -1, staged`.
fn describe(entry: &StatusEntry, colors: &StatusColors) -> popup::Text {
    let status = entry.status;
    let plain = Look::default();
    let kind = if status.is_conflicted() {
        "conflict"
    } else if status.is_untracked() {
        "untracked"
    } else if status.is_deleted() {
        "deleted"
    } else if status.is_created() {
        "added"
    } else {
        "modified"
    };
    let mut text = popup::text(kind, plain);
    if let Some(stat) = &entry.diff_stat {
        let (added, deleted) = (format!("+{}", stat.added), format!("-{}", stat.deleted));
        text.push((' ', plain));
        text.extend(popup::text(&added, Look::colored(colors.created)));
        text.push((' ', plain));
        text.extend(popup::text(&deleted, Look::colored(colors.deleted)));
    }
    let staged = match status.staging() {
        StageStatus::Staged => ", staged",
        StageStatus::PartiallyStaged => ", partly staged",
        StageStatus::Unstaged => "",
    };
    text.extend(popup::text(staged, plain));
    text
}

impl Root {
    pub fn pick_change(&mut self, cx: &mut Context<Self>) {
        self.picker = Some(Picker::new(Kind::Changes, Vec::new()));
        self.refresh_picker(cx);
    }

    pub fn changed_files(&self, cx: &App) -> Vec<Match> {
        let store = self.project.read(cx).git_store().read(cx);
        let colors = cx.theme().status();
        let mut files = store
            .repositories()
            .values()
            .flat_map(|repository| {
                let repository = repository.read(cx);
                repository.cached_status().filter_map(|entry| {
                    entry.status.has_changes().then(|| {
                        let path = repository.repo_path_to_abs_path(&entry.repo_path);
                        let shown = path.strip_prefix(&self.search_root).unwrap_or(&path);
                        let found =
                            Match::new(shown.display().to_string(), Target::File(path.clone()));
                        (path, found.with_details(describe(&entry, colors)))
                    })
                })
            })
            .collect::<Vec<_>>();
        files.sort_by(|(a, _), (b, _)| a.cmp(b));
        files.into_iter().map(|(_, found)| found).collect()
    }
}
