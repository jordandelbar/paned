//! Language server features whose Zed versions need a workspace: navigation, rename, code actions.
//! Completion, hover and diagnostics run inside `Editor` and only need drawing, in `render`.

use std::path::PathBuf;

use anyhow::Result;
use editor::{
    Editor,
    code_context_menus::{CodeActionsItem, CodeContextMenu},
};
use gpui::{App, AppContext as _, Context, Entity, Task, TaskExt as _, Window};
use language::{Buffer, Point, ToPoint as _};
use project::{Location, LocationLink, ProjectTransaction};
use unicode_width::{UnicodeWidthChar as _, UnicodeWidthStr as _};

use crate::{
    Root, Tab,
    picker::{Match, Picker},
    render,
};

pub enum Goto {
    Definition,
    Declaration,
    TypeDefinition,
    Implementation,
    References,
}

fn path_of(buffer: &Entity<Buffer>, cx: &gpui::App) -> Option<PathBuf> {
    project::File::from_dyn(buffer.read(cx).file())
        .map(|file| language::LocalFile::abs_path(file, cx))
}

fn targets(links: Result<Option<Vec<LocationLink>>>) -> Result<Vec<Location>> {
    let links = links?.unwrap_or_default();
    Ok(links.into_iter().map(|link| link.target).collect())
}

impl Root {
    /// The active buffer and the cursor's position in it.
    fn cursor(&self, cx: &gpui::App) -> (Entity<Buffer>, Point) {
        let tab = self.tab();
        (
            tab.buffer.clone(),
            render::buffer_head(tab.editor.read(cx), cx),
        )
    }

    pub fn go_to(&mut self, kind: Goto, cx: &mut Context<Self>) {
        let (buffer, point) = self.cursor(cx);
        let locations: Task<Result<Vec<Location>>> = self.project.update(cx, |project, cx| {
            let links = match kind {
                Goto::Definition => project.definitions(&buffer, point, cx),
                Goto::Declaration => project.declarations(&buffer, point, cx),
                Goto::TypeDefinition => project.type_definitions(&buffer, point, cx),
                Goto::Implementation => project.implementations(&buffer, point, cx),
                Goto::References => {
                    let references = project.references(&buffer, point, cx);
                    return cx.background_spawn(async move {
                        Ok(references.await?.unwrap_or_default())
                    });
                }
            };
            cx.background_spawn(async move { targets(links.await) })
        });
        let window = self.window;
        cx.spawn(async move |this, cx| {
            let locations = locations.await;
            window.update(cx, |_, window, cx| {
                this.update(cx, |this, cx| {
                    match locations {
                        Ok(locations) => this.show_locations(locations, window, cx),
                        Err(error) => this.notice = format!("{error:#}"),
                    }
                    cx.notify();
                })
            })?
        })
        .detach_and_log_err(cx);
    }

    /// A picker entry for a position in a file, showing its line.
    pub fn location(&self, buffer: Entity<Buffer>, point: Point, cx: &App) -> Option<Match> {
        let path = path_of(&buffer, cx)?;
        let text = buffer.read(cx);
        let line = Point::new(point.row, 0)..Point::new(point.row, text.line_len(point.row));
        let line = text.text_for_range(line).collect::<String>();
        let shown = path.strip_prefix(&self.search_root).unwrap_or(&path);
        Some(Match {
            name: format!("{}:{}  {}", shown.display(), point.row + 1, line.trim()),
            positions: Vec::new(),
            path,
            location: Some((buffer, Some(point))),
        })
    }

    fn show_locations(
        &mut self,
        locations: Vec<Location>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut matches = locations
            .into_iter()
            .filter_map(|location| {
                let point = location.range.start.to_point(location.buffer.read(cx));
                self.location(location.buffer, point, cx)
            })
            .collect::<Vec<_>>();
        matches.sort_by(|a, b| {
            let key = |found: &Match| {
                (
                    found.path.clone(),
                    found.location.as_ref().map(|(_, point)| *point),
                )
            };
            key(a).cmp(&key(b))
        });
        matches.dedup_by(|a, b| a.name == b.name);
        match matches.len() {
            0 => self.notice = "nothing found".into(),
            1 => {
                if let Some(Match {
                    path,
                    location: Some((buffer, point)),
                    ..
                }) = matches.pop()
                {
                    self.jump(buffer, path, point, window, cx);
                }
            }
            _ => self.picker = Some(Picker::locations(matches)),
        }
    }

    pub fn jump(
        &mut self,
        buffer: Entity<Buffer>,
        path: PathBuf,
        point: Option<Point>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.remember_position(cx);
        self.show(buffer, Some(path), window, cx);
        if let Some(point) = point {
            self.tab().editor.clone().update(cx, |editor, cx| {
                editor.go_to_singleton_buffer_point(point, window, cx)
            });
        }
    }

    pub fn remember_position(&mut self, cx: &mut Context<Self>) {
        let (buffer, point) = self.cursor(cx);
        let anchor = buffer.read(cx).anchor_before(point);
        self.jumps.push((buffer, anchor));
    }

    pub fn go_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((buffer, anchor)) = self.jumps.pop() else {
            self.notice = "no earlier position".into();
            cx.notify();
            return;
        };
        let point = anchor.to_point(buffer.read(cx));
        let path = path_of(&buffer, cx);
        self.show(buffer, path, window, cx);
        self.tab().editor.clone().update(cx, |editor, cx| {
            editor.go_to_singleton_buffer_point(point, window, cx)
        });
        cx.notify();
    }

    /// Asks for the new name in the status line, starting from the current one.
    pub fn start_rename(&mut self, cx: &mut Context<Self>) {
        let (buffer, point) = self.cursor(cx);
        let snapshot = buffer.read(cx).snapshot();
        let (word, _) = snapshot.surrounding_word(point, None);
        let word = snapshot.text_for_range(word).collect::<String>();
        self.prompt = Some(('r', word.trim().to_string()));
        cx.notify();
    }

    pub fn rename(&mut self, name: String, cx: &mut Context<Self>) {
        if name.trim().is_empty() {
            return;
        }
        let (buffer, point) = self.cursor(cx);
        let renamed = self.project.update(cx, |project, cx| {
            project.perform_rename(buffer, point, name.trim().to_string(), None, cx)
        });
        self.apply(renamed, cx);
    }

    pub fn confirm_code_action(&mut self, item: Option<usize>, cx: &mut Context<Self>) {
        let editor = self.tab().editor.clone();
        let menu = editor.read(cx).context_menu().borrow_mut().take();
        editor.update(cx, |_, cx| cx.notify());
        let Some(CodeContextMenu::CodeActions(menu)) = menu else {
            return;
        };
        match menu.actions.get(item.unwrap_or(menu.selected_item)) {
            Some(CodeActionsItem::CodeAction { action, .. }) => {
                let applied = self.project.update(cx, |project, cx| {
                    project.apply_code_action(menu.buffer, action, true, cx)
                });
                self.apply(applied, cx);
            }
            Some(_) => self.notice = "zedlib cannot run tasks".into(),
            None => {}
        }
        cx.notify();
    }

    /// Opens every file an edit touched, so that its changes can be seen, undone and saved.
    fn apply(&mut self, edit: Task<Result<ProjectTransaction>>, cx: &mut Context<Self>) {
        let window = self.window;
        cx.spawn(async move |this, cx| {
            let edit = edit.await;
            window.update(cx, |_, window, cx| {
                this.update(cx, |this, cx| {
                    match edit {
                        Ok(transaction) => {
                            let changed = transaction.0.len();
                            for buffer in transaction.0.into_keys() {
                                if !this.tabs.iter().any(|tab| tab.buffer == buffer) {
                                    let path = path_of(&buffer, cx);
                                    let project = this.project.clone();
                                    this.tabs.push(Tab::new(project, buffer, path, window, cx));
                                }
                            }
                            this.notice = match changed {
                                0 => "no changes".into(),
                                1 => "changed 1 file".into(),
                                _ => format!("changed {changed} files (:wa saves them all)"),
                            };
                        }
                        Err(error) => this.notice = format!("{error:#}"),
                    }
                    cx.notify();
                })
            })?
        })
        .detach_and_log_err(cx);
    }

    /// What the language servers are busy with, for the status line.
    pub fn server_progress(&self, cx: &gpui::App) -> Option<String> {
        self.project
            .read(cx)
            .language_server_statuses(cx)
            .find_map(|(_, status)| {
                let work = status.pending_work.values().next()?;
                let title = work.title.as_deref().or(work.message.as_deref())?;
                let percentage = work
                    .percentage
                    .map_or_else(String::new, |percentage| format!(" {percentage}%"));
                Some(format!("{}: {title}{percentage}", status.name.0))
            })
    }
}

/// A box of lines to draw next to the cursor.
pub struct Popup {
    pub lines: Vec<String>,
    pub selected: Option<usize>,
}

const MENU_ROWS: usize = 10;
const HOVER_ROWS: usize = 14;

/// The completion menu, code action menu or hover text that Zed would show now.
pub fn popup(editor: &Editor, width: usize, cx: &gpui::App) -> Option<Popup> {
    let menu = editor.context_menu().borrow();
    if let Some(menu) = menu.as_ref().filter(|menu| menu.visible()) {
        let (lines, selected) = match menu {
            CodeContextMenu::Completions(menu) => {
                let completions = menu.completions.borrow();
                let entries = menu.entries.borrow();
                let first = window_start(menu.selected_item, entries.len());
                let lines = entries
                    .iter()
                    .skip(first)
                    .take(MENU_ROWS)
                    .map(|entry| {
                        entry
                            .as_match()
                            .and_then(|found| completions.get(found.candidate_id))
                            .map_or_else(String::new, |completion| completion.label.text.clone())
                    })
                    .collect();
                (lines, menu.selected_item - first)
            }
            CodeContextMenu::CodeActions(menu) => {
                let labels = (0..)
                    .map_while(|index| Some(menu.actions.get(index)?.label()))
                    .collect::<Vec<_>>();
                let first = window_start(menu.selected_item, labels.len());
                let lines = labels.into_iter().skip(first).take(MENU_ROWS).collect();
                (lines, menu.selected_item - first)
            }
        };
        return Some(Popup {
            lines,
            selected: Some(selected),
        });
    }

    let text = editor
        .hover_state
        .info_popovers
        .iter()
        .filter_map(|popover| {
            Some(
                popover
                    .parsed_content
                    .as_ref()?
                    .read(cx)
                    .source()
                    .to_string(),
            )
        })
        .collect::<Vec<_>>()
        .join("\n");
    // ponytail: markdown is shown as text without its code fences; style it if that reads badly.
    let lines = text
        .lines()
        .filter(|line| !line.trim_start().starts_with("```"))
        .flat_map(|line| wrap(line, width))
        .skip_while(|line| line.is_empty())
        .take(HOVER_ROWS)
        .collect::<Vec<_>>();
    (!lines.is_empty()).then_some(Popup {
        lines,
        selected: None,
    })
}

/// The first row to show so that `selected` stays visible.
fn window_start(selected: usize, len: usize) -> usize {
    (selected + 1)
        .saturating_sub(MENU_ROWS)
        .min(len.saturating_sub(1))
}

pub fn wrap(line: &str, width: usize) -> Vec<String> {
    let mut lines = vec![String::new()];
    for word in line.split_inclusive(' ') {
        let current = lines.last().map_or(0, |line| line.width());
        if current > 0 && current + word.trim_end().width() > width {
            lines.push(String::new());
        }
        for character in word.chars() {
            let current = lines.last().map_or(0, |line| line.width());
            // Only words longer than a line get here with no room left.
            if character != ' ' && current > 0 && current + character.width().unwrap_or(0) > width {
                lines.push(String::new());
            }
            if let Some(line) = lines.last_mut() {
                line.push(character);
            }
        }
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wraps_at_words_and_keeps_blank_lines() {
        assert_eq!(wrap("one two three", 8), ["one two ", "three"]);
        assert_eq!(wrap("", 8), [""]);
        assert_eq!(wrap("a longest_word", 8), ["a ", "longest_", "word"]);
        assert_eq!(wrap("💬💬💬", 4), ["💬💬", "💬"]);
    }

    #[test]
    fn menu_scrolls_to_the_selection() {
        assert_eq!(window_start(3, 50), 0);
        assert_eq!(window_start(10, 50), 1);
        assert_eq!(window_start(0, 0), 0);
    }
}
