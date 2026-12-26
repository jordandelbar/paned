//! Language server features whose Zed versions need a workspace: navigation, rename, code actions.
//! Completion, hover and diagnostics run inside `Editor` and only need drawing, in `render`.

use std::{
    ops::Range,
    path::{Path, PathBuf},
    sync::Arc,
};

use ::lsp::{CompletionItemKind, NumberOrString};
use anyhow::Result;
use editor::{
    Anchor, DiagnosticRenderer, Editor, EditorSnapshot,
    code_context_menus::{CodeActionsItem, CodeContextMenu, CompletionMenuEntry},
    display_map::BlockProperties,
    set_diagnostic_renderer,
};
use gpui::{
    App, AppContext as _, Context, Entity, Hsla, SharedString, Task, TaskExt as _, WeakEntity,
    Window,
};
use language::{
    Buffer, BufferId, DiagnosticEntryRef, DiagnosticSeverity, LanguageRegistry, Point, ToPoint as _,
};
use markdown::Markdown;
use multi_buffer::{MultiBufferRow, MultiBufferSnapshot};
use project::{Location, LocationLink, ProjectTransaction};
use theme::ActiveTheme as _;

use crate::{
    Root, Tab,
    picker::{Kind, Match, Picker, Target},
    popup::{self, Line, Look, Popup, with_code, wrap},
    prompt::{Prompt, PromptKind},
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

    /// For example `src/main.rs:12`.
    pub fn place(&self, path: &Path, row: u32) -> String {
        let shown = path.strip_prefix(&self.search_root).unwrap_or(path);
        format!("{}:{}", shown.display(), row + 1)
    }

    /// A picker entry for a position in a file, showing its line.
    pub fn location(&self, buffer: Entity<Buffer>, point: Point, cx: &App) -> Option<Match> {
        let path = path_of(&buffer, cx)?;
        let text = buffer.read(cx);
        let line = Point::new(point.row, 0)..Point::new(point.row, text.line_len(point.row));
        let line = text.text_for_range(line).collect::<String>();
        let place = self.place(&path, point.row);
        let target = Target::Buffer {
            buffer,
            path,
            point: Some(point),
        };
        Some(Match::new(place, target).with_details(popup::text(line.trim(), Look::default())))
    }

    fn show_locations(
        &mut self,
        locations: Vec<Location>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut places = locations
            .into_iter()
            .filter_map(|location| {
                let point = location.range.start.to_point(location.buffer.read(cx));
                Some((path_of(&location.buffer, cx)?, point, location.buffer))
            })
            .collect::<Vec<_>>();
        places.sort_by(|a, b| (&a.0, a.1).cmp(&(&b.0, b.1)));
        let mut matches = places
            .into_iter()
            .filter_map(|(_, point, buffer)| self.location(buffer, point, cx))
            .collect::<Vec<_>>();
        matches.dedup_by(|a, b| a.is_same(b));
        match matches.len() {
            0 => self.notice = "nothing found".into(),
            1 => {
                if let Some(Match {
                    target:
                        Target::Buffer {
                            buffer,
                            path,
                            point,
                        },
                    ..
                }) = matches.pop()
                {
                    self.jump(buffer, path, point, window, cx);
                }
            }
            _ => self.picker = Some(Picker::new(Kind::Results, matches)),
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
        self.prompt = Some(Prompt::new(PromptKind::Rename, word.trim().to_string()));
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

    /// The first error or warning on each line that has one.
    fn problem_lines(&self, cx: &App) -> Vec<Point> {
        let buffer = self.tab().buffer.read(cx).snapshot();
        let mut points = buffer
            .diagnostics_in_range::<_, Point>(Point::zero()..buffer.max_point(), false)
            .filter(|entry| {
                entry.diagnostic.is_primary && problem_kind(entry.diagnostic.severity).is_some()
            })
            .map(|entry| entry.range.start)
            .collect::<Vec<_>>();
        points.sort();
        points.dedup_by_key(|point| point.row);
        points
    }

    pub fn next_problem(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        cx.notify();
        let row = self.cursor(cx).1.row;
        let points = self.problem_lines(cx);
        let next = if forward {
            points
                .iter()
                .find(|point| point.row > row)
                .or(points.first())
        } else {
            let before = points.iter().rfind(|point| point.row < row);
            before.or(points.last())
        };
        let Some(point) = next.copied() else {
            self.notice = "no errors or warnings in this file (space e lists the project's)".into();
            return;
        };
        self.explain = true;
        self.tab().editor.clone().update(cx, |editor, cx| {
            editor.go_to_singleton_buffer_point(point, window, cx)
        });
    }

    pub fn show_problem(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // An error can start on an earlier line and still cover this one.
        let buffer = self.tab().editor.read(cx).buffer().read(cx).snapshot(cx);
        let head = self.tab().editor.read(cx).selections.newest_anchor().head();
        let shown = editor::ToPoint::to_point(&head, &buffer).row;
        if explain(&buffer, shown, usize::MAX, cx).is_empty() {
            self.next_problem(true, window, cx);
        } else {
            self.explain = true;
            cx.notify();
        }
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

const MENU_ROWS: usize = 10;

pub fn cursor_row(root: &Root, cx: &App) -> u32 {
    root.cursor(cx).1.row
}

/// rust-analyzer and cargo often report the same error, and cargo explains it better.
pub fn is_repeat(
    entry: &DiagnosticEntryRef<'_, Point>,
    all: &[DiagnosticEntryRef<'_, Point>],
) -> bool {
    let problem = entry.diagnostic;
    let from = |source: &Option<String>| source.as_deref() == Some("rust-analyzer");
    from(&problem.source)
        && problem.code.is_some()
        && all.iter().any(|other| {
            !from(&other.diagnostic.source)
                && other.range.start.row == entry.range.start.row
                && other.diagnostic.code == problem.code
        })
}

pub fn problem_kind(severity: DiagnosticSeverity) -> Option<&'static str> {
    match severity {
        DiagnosticSeverity::ERROR => Some("error"),
        DiagnosticSeverity::WARNING => Some("warning"),
        _ => None,
    }
}

pub fn severity_color(severity: DiagnosticSeverity, colors: &theme::StatusColors) -> Hsla {
    match severity {
        DiagnosticSeverity::ERROR => colors.error,
        DiagnosticSeverity::WARNING => colors.warning,
        DiagnosticSeverity::INFORMATION => colors.info,
        _ => colors.hint,
    }
}

/// Zed's hover gives up on text with a problem when nothing can render the problem. `explain` does
/// that on its own, so this only lets the hover through.
struct NoRenderer;

impl DiagnosticRenderer for NoRenderer {
    fn render_group(
        &self,
        _: Vec<DiagnosticEntryRef<'_, Point>>,
        _: BufferId,
        _: EditorSnapshot,
        _: WeakEntity<Editor>,
        _: Option<Arc<LanguageRegistry>>,
        _: &mut App,
    ) -> Vec<BlockProperties<Anchor>> {
        Vec::new()
    }

    fn render_hover(
        &self,
        _: Vec<DiagnosticEntryRef<'_, Point>>,
        _: Range<Point>,
        _: BufferId,
        _: Option<Arc<LanguageRegistry>>,
        cx: &mut App,
    ) -> Option<Entity<Markdown>> {
        Some(cx.new(|cx| Markdown::new("".into(), None, None, cx)))
    }

    fn open_link(&self, _: &mut Editor, _: SharedString, _: &mut Window, _: &mut Context<Editor>) {}
}

pub fn init(cx: &mut App) {
    set_diagnostic_renderer(NoRenderer, cx);
}

/// Everything the servers said about the problems on a line, worst first.
fn explain(buffer: &MultiBufferSnapshot, row: u32, width: usize, cx: &App) -> Vec<Line> {
    let line = Point::new(row, 0)..Point::new(row, buffer.line_len(MultiBufferRow(row)));
    let entries = buffer
        .diagnostics_in_range(line)
        .filter(|entry| entry.diagnostic.is_primary)
        .collect::<Vec<_>>();
    let mut found = entries
        .iter()
        .filter(|entry| !is_repeat(entry, &entries))
        .filter_map(|entry| {
            let problem = entry.diagnostic;
            let color = Some(severity_color(problem.severity, cx.theme().status()));
            let text = format!("{}: {}", problem_kind(problem.severity)?, problem.message);
            let mut texts = Vec::new();
            for (index, line) in text.lines().enumerate() {
                let color = color.filter(|_| index == 0);
                texts.push(with_code(
                    line,
                    Look {
                        color,
                        ..Look::default()
                    },
                ));
            }
            let code = problem.code.as_ref().map(|code| match code {
                NumberOrString::Number(code) => code.to_string(),
                NumberOrString::String(code) => code.clone(),
            });
            let origin = problem
                .source
                .iter()
                .chain(&code)
                .cloned()
                .collect::<Vec<_>>();
            if !origin.is_empty() {
                let color = Some(cx.theme().colors().text_muted);
                let origin = format!(" ({})", origin.join(" "));
                if let Some(message) = texts.last_mut() {
                    message.extend(popup::text(
                        &origin,
                        Look {
                            color,
                            ..Look::default()
                        },
                    ));
                }
            }
            let related = buffer
                .as_singleton()
                .into_iter()
                .flat_map(|file| file.diagnostic_group::<Point>(problem.group_id))
                .filter(|other| {
                    !other.diagnostic.is_primary && other.diagnostic.source == problem.source
                });
            for other in related {
                let line = other.range.start.row + 1;
                for line in format!("line {line}: {}", other.diagnostic.message).lines() {
                    texts.push(with_code(line, Look::default()));
                }
            }
            let lines = texts.iter().flat_map(|text| wrap(text, width));
            Some((problem.severity, lines.collect::<Vec<_>>()))
        })
        .collect::<Vec<_>>();
    found.sort_by_key(|(severity, _)| *severity);
    found.dedup();
    let problems = found.into_iter().map(|(_, lines)| lines);
    problems.collect::<Vec<_>>().join(&Line::Rule)
}

/// Zed's letters and colors for its `completion_menu_item_kind` setting, which are private there.
fn completion_kind(kind: Option<CompletionItemKind>, cx: &App) -> (char, Hsla) {
    let (letter, name) = match kind {
        Some(CompletionItemKind::METHOD) => ('m', "function.method"),
        Some(CompletionItemKind::FUNCTION) => ('f', "function"),
        Some(CompletionItemKind::CONSTRUCTOR) => ('C', "constructor"),
        Some(CompletionItemKind::FIELD) => ('f', "property"),
        Some(CompletionItemKind::PROPERTY) => ('p', "property"),
        Some(CompletionItemKind::VARIABLE) => ('v', "variable"),
        Some(CompletionItemKind::CONSTANT) => ('c', "constant"),
        Some(CompletionItemKind::CLASS) => ('c', "type"),
        Some(CompletionItemKind::STRUCT) => ('S', "type"),
        Some(CompletionItemKind::INTERFACE) => ('i', "type"),
        Some(CompletionItemKind::TYPE_PARAMETER) => ('T', "type"),
        Some(CompletionItemKind::ENUM) => ('e', "enum"),
        Some(CompletionItemKind::ENUM_MEMBER) => ('e', "variant"),
        Some(CompletionItemKind::MODULE) => ('M', "namespace"),
        Some(CompletionItemKind::KEYWORD) => ('k', "keyword"),
        Some(CompletionItemKind::SNIPPET) => ('s', "string"),
        Some(CompletionItemKind::OPERATOR) => ('o', "operator"),
        Some(CompletionItemKind::VALUE) => ('v', ""),
        Some(CompletionItemKind::UNIT) => ('u', ""),
        Some(CompletionItemKind::COLOR) => ('c', ""),
        Some(CompletionItemKind::FILE) => ('F', ""),
        Some(CompletionItemKind::FOLDER) => ('D', ""),
        Some(CompletionItemKind::REFERENCE) => ('r', ""),
        Some(CompletionItemKind::EVENT) => ('E', ""),
        Some(CompletionItemKind::TEXT) => ('t', ""),
        _ => (' ', ""),
    };
    let style = cx.theme().syntax().style_for_name(name);
    let color = style.and_then(|style| style.color);
    (letter, color.unwrap_or(cx.theme().colors().text_muted))
}

/// The completion menu, code action menu or hover text that Zed would show now, or else the problems
/// on the `explained` line.
pub fn popup(
    editor: &Editor,
    explained: Option<u32>,
    width: usize,
    cx: &gpui::App,
) -> Option<Popup> {
    let menu = editor.context_menu().borrow();
    if let Some(menu) = menu.as_ref().filter(|menu| menu.visible()) {
        let (lines, selected, cut) = match menu {
            CodeContextMenu::Completions(menu) => {
                let completions = menu.completions.borrow();
                let entries = menu.entries.borrow();
                let first = window_start(menu.selected_item, entries.len());
                let line = |entry: &CompletionMenuEntry| {
                    let found = entry.as_match()?;
                    let completion = completions.get(found.candidate_id)?;
                    // Some servers match on text that is not in the label.
                    let start = completion.label.filter_range.start;
                    let positions = found.positions.iter().map(|at| at + start);
                    let positions = positions
                        .filter(|_| found.string == completion.label.filter_text())
                        .collect::<Vec<_>>();
                    let (letter, color) = completion_kind(completion.kind(), cx);
                    let look = Look {
                        color: Some(color),
                        ..Look::default()
                    };
                    let mut line = popup::text(&format!("{letter} "), look);
                    line.extend(popup::label(&completion.label, &positions, cx));
                    Some(line)
                };
                let shown = entries.iter().skip(first).take(MENU_ROWS);
                let lines = shown
                    .map(|entry| line(entry).unwrap_or_default())
                    .collect::<Vec<_>>();
                let cut = entries.len() > MENU_ROWS;
                (lines, menu.selected_item - first, cut)
            }
            CodeContextMenu::CodeActions(menu) => {
                let labels = (0..)
                    .map_while(|index| Some(menu.actions.get(index)?.label()))
                    .collect::<Vec<_>>();
                let first = window_start(menu.selected_item, labels.len());
                let cut = labels.len() > MENU_ROWS;
                let shown = labels.into_iter().skip(first).take(MENU_ROWS);
                let lines = shown
                    .map(|label| popup::text(&label, Look::default()))
                    .collect();
                (lines, menu.selected_item - first, cut)
            }
        };
        return Some(Popup {
            lines: lines.into_iter().map(Line::Text).collect(),
            selected: Some(selected),
            border: cx.theme().colors().text_muted,
            cut,
        });
    }

    let popovers = editor.hover_state.info_popovers.iter();
    let parts = popovers
        .filter_map(|popover| popover.parsed_content.as_ref())
        .map(|content| popup::markdown(&content.read(cx).parsed_markdown_snapshot(), width, cx))
        .filter(|lines| !lines.is_empty())
        .collect::<Vec<_>>();
    let hover = parts.join(&Line::Rule);
    let buffer = editor.buffer().read(cx).snapshot(cx);
    let problems = explained.map_or_else(Vec::new, |row| explain(&buffer, row, width, cx));
    let (border, lines) = match problems.first() {
        // The worst one comes first, in its color.
        Some(Line::Text(worst)) => (worst.first()?.1.color?, problems),
        _ => (cx.theme().colors().text_muted, hover),
    };
    (!lines.is_empty()).then_some(Popup {
        lines,
        selected: None,
        border,
        cut: false,
    })
}

/// The first row to show so that `selected` stays visible.
fn window_start(selected: usize, len: usize) -> usize {
    (selected + 1)
        .saturating_sub(MENU_ROWS)
        .min(len.saturating_sub(1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn menu_scrolls_to_the_selection() {
        assert_eq!(window_start(3, 50), 0);
        assert_eq!(window_start(10, 50), 1);
        assert_eq!(window_start(0, 0), 0);
    }
}
