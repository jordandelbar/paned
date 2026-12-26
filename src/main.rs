//! Zed's real `Editor` and `vim` crates, running in a headless gpui window and drawn to a terminal.

mod clipboard;
mod comments;
mod config;
mod extensions;
mod follow;
mod hints;
mod lsp;
mod mouse;
mod picker;
mod popup;
mod render;
mod search;
mod session;
mod substitute;

use std::{
    io::{self, Write as _},
    path::{Path, PathBuf},
    sync::Arc,
};

use anyhow::{Context as _, Result, bail};
use client::{Client, UserStore};
use crossterm::{
    cursor::{SetCursorStyle, Show},
    event::{
        self, DisableBracketedPaste, EnableBracketedPaste, Event, KeyCode, KeyEventKind,
        KeyModifiers,
    },
    execute,
    style::Print,
    terminal,
};
use editor::{
    Direction, Editor,
    actions::{
        ConfirmCodeAction, ExpandAllDiffHunks, FindAllReferences, GoToDeclaration, GoToDefinition,
        GoToDiagnostic, GoToHunk, GoToImplementation, GoToPreviousDiagnostic, GoToPreviousHunk,
        GoToTypeDefinition, Rename, ToggleAllDiffHunks, ToggleSelectedDiffHunks,
    },
};
use futures::{StreamExt as _, channel::mpsc};
use gpui::{
    App, AppContext as _, AsyncApp, Bounds, Context, Entity, InteractiveElement as _, IntoElement,
    Keystroke, Modifiers, ParentElement as _, Render, Styled as _, Subscription, Task,
    TaskExt as _, Window, WindowBounds, WindowHandle, WindowOptions, div, px, size,
};
use language::{Buffer, BufferEvent, LanguageRegistry};
use managed_resources::{
    ManagedResourceStore, ResourceCommand, ResourcePermission, ResourcePermissionRequest,
};
use multi_buffer::{MultiBuffer, MultiBufferRow};
use project::{LocalProjectFlags, Project};
use settings::{KeybindSource, KeymapFile};
use theme::ActiveTheme as _;
use workspace::{
    ActivateNextItem, ActivatePreviousItem, CloseActiveItem, DeploySearch, ToggleFileFinder,
    item::{Item as _, SaveOptions},
};

use lsp::Goto;

/// gpui's no-op text system advances every glyph by 0.6em, so a 10px font gives a 6x10 cell.
const CELL_WIDTH: f32 = 6.;
const CELL_HEIGHT: f32 = 10.;

const USAGE: &str = "usage: zedlib [file | directory]

  Settings, theme, key bindings and vim or helix mode come from Zed's own config, but the keys
  below stay as they are. Pause after space, g, ] or [ to see what can come next.

  Without a file, the files, cursors and unsent comments from last time in this project come back.

  space f, ctrl-p             find a file (normal mode, anywhere)
  space b, g n, g p           pick a buffer, next, previous (shift-l and shift-h too)
  :bc :bc!                    close the buffer, discarding changes
  :w :wa :q :q! :wq :<line>   save, save all, quit, go to line
  g d, g r, ctrl-o            definition, references, back
  space k, space r, space a   docs, rename, code actions (helix mode)
  space d                     the full error or warning on this line, or else the next one
  ] d, [ d                    next and previous error or warning, in full
  space s, space S            list the functions, types and so on in the file, or in the project
  space e                     list the project's errors and warnings
  / ? n N                     search with a regex, smart case (esc clears the highlights)
  *                           search for the word (vim) or the selection (helix)
  space /                     search the whole project (also g / in vim)
  :s/old/new/g                replace on the selected lines (:%s in the file, :2,5s on lines 2 to 5)
  ctrl-d, ctrl-u              scroll a box with docs or errors that does not fit
  ctrl-s                      save (vim insert mode keeps Zed's own binding)
  space m                     comment on the selected lines for the agent (empty removes it)
  space M                     send the comments to the agent in this herdr tab or space
  mouse                       click, drag, double-click, wheel; also in pickers and the buffer line

  Changes since the last commit             helix        vim
  list the changed files                    space g      space g
  follow changes on disk, any key stops     space F      space F
  clear the highlight on followed text,
  or hide the change shown by ] g           esc          esc
  show or hide every change in the file     space D      space D
  show or hide the change at the cursor     g o          d o
  next / previous change, shown in full     ] g / [ g    ] c / [ c
  stage or unstage it (saves the file)      g O          d O
  put the original text back                g R          d p";

gpui::actions!(
    zedlib,
    [
        /// Picks one of the open buffers.
        PickBuffer,
        /// Picks one of the files with uncommitted changes.
        PickChange,
        /// Picks one of the project's errors and warnings.
        PickProblem,
        /// Picks one of the active file's functions, types and so on.
        PickSymbol,
        /// Picks one of the whole project's functions, types and so on.
        PickProjectSymbol,
        /// Shows the errors and warnings on the cursor's line in full, or goes to the next ones.
        ShowProblem,
        /// Writes a comment for the agent on the selected lines.
        Comment,
        /// Sends the comments to the agent in the same herdr tab or space.
        SendComments,
        /// Shows changes on disk as they happen, until a key is pressed.
        Follow
    ]
);

pub enum Message {
    Terminal(Event),
    TerminalClosed,
    Redraw,
}

/// An open file. Tabs stay open so that undo history and unsaved changes survive switching.
pub struct Tab {
    pub editor: Entity<Editor>,
    buffer: Entity<Buffer>,
    /// `None` for the empty buffer shown before a file is picked.
    pub path: Option<PathBuf>,
    /// The version after the last reload, while following.
    seen: clock::Global,
    /// `fresh` has not been shown yet.
    news: bool,
    /// What the last followed change added, highlighted until escape or the next change.
    fresh: Vec<std::ops::Range<language::Anchor>>,
    _subscriptions: [Subscription; 2],
}

pub struct Root {
    project: Entity<Project>,
    /// Never empty, and `active` is always in bounds.
    tabs: Vec<Tab>,
    active: usize,
    /// The directory the file picker searches.
    search_root: PathBuf,
    pub picker: Option<picker::Picker>,
    /// A file opened from the list of changes, whose hunks have not been shown yet.
    review: Option<Entity<Buffer>>,
    /// The change whose old lines were shown by going to it.
    open_change: Option<(Entity<MultiBuffer>, std::ops::Range<editor::Anchor>)>,
    /// Set while following changes on disk.
    pub follow: Option<follow::Follow>,
    mouse: mouse::Mouse,
    /// Written for the agent, and not sent yet.
    comments: Vec<comments::Comment>,
    /// Positions to return to with ctrl-o.
    jumps: Vec<(Entity<Buffer>, language::Anchor)>,
    /// The prompt's kind (`:`, `/`, `?`, `r` for rename, `p` for project search, or `c` for a comment) and the text typed after it.
    pub prompt: Option<(char, String)>,
    pub search: Option<search::Search>,
    /// The selections and search from before `/` or `?`, restored by escape.
    origin: Option<search::Origin>,
    extensions: Option<extensions::Extensions>,
    pub notice: String,
    /// Shows the errors on the cursor's line in full, until the next key.
    pub explain: bool,
    popup: render::PopupArea,
    /// Lists the keys that can come next.
    show_hints: bool,
    hint_timer: Option<Task<()>>,
    /// As last saved.
    session: session::Session,
    /// Started on a folder instead of a file.
    whole_session: bool,
    restoring: bool,
    window: gpui::AnyWindowHandle,
    _subscriptions: Vec<Subscription>,
}

impl Render for Root {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .key_context("Workspace")
            .on_action(cx.listener(|this, _: &workspace::Save, window, cx| {
                this.save(false, false, false, window, cx)
            }))
            .on_action(cx.listener(|this, _: &ToggleFileFinder, _, cx| this.open_picker(cx)))
            // Captured before the editor sees them: its own handlers need a workspace.
            .capture_action(cx.listener(|this, _: &GoToDefinition, _, cx| {
                cx.stop_propagation();
                this.go_to(Goto::Definition, cx);
            }))
            .capture_action(cx.listener(|this, _: &GoToDeclaration, _, cx| {
                cx.stop_propagation();
                this.go_to(Goto::Declaration, cx);
            }))
            .capture_action(cx.listener(|this, _: &GoToTypeDefinition, _, cx| {
                cx.stop_propagation();
                this.go_to(Goto::TypeDefinition, cx);
            }))
            .capture_action(cx.listener(|this, _: &GoToImplementation, _, cx| {
                cx.stop_propagation();
                this.go_to(Goto::Implementation, cx);
            }))
            .capture_action(cx.listener(|this, _: &FindAllReferences, _, cx| {
                cx.stop_propagation();
                this.go_to(Goto::References, cx);
            }))
            .capture_action(cx.listener(|this, _: &Rename, _, cx| {
                cx.stop_propagation();
                this.start_rename(cx);
            }))
            .capture_action(cx.listener(|this, action: &ConfirmCodeAction, _, cx| {
                cx.stop_propagation();
                this.confirm_code_action(action.item_ix, cx);
            }))
            .capture_action(cx.listener(|this, _: &GoToHunk, window, cx| {
                cx.stop_propagation();
                this.go_to_change(Direction::Next, window, cx);
            }))
            .capture_action(cx.listener(|this, _: &GoToPreviousHunk, window, cx| {
                cx.stop_propagation();
                this.go_to_change(Direction::Prev, window, cx);
            }))
            // From here on it is up to whoever pressed the key.
            .capture_action(cx.listener(|this, _: &ToggleSelectedDiffHunks, _, _| {
                this.open_change = None;
            }))
            // It hides all changes if one is open, which must be one that someone opened.
            .capture_action(cx.listener(|this, _: &ToggleAllDiffHunks, _, cx| {
                this.close_change(cx);
            }))
            // Zed's own skip warnings about unused code, and stop at hints.
            .capture_action(cx.listener(|this, _: &GoToDiagnostic, window, cx| {
                cx.stop_propagation();
                this.next_problem(true, window, cx);
            }))
            .capture_action(cx.listener(|this, _: &GoToPreviousDiagnostic, window, cx| {
                cx.stop_propagation();
                this.next_problem(false, window, cx);
            }))
            .on_action(cx.listener(|this, _: &ShowProblem, window, cx| {
                this.show_problem(window, cx);
            }))
            .on_action(cx.listener(|this, _: &PickSymbol, _, cx| this.pick_symbol(cx)))
            .on_action(cx.listener(|this, _: &PickProjectSymbol, _, cx| {
                this.pick_project_symbol(cx);
            }))
            .on_action(cx.listener(|this, _: &CloseActiveItem, window, cx| {
                this.close_buffer(false, window, cx);
            }))
            .on_action(cx.listener(|this, _: &PickProblem, _, cx| this.pick_problem(cx)))
            .on_action(cx.listener(|this, action: &ActivateNextItem, window, cx| {
                this.cycle(true, action.wrap_around, window, cx);
            }))
            .on_action(
                cx.listener(|this, action: &ActivatePreviousItem, window, cx| {
                    this.cycle(false, action.wrap_around, window, cx);
                }),
            )
            .on_action(cx.listener(|this, _: &DeploySearch, _, cx| {
                this.prompt = Some(('p', String::new()));
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &Follow, _, cx| this.start_follow(cx)))
            .on_action(cx.listener(|this, _: &Comment, _, cx| this.start_comment(cx)))
            .on_action(cx.listener(|this, _: &SendComments, _, cx| this.send_comments(cx)))
            .on_action(cx.listener(|this, _: &PickChange, _, cx| this.pick_change(cx)))
            .on_action(cx.listener(|this, _: &PickBuffer, _, cx| this.pick_buffer(cx)))
            .on_action(cx.listener(|this, _: &workspace::GoBack, window, cx| {
                this.go_back(window, cx);
            }))
            .child(self.tab().editor.clone())
    }
}

impl Root {
    pub fn tab(&self) -> &Tab {
        &self.tabs[self.active]
    }

    pub fn is_dirty(&self, cx: &App) -> bool {
        self.tab().buffer.read(cx).is_dirty()
    }

    fn quit(&mut self, cx: &mut Context<Self>) {
        match self.tabs.iter().find(|tab| tab.buffer.read(cx).is_dirty()) {
            Some(tab) => {
                self.notice = format!(
                    "unsaved changes in {} (:q! discards them)",
                    tab.name(&self.search_root)
                );
                cx.notify();
            }
            None => {
                self.save_session(cx);
                cx.quit();
            }
        }
    }

    /// With `review`, goes to the file's first hunk and expands all of them.
    pub fn open_file(&mut self, path: PathBuf, review: bool, cx: &mut Context<Self>) {
        let open = self
            .project
            .update(cx, |project, cx| project.open_local_buffer(&path, cx));
        let window = self.window;
        cx.spawn(async move |this, cx| {
            let result = open.await;
            window.update(cx, |_, window, cx| {
                this.update(cx, |this, cx| {
                    match result {
                        Ok(buffer) => {
                            this.remember_position(cx);
                            this.show(buffer.clone(), Some(path), window, cx);
                            if review {
                                this.review = Some(buffer);
                                this.show_review(window, cx);
                            }
                        }
                        Err(error) => {
                            this.notice = format!("cannot open {}: {error:#}", path.display())
                        }
                    }
                    cx.notify();
                })
            })?
        })
        .detach_and_log_err(cx);
    }

    /// Diffs load after their file does, so this runs again whenever the editor changes.
    fn show_review(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let tab = self.tab();
        if self.review.as_ref() != Some(&tab.buffer) {
            return;
        }
        let snapshot = tab.editor.read(cx).buffer().read(cx).snapshot(cx);
        let Some(hunk) = snapshot.diff_hunks().next() else {
            return;
        };
        let start = language::ToPoint::to_point(&hunk.buffer_range.start, tab.buffer.read(cx));
        let editor = tab.editor.clone();
        self.review = None;
        editor.update(cx, |editor, cx| {
            editor.expand_all_diff_hunks(&ExpandAllDiffHunks, window, cx);
            editor.go_to_singleton_buffer_point(start, window, cx);
        });
    }

    /// Goes to the next or previous change and shows its old lines, until the next one is shown.
    fn go_to_change(&mut self, to: Direction, window: &mut Window, cx: &mut Context<Self>) {
        self.close_change(cx);
        let editor = self.tab().editor.clone();
        self.open_change = editor.update(cx, |editor, cx| {
            let snapshot = editor.snapshot(window, cx);
            let from = editor
                .selections
                .newest::<language::Point>(&snapshot.display_snapshot);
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
                .newest::<language::Point>(&snapshot.display_snapshot);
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

    fn close_change(&mut self, cx: &mut Context<Self>) {
        if let Some((buffer, range)) = self.open_change.take() {
            buffer.update(cx, |buffer, cx| {
                if buffer.single_hunk_is_expanded(range.clone(), cx) {
                    buffer.toggle_single_diff_hunk(range, cx);
                }
            });
        }
    }

    fn show(
        &mut self,
        buffer: Entity<Buffer>,
        path: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The project returns the same buffer for a file that is already open.
        let existing = self.tabs.iter().position(|tab| tab.buffer == buffer);
        self.active = existing.unwrap_or_else(|| {
            let tab = Tab::new(self.project.clone(), buffer, path, window, cx);
            let current = self.tab();
            if current.path.is_none() && !self.is_dirty(cx) {
                self.tabs[self.active] = tab;
                self.active
            } else {
                self.tabs.push(tab);
                self.tabs.len() - 1
            }
        });
        self.focus_active(window, cx);
    }

    fn focus_active(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let focus_handle = gpui::Focusable::focus_handle(&self.tab().editor, cx);
        window.focus(&focus_handle, cx);
        cx.notify();
    }

    /// Someone has started using the file: never move the cursor for them any more.
    fn interrupt(&mut self, cx: &mut Context<Self>) {
        self.notice.clear();
        self.explain = false;
        self.popup = Default::default();
        self.review = None;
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

    fn cycle(&mut self, forward: bool, wrap: bool, window: &mut Window, cx: &mut Context<Self>) {
        let last = self.tabs.len() - 1;
        self.active = match (forward, self.active) {
            (true, active) if active < last => active + 1,
            (true, _) if wrap => 0,
            (false, active) if active > 0 => active - 1,
            (false, _) if wrap => last,
            (_, active) => active,
        };
        self.focus_active(window, cx);
    }

    fn pick_buffer(&mut self, cx: &mut Context<Self>) {
        let buffers = self
            .tabs
            .iter()
            .map(|tab| picker::Match {
                name: tab.label(&self.search_root, cx),
                path: tab.path.clone().unwrap_or_default(),
                location: Some((tab.buffer.clone(), None)),
                ..Default::default()
            })
            .collect();
        self.picker = Some(picker::Picker::locations(buffers));
        cx.notify();
    }

    fn close_buffer(&mut self, force: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !force && self.is_dirty(cx) {
            self.notice = "unsaved changes (:bc! discards them)".into();
            return;
        }
        let project = self.project.clone();
        let closed = self.tabs.remove(self.active);
        // Going back must not bring a discarded version of the file to life again.
        self.jumps.retain(|(buffer, _)| *buffer != closed.buffer);
        if self.tabs.is_empty() {
            let buffer = cx.new(|cx| Buffer::local("", cx));
            self.tabs.push(Tab::new(project, buffer, None, window, cx));
        }
        self.active = self.active.min(self.tabs.len() - 1);
        self.focus_active(window, cx);
    }

    /// Names for the buffer line: file names, or paths where two files share a name.
    pub fn tab_labels(&self, cx: &App) -> Vec<String> {
        let file_name = |tab: &Tab| tab.path.as_ref()?.file_name().map(|name| name.to_owned());
        self.tabs
            .iter()
            .map(|tab| {
                let name = file_name(tab);
                let shared = self
                    .tabs
                    .iter()
                    .filter(|other| file_name(other) == name)
                    .count()
                    > 1;
                match name {
                    Some(name) if !shared => {
                        format!("{}{}", name.display(), tab.dirty_mark(cx))
                    }
                    _ => tab.label(&self.search_root, cx),
                }
            })
            .collect()
    }

    pub fn active_index(&self) -> usize {
        self.active
    }

    /// Rows taken by the buffer line, which only appears when there is a choice of buffers.
    pub fn bar_rows(&self) -> u16 {
        u16::from(self.tabs.len() > 1)
    }

    /// Saves the active tab, or every changed one, formatting first when Zed's settings say so.
    fn save(
        &mut self,
        all: bool,
        force: bool,
        quit: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.notify();
        let tabs = self
            .tabs
            .iter()
            .enumerate()
            .filter(|(index, tab)| {
                if all {
                    tab.path.is_some() && tab.buffer.read(cx).is_dirty()
                } else {
                    *index == self.active
                }
            })
            .map(|(_, tab)| tab)
            .collect::<Vec<_>>();
        if tabs.iter().any(|tab| tab.path.is_none()) {
            self.notice = "no file to save to (space f opens one)".into();
            return;
        }
        if !force && let Some(tab) = tabs.iter().find(|tab| tab.buffer.read(cx).has_conflict()) {
            let name = tab.name(&self.search_root);
            self.notice = format!("{name} changed on disk (:w! overwrites)");
            return;
        }
        let project = self.project.clone();
        let saves = tabs
            .into_iter()
            .map(|tab| (tab.editor.clone(), tab.buffer.clone()))
            .collect::<Vec<_>>()
            .into_iter()
            .map(|(editor, buffer)| {
                let save = editor.update(cx, |editor, cx| {
                    editor.save(SaveOptions::default(), project.clone(), window, cx)
                });
                (save, buffer)
            })
            .collect::<Vec<_>>();
        cx.spawn(async move |this, cx| {
            let mut notice = String::from("saved");
            let mut failed = false;
            for (save, buffer) in saves {
                if let Err(error) = save.await {
                    // A broken formatter must not keep the file from being written.
                    let plain = project.update(cx, |project, cx| project.save_buffer(buffer, cx));
                    match plain.await {
                        Ok(()) => notice = format!("saved unformatted: {error:#}"),
                        Err(error) => {
                            failed = true;
                            notice = format!("save failed: {error:#}");
                        }
                    }
                }
            }
            this.update(cx, |this, cx| {
                this.notice = notice;
                if quit && !failed {
                    this.quit(cx);
                }
                cx.notify();
            })
        })
        .detach_and_log_err(cx);
    }

    fn run_command(&mut self, command: &str, window: &mut Window, cx: &mut Context<Self>) {
        cx.notify();
        if let Some(substitute) = substitute::parse(command) {
            if let Err(error) = substitute.and_then(|command| self.substitute(command, cx)) {
                self.notice = format!("{error:#}");
            }
            return;
        }
        match command.trim() {
            "" => {}
            "w" => self.save(false, false, false, window, cx),
            "w!" => self.save(false, true, false, window, cx),
            "wa" => self.save(true, false, false, window, cx),
            "wq" | "x" => self.save(false, false, true, window, cx),
            "wqa" | "xa" => self.save(true, false, true, window, cx),
            "bc" => self.close_buffer(false, window, cx),
            "bc!" => self.close_buffer(true, window, cx),
            "q" | "qa" => self.quit(cx),
            "q!" | "qa!" => {
                self.save_session(cx);
                cx.quit();
            }
            other => match other.parse::<u32>() {
                Ok(line) => self.tab().editor.clone().update(cx, |editor, cx| {
                    editor.go_to_singleton_buffer_point(
                        language::Point::new(line.saturating_sub(1), 0),
                        window,
                        cx,
                    )
                }),
                Err(_) => self.notice = format!("not a zedlib command: {other}"),
            },
        }
        cx.notify();
    }

    fn prompt_key(&mut self, key: event::KeyEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some((_, prompt)) = self.prompt.as_mut() else {
            return;
        };
        match key.code {
            KeyCode::Enter => {
                let Some((kind, text)) = self.prompt.take() else {
                    return;
                };
                if kind == ':' {
                    self.run_command(&text, window, cx);
                } else if kind == 'c' {
                    self.finish_comment(&text, cx);
                } else if kind == 'r' {
                    self.rename(text, cx);
                } else if kind == 'p' {
                    self.search_project(&text, cx);
                } else {
                    // The preview moved the cursor, so go back to search from where it was.
                    self.restore_origin(window, cx);
                    if text.is_empty() || self.set_search(&text, kind == '?', false) {
                        self.remember_position(cx);
                        self.find_next(false, window, cx);
                    }
                }
            }
            KeyCode::Esc => self.cancel_prompt(window, cx),
            KeyCode::Backspace => {
                if prompt.pop().is_none() {
                    self.cancel_prompt(window, cx);
                }
                self.preview_search(window, cx);
            }
            KeyCode::Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                prompt.clear();
                self.preview_search(window, cx);
            }
            KeyCode::Char(character) => {
                prompt.push(character);
                self.preview_search(window, cx);
            }
            _ => {}
        }
    }

    fn cancel_prompt(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.prompt = None;
        self.restore_origin(window, cx);
    }
}

impl Tab {
    fn new(
        project: Entity<Project>,
        buffer: Entity<Buffer>,
        path: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Root>,
    ) -> Self {
        let editor = cx.new(|cx| {
            let mut editor = Editor::for_buffer(buffer.clone(), Some(project), window, cx);
            editor.set_show_gutter(false, cx);
            editor.disable_scrollbars_and_minimap(window, cx);
            editor
        });
        let language = |buffer: &Entity<Buffer>, cx: &App| Some(buffer.read(cx).language()?.name());
        if let Some(language) = language(&buffer, cx) {
            // `Root` may still be under construction here.
            let root = cx.weak_entity();
            cx.defer(move |cx| {
                root.update(cx, |this, cx| this.start_extensions(&language, cx))
                    .ok();
            });
        }
        Self {
            _subscriptions: [
                cx.observe_in(&editor, window, |this, _, window, cx| {
                    this.show_review(window, cx);
                    this.expand_followed(window, cx);
                    this.pending_keys_changed(window, cx);
                    cx.notify();
                }),
                cx.subscribe(&buffer, move |this, buffer, event, cx| {
                    if matches!(event, BufferEvent::LanguageChanged(_))
                        && let Some(language) = language(&buffer, cx)
                    {
                        this.start_extensions(&language, cx);
                    }
                    if matches!(event, BufferEvent::Reloaded) {
                        this.reloaded(&buffer, cx);
                    }
                }),
            ],
            editor,
            seen: buffer.read(cx).version(),
            news: false,
            fresh: Vec::new(),
            buffer,
            path,
        }
    }

    fn dirty_mark(&self, cx: &App) -> &'static str {
        if self.buffer.read(cx).is_dirty() {
            " [+]"
        } else {
            ""
        }
    }

    fn label(&self, root: &Path, cx: &App) -> String {
        format!("{}{}", self.name(root), self.dirty_mark(cx))
    }

    pub fn name(&self, root: &Path) -> String {
        self.path.as_ref().map_or_else(
            || "[no file]".into(),
            |path| {
                path.strip_prefix(root)
                    .unwrap_or(path)
                    .display()
                    .to_string()
            },
        )
    }
}

/// Follows gpui's Linux convention: shift is reported for letters and named keys, and folded into
/// the character for symbols (`:` rather than `shift-;`).
fn keystroke(key: event::KeyEvent) -> Option<Keystroke> {
    let mut modifiers = Modifiers {
        control: key.modifiers.contains(KeyModifiers::CONTROL),
        alt: key.modifiers.contains(KeyModifiers::ALT),
        shift: key.modifiers.contains(KeyModifiers::SHIFT),
        ..Default::default()
    };
    let mut key_char = None;
    let name = match key.code {
        KeyCode::Char(' ') => "space".into(),
        KeyCode::Char(character) => {
            modifiers.shift = character.is_uppercase();
            if !modifiers.control && !modifiers.alt {
                key_char = Some(character.to_string());
            }
            character.to_lowercase().collect()
        }
        KeyCode::BackTab => {
            modifiers.shift = true;
            "tab".into()
        }
        KeyCode::F(number) => format!("f{number}"),
        KeyCode::Enter => "enter".into(),
        KeyCode::Tab => "tab".into(),
        KeyCode::Esc => "escape".into(),
        KeyCode::Backspace => "backspace".into(),
        KeyCode::Delete => "delete".into(),
        KeyCode::Insert => "insert".into(),
        KeyCode::Up => "up".into(),
        KeyCode::Down => "down".into(),
        KeyCode::Left => "left".into(),
        KeyCode::Right => "right".into(),
        KeyCode::Home => "home".into(),
        KeyCode::End => "end".into(),
        KeyCode::PageUp => "pageup".into(),
        KeyCode::PageDown => "pagedown".into(),
        _ => return None,
    };
    Some(Keystroke {
        modifiers,
        key: name,
        key_char,
    })
}

struct TerminalGuard;

impl TerminalGuard {
    fn enter() -> io::Result<Self> {
        terminal::enable_raw_mode()?;
        let guard = Self;
        execute!(
            io::stdout(),
            terminal::EnterAlternateScreen,
            terminal::SetTitle("Zedlib"),
            EnableBracketedPaste,
            Print(mouse::ENABLE)
        )?;
        Ok(guard)
    }
}

fn restore_terminal() {
    let restored = execute!(
        io::stdout(),
        Print(mouse::DISABLE),
        DisableBracketedPaste,
        SetCursorStyle::DefaultUserShape,
        Show,
        terminal::LeaveAlternateScreen
    )
    .and_then(|()| terminal::disable_raw_mode());
    if let Err(error) = restored {
        eprintln!("could not restore the terminal: {error}");
    }
}

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        restore_terminal();
    }
}

fn init(cx: &mut App) -> Result<String> {
    release_channel::init(semver::Version::new(0, 1, 0), cx);
    let (helix, mut notice) = config::init(CELL_HEIGHT, cx)?;
    lsp::init(cx);
    editor::init(cx);
    vim::init(cx);

    let mut keymaps = vec!["keymaps/default-linux.json", "keymaps/vim.json"];
    if helix {
        keymaps.push("keymaps/helix.json");
    }
    for keymap in keymaps {
        let source = if keymap.contains("default") {
            KeybindSource::Default
        } else {
            KeybindSource::Vim
        };
        // Bindings for crates that are not linked in (panels, agents) fail to resolve; skip those.
        let bindings = KeymapFile::load_asset_allow_partial_failure(keymap, cx)?;
        cx.bind_keys(bindings.into_iter().map(|mut binding| {
            binding.set_meta(source.meta());
            binding
        }));
    }
    match config::keymap(cx) {
        Ok(bindings) if helix => {
            let bindings = bindings.into_iter();
            let bindings = bindings.map(|binding| config::after_brackets(binding, cx));
            let bindings = bindings.collect::<Vec<_>>();
            cx.bind_keys(bindings);
        }
        Ok(bindings) => cx.bind_keys(bindings),
        Err(error) => notice = format!("Zed keymap ignored: {error:#}"),
    }
    // These come last, so that they stay what the welcome screen and `--help` say they are.
    let normal = "Editor && (vim_mode == normal || vim_mode == helix_normal)";
    // As Zed also gives space a meaning of its own, `space f` would only work within a second.
    // In Helix space does nothing by itself, so it can wait for the next key.
    let helix = "Editor && (vim_mode == helix_normal || vim_mode == helix_select)";
    cx.bind_keys([gpui::KeyBinding::new("space", gpui::NoAction, Some(helix))]);
    let selecting = "Editor && (vim_mode == normal || vim_mode == helix_normal || vim_mode == visual || vim_mode == helix_select)";
    cx.bind_keys([
        gpui::KeyBinding::new("space m", Comment, Some(selecting)),
        gpui::KeyBinding::new("space shift-m", SendComments, Some(selecting)),
        gpui::KeyBinding::new("space b", PickBuffer, Some(normal)),
        gpui::KeyBinding::new("space g", PickChange, Some(normal)),
        gpui::KeyBinding::new("space d", ShowProblem, Some(normal)),
        gpui::KeyBinding::new("space f", ToggleFileFinder::default(), Some(normal)),
        gpui::KeyBinding::new("space /", DeploySearch::default(), Some(normal)),
        gpui::KeyBinding::new("space s", PickSymbol, Some(normal)),
        gpui::KeyBinding::new("space shift-s", PickProjectSymbol, Some(normal)),
        gpui::KeyBinding::new("space e", PickProblem, Some(normal)),
        gpui::KeyBinding::new("space shift-f", Follow, Some(normal)),
        gpui::KeyBinding::new("space shift-d", ToggleAllDiffHunks, Some(normal)),
        // Zed binds these in helix mode only.
        gpui::KeyBinding::new("shift-l", ActivateNextItem::default(), Some(normal)),
        gpui::KeyBinding::new("shift-h", ActivatePreviousItem::default(), Some(normal)),
    ]);
    Ok(notice)
}

/// `reserved` rows hold the buffer line and the status line.
fn window_size(columns: u16, rows: u16, reserved: u16) -> gpui::Size<gpui::Pixels> {
    let text_rows = rows.saturating_sub(reserved).max(1);
    size(
        px(f32::from(columns.max(1)) * CELL_WIDTH),
        px(f32::from(text_rows) * CELL_HEIGHT),
    )
}

async fn open(
    path: PathBuf,
    notice: String,
    redraw: mpsc::UnboundedSender<Message>,
    cx: &mut AsyncApp,
) -> Result<WindowHandle<Root>> {
    let mut notice = notice;
    let (project, extensions) = cx.update(|cx| {
        let client = Client::production(cx);
        let resources = cx.new(|_| {
            // Servers may run on an installed Node, but zedlib never installs or updates packages.
            ManagedResourceStore::new(Default::default(), |request, _| {
                let allowed = matches!(
                    request,
                    ResourcePermissionRequest::ExecuteCommand {
                        command: ResourceCommand::NodeBinaryPath(_)
                            | ResourceCommand::NpmVersion(_),
                        ..
                    }
                );
                Task::ready(if allowed {
                    ResourcePermission::Allowed
                } else {
                    ResourcePermission::Denied
                })
            })
        });
        let user_store = cx.new(|cx| UserStore::new(client.clone(), cx));
        let mut languages = LanguageRegistry::new(cx.background_executor().clone());
        languages.set_theme(cx.theme().clone());
        // Servers that Zed has already downloaded are reused. Nothing new is fetched, as this app
        // has no HTTP client.
        languages.set_language_server_download_dir(paths::languages_dir().clone());
        let languages = Arc::new(languages);
        let fs = fs::RealFs::new(None, cx.background_executor().clone());
        <dyn fs::Fs>::set_global(fs.clone(), cx);
        languages::init(languages.clone(), fs.clone(), resources.clone(), cx);
        let extensions = extensions::init(
            languages.clone(),
            fs.clone(),
            &client,
            resources.clone(),
            cx,
        );
        let extensions = match extensions {
            Ok(extensions) => Some(extensions),
            Err(error) => {
                notice = format!("Zed extensions ignored: {error:#}");
                None
            }
        };
        let project = Project::local(
            client,
            resources,
            user_store,
            languages,
            fs,
            // As in Zed, each project gets the environment of a shell in its folder, with direnv,
            // so that servers and compilers are the ones the project asks for.
            None,
            LocalProjectFlags {
                init_worktree_trust: false,
                watch_global_configs: false,
            },
            cx,
        );
        (project, extensions)
    });

    // Zed finds git repositories by scanning a visible worktree, so open the repository root.
    let repository = path.ancestors().find(|dir| dir.join(".git").exists());
    let is_directory = path.is_dir();
    let search_root = match repository {
        Some(repository) => repository,
        None if is_directory => &path,
        None => path.parent().unwrap_or(&path),
    }
    .to_path_buf();
    // Zed looks up some project files, such as rust-toolchain.toml, relative to its own folder.
    std::env::set_current_dir(&search_root)
        .with_context(|| format!("opening {}", search_root.display()))?;
    if repository.is_some() || is_directory {
        project
            .update(cx, |project, cx| {
                project.find_or_create_worktree(&search_root, true, cx)
            })
            .await?;
    }
    let (buffer, path) = if is_directory {
        (cx.new(|cx| Buffer::local("", cx)), None)
    } else {
        let buffer = project
            .update(cx, |project, cx| project.open_local_buffer(&path, cx))
            .await
            .with_context(|| format!("opening {}", path.display()))?;
        (buffer, Some(path))
    };

    let session = session::Session::load(&search_root).unwrap_or_else(|error| {
        notice = format!("saved session ignored: {error:#}");
        Default::default()
    });

    let (columns, rows) = terminal::size()?;
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds {
            origin: Default::default(),
            size: window_size(columns, rows, 1),
        })),
        show: false,
        ..Default::default()
    };
    cx.open_window(options, move |window, cx| {
        cx.new(|cx| {
            let tab = Tab::new(project.clone(), buffer, path, window, cx);
            let focus_handle = gpui::Focusable::focus_handle(&tab.editor, cx);
            window.focus(&focus_handle, cx);
            let subscriptions = vec![
                cx.observe_pending_input(window, Root::pending_keys_changed),
                cx.observe_self(move |_, _| {
                    // The receiver only goes away while quitting, with nothing left to draw.
                    redraw.unbounded_send(Message::Redraw).ok();
                }),
                cx.observe(&project.read(cx).lsp_store(), |_, _, cx| cx.notify()),
                cx.subscribe(
                    &project.read(cx).git_store().clone(),
                    |this: &mut Root, _, _, cx| {
                        if this.picker.as_ref().is_some_and(|picker| picker.changes) {
                            this.refresh_picker(cx);
                        }
                    },
                ),
                cx.subscribe(&project, |this: &mut Root, _, event, cx| {
                    if let project::Event::Toast { message, .. } = event {
                        this.notice = message.clone();
                        cx.notify();
                    }
                    if let project::Event::DiagnosticsUpdated { .. } = event {
                        this.list_problems(cx);
                    }
                    if let project::Event::WorktreeUpdatedEntries(worktree, changes) = event {
                        this.entries_changed(*worktree, changes, cx);
                    }
                    if matches!(
                        event,
                        project::Event::WorktreeUpdatedEntries(..)
                            | project::Event::WorktreeAdded(_)
                    ) {
                        this.refresh_picker(cx);
                    }
                }),
            ];
            let mut root = Root {
                project,
                tabs: vec![tab],
                active: 0,
                search_root,
                picker: None,
                review: None,
                open_change: None,
                follow: None,
                mouse: Default::default(),
                comments: Vec::new(),
                jumps: Vec::new(),
                prompt: None,
                search: None,
                origin: None,
                extensions,
                notice,
                explain: false,
                popup: Default::default(),
                show_hints: false,
                hint_timer: None,
                session,
                whole_session: is_directory,
                restoring: false,
                window: window.window_handle(),
                _subscriptions: subscriptions,
            };
            root.restore_session(cx);
            root
        })
    })
    .await
}

fn handle_event(root: &mut Root, event: Event, window: &mut Window, cx: &mut Context<Root>) {
    match event {
        Event::Key(key) if key.kind != KeyEventKind::Release => {
            if root.prompt.is_none() && root.picker.is_none() {
                let control = key.modifiers.contains(KeyModifiers::CONTROL);
                let step = root.popup.step as isize;
                let scrolled = match key.code {
                    KeyCode::Char('d') if control => root.scroll_popup(step, cx),
                    KeyCode::Char('u') if control => root.scroll_popup(-step, cx),
                    KeyCode::PageDown => root.scroll_popup(step, cx),
                    KeyCode::PageUp => root.scroll_popup(-step, cx),
                    _ => false,
                };
                if scrolled {
                    return;
                }
            }
            root.interrupt(cx);
            if root.picker.is_some() {
                root.picker_key(key, window, cx);
                return;
            }
            if root.prompt.is_some() {
                root.prompt_key(key, window, cx);
                return;
            }
            // Zed handles these keys in its workspace, which does not exist here. Left alone they
            // would do nothing, and the text typed after them would run as normal mode commands.
            let editor = root.tab().editor.clone();
            let mode = editor.update(cx, |editor, cx| render::vim_mode(editor, window, cx));
            let normal = matches!(mode.as_str(), "normal" | "helix_normal");
            let selecting = mode.starts_with("visual") || mode == "helix_select";
            match key.code {
                KeyCode::Char(kind @ (':' | '/' | '?'))
                    if (normal || selecting)
                        && !window.has_pending_keystrokes()
                        && !key
                            .modifiers
                            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) =>
                {
                    if kind != ':' {
                        root.start_search(cx);
                    }
                    root.prompt = Some((kind, String::new()));
                    return;
                }
                KeyCode::Char(repeat @ ('n' | 'N'))
                    if (normal || selecting)
                        && root.search.is_some()
                        && !window.has_pending_keystrokes()
                        && !key
                            .modifiers
                            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) =>
                {
                    root.find_next(repeat == 'N', window, cx);
                    return;
                }
                KeyCode::Char('*') if normal && !window.has_pending_keystrokes() => {
                    root.search_selection(false, mode == "helix_normal", window, cx);
                    return;
                }
                KeyCode::Char('#') if mode == "normal" && !window.has_pending_keystrokes() => {
                    root.search_selection(true, false, window, cx);
                    return;
                }
                KeyCode::Esc if normal => {
                    if let Some(search) = root.search.as_mut() {
                        search.highlight = false;
                    }
                    let active = root.active;
                    root.tabs[active].fresh.clear();
                    root.close_change(cx);
                }
                _ => {}
            }
            if let Some(keystroke) = keystroke(key) {
                // Dispatch re-enters `Root` through its action listeners, so leave this update first.
                window.defer(cx, move |window, cx| {
                    window.dispatch_keystroke(keystroke, cx);
                });
            }
        }
        Event::Mouse(event) => root.mouse_event(event, window, cx),
        Event::FocusGained => root.mouse.focus_changed(true),
        Event::FocusLost => root.mouse.focus_changed(false),
        Event::Paste(text) if root.picker.is_some() => {
            if let Some(picker) = root.picker.as_mut() {
                picker
                    .query
                    .extend(text.chars().filter(|c| !c.is_control()));
            }
            root.picker_query_changed(cx);
        }
        Event::Paste(text) => match root.prompt.as_mut() {
            Some((_, prompt)) => {
                prompt.extend(text.chars().filter(|c| !c.is_control()));
                root.preview_search(window, cx);
            }
            None => root.tab().editor.clone().update(cx, |editor, cx| {
                if render::vim_mode(editor, window, cx) == "insert" {
                    editor.insert(&text.replace("\r\n", "\n").replace('\r', "\n"), window, cx);
                }
            }),
        },
        _ => {}
    }
}

async fn run(
    path: PathBuf,
    notice: String,
    redraw: mpsc::UnboundedSender<Message>,
    mut messages: mpsc::UnboundedReceiver<Message>,
    cx: &mut AsyncApp,
) -> Result<()> {
    let window = open(path, notice, redraw, cx).await?;
    loop {
        let (columns, rows) = terminal::size()?;
        window.update(cx, |root, window, cx| {
            let size = window_size(columns, rows, 1 + root.bar_rows());
            if window.viewport_size() != size {
                window.resize(size);
                window.bounds_changed(cx);
            }
            window.defer(cx, |window, cx| window.draw(cx).clear(cx));
        })?;
        window.update(cx, |root, window, cx| {
            let frame = render::frame(root, window, cx)?;
            let mut stdout = io::stdout().lock();
            stdout.write_all(&frame)?;
            stdout.flush()
        })??;

        let mut next = messages.next().await;
        // Handle everything already queued before drawing again, so key repeat cannot lag.
        while let Some(message) = next {
            match message {
                Message::Terminal(event) => window.update(cx, |root, window, cx| {
                    handle_event(root, event, window, cx);
                })?,
                Message::TerminalClosed => {
                    window.update(cx, |root, _, cx| root.save_session(cx))?;
                    bail!("terminal closed")
                }
                Message::Redraw => {}
            }
            next = messages.try_recv().ok();
        }
        window.update(cx, |root, _, cx| root.autosave_session(cx))?;
    }
}

/// Compilers report errors under a file's real path, so `..` and symlinks must not hide them.
fn resolve(path: &Path) -> io::Result<PathBuf> {
    let path = std::path::absolute(path)?;
    if let Ok(real) = path.canonicalize() {
        return Ok(real);
    }
    // A new file: only its folder exists.
    match (path.parent().map(Path::canonicalize), path.file_name()) {
        (Some(Ok(parent)), Some(name)) => Ok(parent.join(name)),
        _ => Ok(path),
    }
}

fn main() -> Result<()> {
    let mut file = None;
    for argument in std::env::args_os().skip(1) {
        match argument.to_str() {
            Some("-h" | "--help") => {
                println!("{USAGE}");
                return Ok(());
            }
            // Zed's shell environment loader runs this executable in the project's shell.
            Some("--printenv") => {
                util::shell_env::print_env();
                return Ok(());
            }
            _ if file.is_none() => file = Some(argument),
            _ => bail!("{USAGE}"),
        }
    }
    let path = resolve(Path::new(&file.unwrap_or_else(|| ".".into())))?;

    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        restore_terminal();
        default_hook(info);
    }));

    let guard = TerminalGuard::enter()?;
    let (sender, receiver) = mpsc::unbounded();
    std::thread::spawn({
        let sender = sender.clone();
        move || {
            while let Ok(event) = event::read() {
                if sender.unbounded_send(Message::Terminal(event)).is_err() {
                    return;
                }
            }
            sender.unbounded_send(Message::TerminalClosed).ok();
        }
    });

    let failure = Arc::new(std::sync::Mutex::new(None));
    let platform = clipboard::TerminalPlatform::new(gpui_platform::current_platform(true));
    gpui::Application::with_platform(std::rc::Rc::new(platform))
        .with_assets(assets::Assets)
        .run({
            let failure = failure.clone();
            move |cx| {
                let initialized = init(cx);
                cx.spawn(async move |cx| {
                    let result = match initialized {
                        Ok(notice) => run(path, notice, sender, receiver, cx).await,
                        Err(error) => Err(error),
                    };
                    if let Err(error) = result
                        && let Ok(mut failure) = failure.lock()
                    {
                        *failure = Some(error);
                    }
                    cx.update(|cx| cx.quit());
                })
                .detach();
            }
        });
    drop(guard);
    let failure = failure.lock().ok().and_then(|mut failure| failure.take());
    failure.map_or(Ok(()), Err)
}
