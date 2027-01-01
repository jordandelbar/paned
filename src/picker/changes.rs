use std::collections::BTreeMap;

use git::status::StageStatus;
use gpui::{App, Context};
use project::git_store::StatusEntry;
use theme::{ActiveTheme as _, StatusColors};

use super::{Kind, Match, Picker, Target};
use crate::{
    app::Root,
    features::navigation::path_of,
    render::popup::{self, Look},
};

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
        text.push((' ', plain));
        text.extend(count_lines(stat.added, stat.deleted, colors));
    }
    let staged = match status.staging() {
        StageStatus::Staged => ", staged",
        StageStatus::PartiallyStaged => ", partly staged",
        StageStatus::Unstaged => "",
    };
    text.extend(popup::text(staged, plain));
    text
}

fn count_lines(added: u32, deleted: u32, colors: &StatusColors) -> popup::Text {
    let mut text = popup::text(&format!("+{added}"), Look::colored(colors.created));
    text.push((' ', Look::default()));
    let deleted = format!("-{deleted}");
    text.extend(popup::text(&deleted, Look::colored(colors.deleted)));
    text
}

impl Root {
    pub fn pick_change(&mut self, cx: &mut Context<Self>) {
        self.picker = Some(Picker::new(Kind::Changes, Vec::new()));
        self.refresh_picker(cx);
    }

    pub fn refresh_changes_picker(&mut self, cx: &mut Context<Self>) {
        let picker = self.picker.as_ref();
        let Some(picker) = picker.filter(|picker| matches!(picker.kind, Kind::Changes)) else {
            return;
        };
        let selected = picker.matches.get(picker.selected);
        let selected = selected.map(|found| found.name.clone());
        self.refresh_picker(cx);
        // Other files can come and go above it.
        if let Some(picker) = self.picker.as_mut()
            && let Some(name) = selected
            && let Some(index) = picker.matches.iter().position(|found| found.name == name)
        {
            picker.selected = index;
        }
    }

    /// The files on the page that is shown, if that is one with changes.
    pub fn changes_on_page(&self, cx: &App) -> Option<Vec<Match>> {
        let overview = self.tab().page().filter(|page| page.kind.has_changes())?;
        let page = overview.page();
        let page = page.read(cx);
        let snapshot = page.snapshot(cx);
        let colors = cx.theme().status();
        let mut first = BTreeMap::new();
        for hunk in snapshot.diff_hunks() {
            let start = hunk.multi_buffer_range.start;
            first.entry(hunk.buffer_id).or_insert(start);
        }
        let files = overview.files().filter_map(|file| {
            // One with unsaved edits stays on the page, also without any change left.
            let top = page.location_for_path(file, cx)?;
            let (place, _) = snapshot.anchor_to_buffer_anchor(top)?;
            let id = place.buffer_id;
            let path = path_of(&page.buffer(id)?, cx)?;
            let shown = path.strip_prefix(&self.search_root).unwrap_or(&path);
            let at = Target::Change(first.get(&id).copied().unwrap_or(top));
            let found = Match::new(shown.display().to_string(), at);
            let diff = snapshot.diff_for_buffer_id(id);
            let (added, deleted) = diff.map_or((0, 0), |diff| diff.changed_row_counts());
            Some(found.with_details(count_lines(added, deleted, colors)))
        });
        Some(files.collect())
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
