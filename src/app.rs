pub mod command;
mod commands;
mod input;
mod keys;
pub mod mouse;
pub mod prompt;
pub mod shortcuts;
pub mod start;
pub mod tabs;

use std::{path::PathBuf, process::Command};

use crossterm::event::Event;
use gpui::{Context, Entity, Subscription, Task, Window};
use project::Project;

use crate::{
    features::{
        changes::Changes, comments::Comments, diff_view::DiffInput, follow::Follow, hints::Hints,
        navigation::Jump, search::Search, session::Session,
    },
    picker::Picker,
    render::PopupArea,
    zed::extensions::Extensions,
};
use mouse::Mouse;
use prompt::Prompt;
use tabs::Tabs;

/// gpui's no-op text system advances every glyph by 0.6em, so a 10px font gives a 6x10 cell.
pub const CELL_WIDTH: f32 = 6.;
const CELL_HEIGHT: f32 = 10.;

pub enum Message {
    Terminal(Event),
    Appearance(gpui::WindowAppearance),
    ShowDiff(DiffInput),
    Reply {
        id: String,
        text: String,
        result: std::sync::mpsc::Sender<bool>,
    },
    TerminalClosed,
    Redraw,
}

pub struct Root {
    pub project: Entity<Project>,
    pub tabs: Tabs,
    pub search_root: PathBuf,
    pub has_project_root: bool,
    pub picker: Option<Picker>,
    pub changes: Changes,
    pub diff_generation: u64,
    pub follow: Option<Follow>,
    pub mouse: Mouse,
    pub comments: Comments,
    pub jumps: Vec<Jump>,
    pub prompt: Option<Prompt>,
    pub search: Search,
    pub extensions: Option<Extensions>,
    pub notice: String,
    /// Waits for the terminal, to show a file in it.
    pub viewer: Option<Command>,
    pub explain: bool,
    pub popup: PopupArea,
    pub hints: Hints,
    pub session: Session,
    window: gpui::AnyWindowHandle,
    _subscriptions: Vec<Subscription>,
}

impl Root {
    /// A window that is gone by then needs nothing any more.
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
        self.stop_follow(cx);
        cx.notify();
    }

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
