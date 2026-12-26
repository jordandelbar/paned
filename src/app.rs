//! The state of the whole program. Each feature keeps its own part of it.

mod commands;
mod input;
mod keys;
pub mod mouse;
pub mod prompt;
pub mod start;
pub mod tabs;

use std::path::PathBuf;

use crossterm::event::Event;
use gpui::{Context, Entity, Subscription, Task, Window};
use language::Buffer;
use project::Project;

use crate::{
    features::{
        changes::Changes, comments::Comment, follow::Follow, hints::Hints, search::Search,
        session::Session,
    },
    picker::Picker,
    render::PopupArea,
    zed::extensions::Extensions,
};
use mouse::Mouse;
use prompt::Prompt;
use tabs::Tabs;

/// gpui's no-op text system advances every glyph by 0.6em, so a 10px font gives a 6x10 cell.
const CELL_WIDTH: f32 = 6.;
const CELL_HEIGHT: f32 = 10.;

pub enum Message {
    Terminal(Event),
    TerminalClosed,
    Redraw,
}

pub struct Root {
    pub project: Entity<Project>,
    pub tabs: Tabs,
    /// The directory the file picker searches.
    pub search_root: PathBuf,
    pub picker: Option<Picker>,
    pub changes: Changes,
    /// Set while following changes on disk.
    pub follow: Option<Follow>,
    pub mouse: Mouse,
    /// Written for the agent, and not sent yet.
    pub comments: Vec<Comment>,
    /// Positions to return to with ctrl-o.
    pub jumps: Vec<(Entity<Buffer>, language::Anchor)>,
    pub prompt: Option<Prompt>,
    pub search: Search,
    pub extensions: Option<Extensions>,
    pub notice: String,
    /// Shows the errors on the cursor's line in full, until the next key.
    pub explain: bool,
    pub popup: PopupArea,
    pub hints: Hints,
    pub session: Session,
    window: gpui::AnyWindowHandle,
    _subscriptions: Vec<Subscription>,
}

impl Root {
    /// Runs `then` once `task` is done. A window that is gone by then needs nothing any more.
    pub fn after<T: 'static>(
        &self,
        task: impl Future<Output = T> + 'static,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, T, &mut Window, &mut Context<Self>) + 'static,
    ) -> Task<()> {
        let window = self.window;
        cx.spawn(async move |this, cx| {
            let result = task.await;
            window
                .update(cx, |_, window, cx| {
                    this.update(cx, |this, cx| then(this, result, window, cx))
                })
                .ok();
        })
    }

    /// Someone has started using the file: never move the cursor for them any more.
    fn interrupt(&mut self, cx: &mut Context<Self>) {
        self.notice.clear();
        self.explain = false;
        self.popup = Default::default();
        self.changes.stop_review();
        self.stop_follow();
        cx.notify();
    }

    /// Whether there is a box that does not fit.
    fn scroll_popup(&mut self, lines: isize, cx: &mut Context<Self>) -> bool {
        let popup = &mut self.popup;
        popup.scrolled = popup
            .scrolled
            .saturating_add_signed(lines)
            .min(popup.hidden);
        cx.notify();
        popup.hidden > 0
    }
}
