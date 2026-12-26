//! Errors and warnings from language servers.

use std::{ops::Range, sync::Arc};

use ::lsp::NumberOrString;
use editor::{
    Anchor, DiagnosticRenderer, Editor, EditorSnapshot, display_map::BlockProperties,
    set_diagnostic_renderer,
};
use gpui::{App, AppContext as _, Context, Entity, Hsla, SharedString, WeakEntity, Window};
use language::{BufferId, DiagnosticEntryRef, DiagnosticSeverity, LanguageRegistry, Point};
use markdown::Markdown;
use multi_buffer::{MultiBufferRow, MultiBufferSnapshot};
use theme::ActiveTheme as _;

use crate::{
    app::Root,
    render::popup::{self, Line, Look, with_code, wrap},
};

impl Root {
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
        let row = self.tab().cursor(cx).row;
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
        self.tab().go_to(point, window, cx);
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
pub fn explain(buffer: &MultiBufferSnapshot, row: u32, width: usize, cx: &App) -> Vec<Line> {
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
