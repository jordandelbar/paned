use std::ops::Range;

use buffer_diff::DiffHunkStatus;
use editor::{
    Anchor, Direction, SelectionEffects, ToPoint as _, actions::ExpandAllDiffHunks,
    scroll::Autoscroll,
};
use gpui::{App, Context, Entity, Window};
use language::{Buffer, Point, ToPoint as _};
use multi_buffer::{MultiBuffer, MultiBufferDiffHunk, MultiBufferRow, MultiBufferSnapshot};

use crate::app::Root;

#[derive(Default)]
pub struct Changes {
    review: Option<Entity<Buffer>>,
    opened: Option<(Entity<MultiBuffer>, Range<Anchor>)>,
}

impl Changes {
    pub fn stop_review(&mut self) {
        self.review = None;
    }

    /// From here on it is up to whoever opened or closed it.
    pub fn forget_opened(&mut self) {
        self.opened = None;
    }

    pub fn close(&mut self, cx: &mut App) {
        if let Some((buffer, range)) = self.opened.take() {
            buffer.update(cx, |buffer, cx| {
                if buffer.single_hunk_is_expanded(range.clone(), cx) {
                    buffer.toggle_single_diff_hunk(range, cx);
                }
            });
        }
    }
}

/// The old lines come first when they are shown, but only the new ones can be edited.
fn first_new_row(snapshot: &MultiBufferSnapshot, hunk: &MultiBufferDiffHunk) -> Option<u32> {
    let rows = hunk.row_range.start.0..hunk.row_range.end.0;
    let mut lines = snapshot.row_infos(hunk.row_range.start).zip(rows);
    let is_new = |status: Option<DiffHunkStatus>| !status.is_some_and(|s| s.is_deleted());
    let (_, row) = lines.find(|(info, _)| is_new(info.diff_status))?;
    Some(row)
}

impl Root {
    pub fn review(&mut self, buffer: Entity<Buffer>, window: &mut Window, cx: &mut Context<Self>) {
        self.changes.review = Some(buffer);
        self.show_review(window, cx);
    }

    /// Diffs load after their file does, so this runs again whenever the editor changes.
    pub fn show_review(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let tab = self.tab();
        let Some(buffer) = tab
            .buffer()
            .filter(|buffer| self.changes.review.as_ref() == Some(buffer))
        else {
            return;
        };
        let snapshot = tab.editor.read(cx).buffer().read(cx).snapshot(cx);
        let Some(hunk) = snapshot.diff_hunks().next() else {
            return;
        };
        let start = hunk.buffer_range.start.to_point(buffer.read(cx));
        let editor = tab.editor.clone();
        self.changes.review = None;
        editor.update(cx, |editor, cx| {
            editor.expand_all_diff_hunks(&ExpandAllDiffHunks, window, cx);
            editor.go_to_singleton_buffer_point(start, window, cx);
        });
    }

    pub fn go_to_change_at(&mut self, at: Anchor, window: &mut Window, cx: &mut Context<Self>) {
        self.tab().editor.clone().update(cx, |editor, cx| {
            let snapshot = editor.buffer().read(cx).snapshot(cx);
            let mut hunks = snapshot.diff_hunks();
            let hunk = hunks.find(|hunk| hunk.multi_buffer_range.start == at);
            let row = hunk.and_then(|hunk| first_new_row(&snapshot, &hunk));
            let start = row.map_or_else(|| at.to_point(&snapshot), |row| Point::new(row, 0));
            let effects = SelectionEffects::scroll(Autoscroll::center());
            editor.change_selections(effects, window, cx, |selections| {
                selections.select_ranges([start..start])
            });
        });
    }

    pub fn go_to_change(&mut self, to: Direction, window: &mut Window, cx: &mut Context<Self>) {
        self.changes.close(cx);
        let editor = self.tab().editor.clone();
        self.changes.opened = editor.update(cx, |editor, cx| {
            let snapshot = editor.snapshot(window, cx);
            let text = snapshot.buffer_snapshot();
            let head = editor.selections.newest::<Point>(&snapshot).head();
            let inside = text
                .diff_hunks()
                .find(|hunk| (hunk.row_range.start.0..hunk.row_range.end.0).contains(&head.row));
            let from = match inside {
                Some(hunk) if to == Direction::Prev => Point::new(hunk.row_range.start.0, 0),
                _ => head,
            };
            editor.go_to_hunk_before_or_after_position(&snapshot, from, to, true, window, cx);
            let at = editor.selections.newest::<Point>(&snapshot);
            let row = MultiBufferRow(at.head().row);
            let buffer = editor.buffer().clone();
            let snapshot = buffer.read(cx).snapshot(cx);
            let hunk = snapshot
                .diff_hunks()
                .find(|hunk| hunk.row_range.start == row)?;
            let new = first_new_row(&snapshot, &hunk);
            if let Some(new) = new.filter(|new| *new != row.0) {
                let start = Point::new(new, 0);
                let effects = SelectionEffects::scroll(Autoscroll::center());
                editor.change_selections(effects, window, cx, |selections| {
                    selections.select_ranges([start..start])
                });
            }
            let range = hunk.multi_buffer_range;
            buffer.update(cx, |buffer, cx| {
                // One that is open already stays open afterwards.
                (!buffer.single_hunk_is_expanded(range.clone(), cx)).then(|| {
                    buffer.toggle_single_diff_hunk(range.clone(), cx);
                })
            })?;
            Some((buffer, range))
        });
    }
}
