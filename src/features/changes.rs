//! Shows changes since the last commit, with their old lines.

use std::ops::Range;

use editor::{Anchor, Direction, actions::ExpandAllDiffHunks};
use gpui::{Context, Entity, Window};
use language::{Buffer, Point, ToPoint as _};
use multi_buffer::{MultiBuffer, MultiBufferRow};

use crate::app::Root;

#[derive(Default)]
pub struct Changes {
    /// A file opened from the list of changes, whose hunks have not been shown yet.
    review: Option<Entity<Buffer>>,
    /// The change whose old lines were shown by going to it.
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
}

impl Root {
    /// Goes to the file's first hunk and expands all of them.
    pub fn review(&mut self, buffer: Entity<Buffer>, window: &mut Window, cx: &mut Context<Self>) {
        self.changes.review = Some(buffer);
        self.show_review(window, cx);
    }

    /// Diffs load after their file does, so this runs again whenever the editor changes.
    pub fn show_review(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let tab = self.tab();
        if self.changes.review.as_ref() != Some(&tab.buffer) {
            return;
        }
        let snapshot = tab.editor.read(cx).buffer().read(cx).snapshot(cx);
        let Some(hunk) = snapshot.diff_hunks().next() else {
            return;
        };
        let start = hunk.buffer_range.start.to_point(tab.buffer.read(cx));
        let editor = tab.editor.clone();
        self.changes.review = None;
        editor.update(cx, |editor, cx| {
            editor.expand_all_diff_hunks(&ExpandAllDiffHunks, window, cx);
            editor.go_to_singleton_buffer_point(start, window, cx);
        });
    }

    /// Goes to the next or previous change and shows its old lines, until the next one is shown.
    pub fn go_to_change(&mut self, to: Direction, window: &mut Window, cx: &mut Context<Self>) {
        self.close_change(cx);
        let editor = self.tab().editor.clone();
        self.changes.opened = editor.update(cx, |editor, cx| {
            let snapshot = editor.snapshot(window, cx);
            let from = editor
                .selections
                .newest::<Point>(&snapshot.display_snapshot);
            editor.go_to_hunk_before_or_after_position(
                &snapshot,
                from.head(),
                to,
                true,
                window,
                cx,
            );
            let at = editor
                .selections
                .newest::<Point>(&snapshot.display_snapshot);
            let row = MultiBufferRow(at.head().row);
            let buffer = editor.buffer().clone();
            let snapshot = buffer.read(cx).snapshot(cx);
            let hunk = snapshot
                .diff_hunks()
                .find(|hunk| hunk.row_range.start == row)?;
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

    pub fn close_change(&mut self, cx: &mut Context<Self>) {
        if let Some((buffer, range)) = self.changes.opened.take() {
            buffer.update(cx, |buffer, cx| {
                if buffer.single_hunk_is_expanded(range.clone(), cx) {
                    buffer.toggle_single_diff_hunk(range, cx);
                }
            });
        }
    }
}
