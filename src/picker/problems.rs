//! The project's errors and warnings.

use std::collections::BTreeSet;

use gpui::{App, Context, Entity, TaskExt as _};
use language::{Buffer, DiagnosticSeverity, Point};
use project::lsp_store::rust_analyzer_ext::run_flycheck;
use theme::ActiveTheme as _;

use super::{Kind, LIMIT, Match, Picker};
use crate::{
    app::Root,
    features::problems,
    render::popup::{self, Look},
};

impl Root {
    pub fn pick_problem(&mut self, cx: &mut Context<Self>) {
        self.picker = Some(Picker::new(Kind::Problems, Vec::new()));
        self.list_problems(cx);
        // rust-analyzer only checks other files on a save, and an agent does not save in here.
        run_flycheck(self.project.clone(), None, cx).detach_and_log_err(cx);
    }

    /// Fills the list of errors and warnings, if it is open.
    pub fn list_problems(&mut self, cx: &mut Context<Self>) {
        cx.notify();
        let listed = |picker: &Picker| matches!(picker.kind, Kind::Problems);
        if !self.picker.as_ref().is_some_and(listed) {
            return;
        }
        let paths = self
            .project
            .read(cx)
            .diagnostic_summaries(false, cx)
            .filter(|(_, _, summary)| summary.error_count + summary.warning_count > 0)
            .map(|(path, _, _)| path)
            .collect::<BTreeSet<_>>();
        let limited = paths.len() > LIMIT;
        // Only an open file knows where its problems are.
        let buffers = self.project.update(cx, |project, cx| {
            let open = |path| project.open_buffer(path, cx);
            paths.into_iter().take(LIMIT).map(open).collect::<Vec<_>>()
        });
        let listing = cx.spawn(async move |this, cx| {
            let buffers = futures::future::join_all(buffers).await;
            this.update(cx, |this, cx| {
                let mut found = buffers
                    .into_iter()
                    .flatten()
                    .flat_map(|buffer| this.problems(buffer, cx))
                    .collect::<Vec<_>>();
                // Errors first. Files are already in order, and lines within them.
                found.sort_by_key(|(severity, _)| *severity);
                let mut found = found
                    .into_iter()
                    .map(|(_, found)| found)
                    .collect::<Vec<_>>();
                // cargo and rust-analyzer can both report the same one.
                found.dedup_by(|a, b| a.is_same(b));
                if let Some(picker) = this.picker.as_mut().filter(|picker| listed(picker)) {
                    picker.entries = found;
                    picker.limited = limited;
                    picker.stream = None;
                    this.refresh_picker(cx);
                }
            })
            .ok();
        });
        if let Some(picker) = self.picker.as_mut() {
            picker.stream = Some(listing);
        }
    }

    fn problems(&self, buffer: Entity<Buffer>, cx: &App) -> Vec<(DiagnosticSeverity, Match)> {
        let snapshot = buffer.read(cx).snapshot();
        let entries = snapshot
            .diagnostics_in_range::<_, Point>(Point::zero()..snapshot.max_point(), false)
            .filter(|entry| entry.diagnostic.is_primary)
            .collect::<Vec<_>>();
        entries
            .iter()
            .filter(|entry| !problems::is_repeat(entry, &entries))
            .filter_map(|entry| {
                let severity = entry.diagnostic.severity;
                let kind = problems::problem_kind(severity)?;
                let found = self.location(buffer.clone(), entry.range.start, cx)?;
                let message = entry.diagnostic.message.as_str().lines().next()?;
                let color = problems::severity_color(severity, cx.theme().status());
                let mut details = popup::text(&format!("{kind}:"), Look::colored(color));
                details.extend(popup::text(&format!(" {message}"), Look::default()));
                Some((severity, found.with_details(details)))
            })
            .collect()
    }
}
