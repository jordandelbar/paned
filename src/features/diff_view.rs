use std::{collections::BTreeSet, ops::Range, path::PathBuf, sync::Arc};

use buffer_diff::BufferDiff;
use editor::{SelectionEffects, multibuffer_context_lines, scroll::Autoscroll};
use gpui::{App, AppContext as _, Context, Entity, Window};
use language::{Buffer, Capability, DiskState, File, LanguageRegistry, LineEnding, Point};
use multi_buffer::{MultiBuffer, PathKey};
use settings::WorktreeId;
use util::{paths::PathStyle, rel_path::RelPath};

use super::overview::{Overview, Page};
use crate::app::{Root, tabs::Tab};

#[derive(Clone, Debug)]
pub struct DiffInput {
    pub title: Option<String>,
    pub raw: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParsedDiff {
    pub title: Option<String>,
    pub files: Vec<DiffEntry>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiffEntry {
    pub path: String,
    pub old_path: Option<String>,
    pub old_text: Option<String>,
    pub new_text: String,
    /// 0-based row ranges in `new_text` backed by real lines from the unified diff (not gap padding).
    pub present_ranges: Vec<Range<u32>>,
    pub is_deleted: bool,
    pub is_binary: bool,
}

struct DiffFile {
    path: Arc<RelPath>,
    display_name: String,
    is_deleted: bool,
    is_binary: bool,
    worktree_id: WorktreeId,
}

impl File for DiffFile {
    fn as_local(&self) -> Option<&dyn language::LocalFile> {
        None
    }

    fn disk_state(&self) -> DiskState {
        DiskState::Historic {
            was_deleted: self.is_deleted,
        }
    }

    fn path(&self) -> &Arc<RelPath> {
        &self.path
    }

    fn full_path(&self, _: &App) -> PathBuf {
        self.path.as_std_path().to_path_buf()
    }

    fn path_style(&self, _: &App) -> PathStyle {
        PathStyle::local()
    }

    fn file_name<'a>(&'a self, _: &'a App) -> &'a str {
        &self.display_name
    }

    fn worktree_id(&self, _: &App) -> WorktreeId {
        self.worktree_id
    }

    fn to_proto(&self, _: &App) -> language::proto::File {
        unreachable!("read-only diff files are never sent over RPC")
    }

    fn is_private(&self) -> bool {
        false
    }

    fn can_open(&self) -> bool {
        !self.is_binary
    }
}

struct HunkHeader {
    old_start: usize,
    old_count: usize,
    new_start: usize,
    new_count: usize,
}

fn parse_hunk_header(line: &str) -> Option<HunkHeader> {
    let rest = line.strip_prefix("@@ -")?;
    let end = rest.find(" @@")?;
    let coords = &rest[..end];
    let (old_part, new_part) = coords.split_once(" +")?;
    let (old_start, old_count) = parse_range_spec(old_part)?;
    let (new_start, new_count) = parse_range_spec(new_part)?;
    Some(HunkHeader {
        old_start,
        old_count,
        new_start,
        new_count,
    })
}

fn parse_range_spec(spec: &str) -> Option<(usize, usize)> {
    match spec.split_once(',') {
        Some((start, count)) => Some((start.parse().ok()?, count.parse().ok()?)),
        None => Some((spec.parse().ok()?, 1)),
    }
}

/// Strips standard git/jj `a/` or `b/` prefixes and optional timestamps/quotes from diff paths.
fn clean_diff_path(raw: &str) -> Option<String> {
    let raw = raw.split('\t').next().unwrap_or(raw).trim();
    if raw == "/dev/null" || raw.is_empty() {
        return None;
    }
    let unquoted = if raw.starts_with('"') && raw.ends_with('"') && raw.len() >= 2 {
        unescape_c_path(&raw[1..raw.len() - 1])
    } else {
        raw.to_string()
    };
    let stripped = unquoted
        .strip_prefix("a/")
        .or_else(|| unquoted.strip_prefix("b/"))
        .unwrap_or(&unquoted);
    let cleaned = stripped.trim_start_matches("./");
    if cleaned.is_empty() {
        None
    } else {
        Some(cleaned.to_string())
    }
}

fn unescape_c_path(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] != b'\\' {
            out.push(bytes[i]);
            i += 1;
            continue;
        }
        i += 1;
        if i >= bytes.len() {
            out.push(b'\\');
            break;
        }
        match bytes[i] {
            b'a' => {
                out.push(0x07);
                i += 1;
            }
            b'b' => {
                out.push(0x08);
                i += 1;
            }
            b'f' => {
                out.push(0x0c);
                i += 1;
            }
            b'n' => {
                out.push(b'\n');
                i += 1;
            }
            b'r' => {
                out.push(b'\r');
                i += 1;
            }
            b't' => {
                out.push(b'\t');
                i += 1;
            }
            b'v' => {
                out.push(0x0b);
                i += 1;
            }
            b'"' => {
                out.push(b'"');
                i += 1;
            }
            b'\\' => {
                out.push(b'\\');
                i += 1;
            }
            b'0'..=b'7' => {
                // Git encodes non-ASCII bytes as 3-digit octal sequences (e.g. `\303\251` -> `é`).
                let mut value: u32 = 0;
                let mut digits = 0;
                while digits < 3 && i < bytes.len() && (b'0'..=b'7').contains(&bytes[i]) {
                    value = value * 8 + u32::from(bytes[i] - b'0');
                    i += 1;
                    digits += 1;
                }
                if value <= u32::from(u8::MAX) {
                    out.push(value as u8);
                } else {
                    out.extend_from_slice(&bytes[i - digits - 1..i]);
                }
            }
            other => {
                out.push(b'\\');
                out.push(other);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn short_id(s: &str) -> String {
    s.chars().take(8).collect()
}

/// Extracts a short default title from `git show` or `jj show --git` preamble lines.
fn infer_title(preamble: &[&str]) -> Option<String> {
    let mut id: Option<String> = None;
    let mut subject: Option<String> = None;
    let mut saw_blank_after_headers = false;
    for &line in preamble {
        let trimmed = line.trim();
        if let Some(rest) = line.strip_prefix("commit ") {
            if id.is_none() {
                let sha = rest.split_whitespace().next().unwrap_or("");
                if sha.chars().count() >= 7 {
                    id = Some(short_id(sha));
                }
            }
        } else if let Some(rest) = line.strip_prefix("Change ID:") {
            let change = rest.split_whitespace().next().unwrap_or("");
            if !change.is_empty() {
                id = Some(short_id(change));
            }
        } else if id.is_none()
            && let Some(rest) = line.strip_prefix("Commit ID:")
        {
            let sha = rest.split_whitespace().next().unwrap_or("");
            if !sha.is_empty() {
                id = Some(short_id(sha));
            }
        } else if trimmed.is_empty() {
            if id.is_some() {
                saw_blank_after_headers = true;
            }
        } else if saw_blank_after_headers
            && subject.is_none()
            && (line.starts_with("    ") || !line.contains(':'))
        {
            subject = Some(trimmed.to_string());
        }
    }
    match (id, subject) {
        (Some(id), Some(subject)) => Some(format!("{id} {subject}")),
        (Some(id), None) => Some(id),
        (None, Some(subject)) => Some(subject),
        (None, None) => None,
    }
}

struct FileBuilder {
    old_path: Option<String>,
    new_path: Option<String>,
    is_new: bool,
    is_deleted: bool,
    is_binary: bool,
    is_combined: bool,
    has_combined_hunks: bool,
    old_lines: Vec<String>,
    new_lines: Vec<String>,
    present_ranges: Vec<Range<u32>>,
    has_hunks: bool,
    old_trailing_newline: bool,
    new_trailing_newline: bool,
}

impl FileBuilder {
    fn new() -> Self {
        Self {
            old_path: None,
            new_path: None,
            is_new: false,
            is_deleted: false,
            is_binary: false,
            is_combined: false,
            has_combined_hunks: false,
            old_lines: Vec::new(),
            new_lines: Vec::new(),
            present_ranges: Vec::new(),
            has_hunks: false,
            old_trailing_newline: true,
            new_trailing_newline: true,
        }
    }

    fn finish(self) -> Option<DiffEntry> {
        let path = self.new_path.clone().or_else(|| self.old_path.clone())?;
        if self.is_binary {
            return Some(DiffEntry {
                path,
                old_path: self.old_path,
                old_text: None,
                new_text: "(binary file not shown)\n".into(),
                present_ranges: Vec::new(),
                is_deleted: self.is_deleted,
                is_binary: true,
            });
        }
        if self.is_combined && !self.has_hunks {
            return Some(DiffEntry {
                path,
                old_path: self.old_path,
                old_text: None,
                new_text: "(merge diff not supported; use git show -m)\n".into(),
                present_ranges: Vec::new(),
                is_deleted: self.is_deleted,
                is_binary: true,
            });
        }
        if !self.has_hunks {
            let note = match (&self.old_path, &self.new_path) {
                (Some(old), Some(new)) if old != new => {
                    format!("(renamed from {old} with no content changes)\n")
                }
                _ if self.is_new => "(empty new file)\n".into(),
                _ if self.is_deleted => "(empty deleted file)\n".into(),
                _ => "(no text changes)\n".into(),
            };
            return Some(DiffEntry {
                path,
                old_path: self.old_path,
                old_text: None,
                new_text: note,
                present_ranges: Vec::new(),
                is_deleted: self.is_deleted,
                is_binary: true,
            });
        }

        let join = |lines: &[String], trailing_newline: bool| {
            let mut text = lines.join("\n");
            if trailing_newline && !lines.is_empty() {
                text.push('\n');
            }
            text
        };
        let old_text = if self.is_new {
            None
        } else {
            Some(join(&self.old_lines, self.old_trailing_newline))
        };
        let new_text = if self.is_deleted {
            String::new()
        } else {
            join(&self.new_lines, self.new_trailing_newline)
        };
        Some(DiffEntry {
            path,
            old_path: self.old_path,
            old_text,
            new_text,
            present_ranges: self.present_ranges,
            is_deleted: self.is_deleted,
            is_binary: false,
        })
    }
}

/// Parses a standard unified diff (from `git show`, `jj show --git`, `diff -u`, `gh pr diff`, etc.).
pub fn parse_unified_diff(input: &str) -> ParsedDiff {
    let lines: Vec<&str> = input.lines().collect();
    let mut preamble = Vec::new();
    let mut files = Vec::new();
    let mut current: Option<FileBuilder> = None;
    let mut in_hunk = false;
    let mut hunk_old_left = 0usize;
    let mut hunk_new_left = 0usize;
    let mut hunk_new_start_row = 0u32;
    let mut last_line_kind: Option<char> = None;

    let flush_hunk = |builder: &mut FileBuilder, hunk_new_start_row: u32| {
        let end_row = builder.new_lines.len() as u32;
        if end_row > hunk_new_start_row || builder.is_deleted {
            builder.present_ranges.push(hunk_new_start_row..end_row);
        } else {
            // Pure deletion hunk inside a file: keep the anchor row present.
            builder
                .present_ranges
                .push(hunk_new_start_row..hunk_new_start_row);
        }
    };

    let mut i = 0;
    while i < lines.len() {
        let line = lines[i];

        if in_hunk
            && (hunk_old_left > 0 || hunk_new_left > 0)
            && let Some(builder) = current.as_mut()
        {
            if let Some(rest) = line.strip_prefix(' ') {
                builder.old_lines.push(rest.to_string());
                builder.new_lines.push(rest.to_string());
                hunk_old_left = hunk_old_left.saturating_sub(1);
                hunk_new_left = hunk_new_left.saturating_sub(1);
                last_line_kind = Some(' ');
                i += 1;
                continue;
            } else if let Some(rest) = line.strip_prefix('-') {
                builder.old_lines.push(rest.to_string());
                hunk_old_left = hunk_old_left.saturating_sub(1);
                last_line_kind = Some('-');
                i += 1;
                continue;
            } else if let Some(rest) = line.strip_prefix('+') {
                builder.new_lines.push(rest.to_string());
                hunk_new_left = hunk_new_left.saturating_sub(1);
                last_line_kind = Some('+');
                i += 1;
                continue;
            } else if line.is_empty() {
                // Some diff generators strip the leading space on blank context lines.
                builder.old_lines.push(String::new());
                builder.new_lines.push(String::new());
                hunk_old_left = hunk_old_left.saturating_sub(1);
                hunk_new_left = hunk_new_left.saturating_sub(1);
                last_line_kind = Some(' ');
                i += 1;
                continue;
            } else if line.starts_with(r"\ ") {
                match last_line_kind {
                    Some('-') => builder.old_trailing_newline = false,
                    Some('+') => builder.new_trailing_newline = false,
                    Some(' ') => {
                        builder.old_trailing_newline = false;
                        builder.new_trailing_newline = false;
                    }
                    _ => {}
                }
                i += 1;
                continue;
            }
        }

        if in_hunk && line.starts_with(r"\ ") {
            if let Some(builder) = current.as_mut() {
                match last_line_kind {
                    Some('-') => builder.old_trailing_newline = false,
                    Some('+') => builder.new_trailing_newline = false,
                    Some(' ') => {
                        builder.old_trailing_newline = false;
                        builder.new_trailing_newline = false;
                    }
                    _ => {}
                }
            }
            i += 1;
            continue;
        }

        if in_hunk {
            if let Some(builder) = current.as_mut() {
                flush_hunk(builder, hunk_new_start_row);
            }
            in_hunk = false;
            last_line_kind = None;
        }

        if line.starts_with("diff --git ") {
            if let Some(prev) = current.take().and_then(FileBuilder::finish) {
                files.push(prev);
            }
            let mut builder = FileBuilder::new();
            if let Some((old_p, new_p)) = parse_git_diff_header(line) {
                builder.old_path = old_p;
                builder.new_path = new_p;
            }
            current = Some(builder);
            i += 1;
            continue;
        }

        if let Some(rest) = line
            .strip_prefix("diff --cc ")
            .or_else(|| line.strip_prefix("diff --combined "))
        {
            if let Some(prev) = current.take().and_then(FileBuilder::finish) {
                files.push(prev);
            }
            let mut builder = FileBuilder::new();
            builder.is_combined = true;
            let path = clean_diff_path(rest);
            builder.old_path = path.clone();
            builder.new_path = path;
            current = Some(builder);
            i += 1;
            continue;
        }

        // Plain `diff -u` without a preceding `diff --git` line (skip inside combined hunks).
        let in_combined_body = current
            .as_ref()
            .is_some_and(|builder| builder.has_combined_hunks);
        if !in_combined_body
            && line.starts_with("--- ")
            && lines
                .get(i + 1)
                .is_some_and(|next| next.starts_with("+++ "))
        {
            let needs_new = current
                .as_ref()
                .is_none_or(|builder| builder.has_hunks || builder.is_binary);
            if needs_new {
                if let Some(prev) = current.take().and_then(FileBuilder::finish) {
                    files.push(prev);
                }
                current = Some(FileBuilder::new());
            }
            let builder = current.as_mut().expect("builder just initialized");
            let old_raw = &line[4..];
            let new_raw = &lines[i + 1][4..];
            let old_clean = clean_diff_path(old_raw);
            let new_clean = clean_diff_path(new_raw);
            if old_clean.is_none() {
                builder.is_new = true;
            } else {
                builder.old_path = old_clean;
            }
            if new_clean.is_none() {
                builder.is_deleted = true;
            } else {
                builder.new_path = new_clean;
            }
            i += 2;
            continue;
        }

        if let Some(builder) = current.as_mut() {
            if line.starts_with("@@@ ") {
                builder.is_combined = true;
                builder.has_combined_hunks = true;
                i += 1;
                continue;
            }
            if let Some(header) = parse_hunk_header(line) {
                let target_old = if header.old_count == 0 {
                    header.old_start
                } else {
                    header.old_start.saturating_sub(1)
                };
                let target_new = if header.new_count == 0 {
                    header.new_start
                } else {
                    header.new_start.saturating_sub(1)
                };
                while builder.old_lines.len() < target_old {
                    builder.old_lines.push(String::new());
                }
                while builder.new_lines.len() < target_new {
                    builder.new_lines.push(String::new());
                }
                builder.has_hunks = true;
                hunk_new_start_row = builder.new_lines.len() as u32;
                hunk_old_left = header.old_count;
                hunk_new_left = header.new_count;
                in_hunk = true;
                last_line_kind = None;
                i += 1;
                continue;
            }

            if let Some(from) = line.strip_prefix("rename from ") {
                builder.old_path = clean_diff_path(from);
            } else if let Some(to) = line.strip_prefix("rename to ") {
                builder.new_path = clean_diff_path(to);
            } else if line.starts_with("new file mode ") {
                builder.is_new = true;
            } else if line.starts_with("deleted file mode ") {
                builder.is_deleted = true;
            } else if line.starts_with("Binary files ") || line == "GIT binary patch" {
                builder.is_binary = true;
            }
        } else {
            preamble.push(line);
        }

        i += 1;
    }

    if in_hunk && let Some(builder) = current.as_mut() {
        flush_hunk(builder, hunk_new_start_row);
    }
    if let Some(prev) = current.take().and_then(FileBuilder::finish) {
        files.push(prev);
    }

    ParsedDiff {
        title: infer_title(&preamble),
        files,
    }
}

fn parse_git_diff_header(line: &str) -> Option<(Option<String>, Option<String>)> {
    let rest = line.strip_prefix("diff --git ")?.trim();
    let (left, right) = split_git_diff_paths(rest)?;
    Some((clean_diff_path(left), clean_diff_path(right)))
}

fn split_git_diff_paths(rest: &str) -> Option<(&str, &str)> {
    if rest.starts_with('"') {
        let bytes = rest.as_bytes();
        let mut i = 1;
        while i < bytes.len() {
            if bytes[i] == b'\\' {
                i += 2;
                continue;
            }
            if bytes[i] == b'"' {
                let left = &rest[..=i];
                let right = rest[i + 1..].trim_start();
                return (!right.is_empty()).then_some((left, right));
            }
            i += 1;
        }
        return None;
    }
    if let Some(idx) = rest.find(" \"b/") {
        return Some((&rest[..idx], &rest[idx + 1..]));
    }
    if let Some(idx) = rest.find(" b/") {
        return Some((&rest[..idx], &rest[idx + 1..]));
    }
    let mut parts = rest.split_whitespace();
    let left = parts.next()?;
    let right = parts.next()?;
    Some((left, right))
}

fn rel_path_from_str(path: &str) -> Arc<RelPath> {
    let normalized = path.trim_start_matches('/').replace('\\', "/");
    RelPath::from_unix_str(&normalized)
        .map(Arc::from)
        .unwrap_or_else(|_| RelPath::empty().into())
}

fn excerpt_ranges_for_entry(
    entry: &DiffEntry,
    buffer: &Entity<Buffer>,
    diff: &Entity<BufferDiff>,
    context: u32,
    cx: &App,
) -> Vec<Range<Point>> {
    let snapshot = buffer.read(cx).snapshot();
    if entry.is_binary {
        return vec![Point::zero()..snapshot.max_point()];
    }
    let diff_snapshot = diff.read(cx).snapshot(cx);
    let hunks: Vec<Range<Point>> = diff_snapshot
        .hunks(&snapshot)
        .map(|hunk| hunk.range)
        .collect();
    if hunks.is_empty() {
        return vec![Point::zero()..snapshot.max_point()];
    }
    let max_row = snapshot.max_point().row;
    let mut ranges = Vec::with_capacity(hunks.len());
    for hunk in hunks {
        // Clamp context expansion to the real lines present in the unified diff so
        // inter-hunk gap padding never leaks into the view.
        let bounds = entry
            .present_ranges
            .iter()
            .find(|present| hunk.start.row >= present.start && hunk.start.row <= present.end)
            .cloned()
            .unwrap_or(0..max_row.saturating_add(1));
        let start_row = hunk
            .start
            .row
            .saturating_sub(context)
            .max(bounds.start)
            .min(max_row);
        let end_limit = bounds.end.saturating_sub(1).min(max_row);
        let end_row = if entry.is_deleted {
            0
        } else {
            hunk.end
                .row
                .saturating_add(context)
                .min(end_limit)
                .max(start_row)
        };
        let end_col = if entry.is_deleted {
            0
        } else {
            snapshot.line_len(end_row)
        };
        ranges.push(Point::new(start_row, 0)..Point::new(end_row, end_col));
    }
    ranges
}

impl Root {
    pub fn show_diff(&mut self, input: DiffInput, cx: &mut Context<Self>) {
        self.diff_generation = self.diff_generation.wrapping_add(1);
        let generation = self.diff_generation;
        let parsed = parse_unified_diff(&input.raw);
        if parsed.files.is_empty() {
            self.notice = "empty diff".into();
            cx.notify();
            return;
        }
        let title = input
            .title
            .filter(|t| !t.trim().is_empty())
            .or(parsed.title);
        let languages = self.project.read(cx).languages().clone();
        let worktree_id = self
            .project
            .read(cx)
            .worktrees(cx)
            .next()
            .map(|worktree| worktree.read(cx).id())
            .unwrap_or_else(|| WorktreeId::from_usize(0));
        let entries = parsed.files;

        let built = cx.spawn(async move |_, cx| {
            let mut built = Vec::with_capacity(entries.len());
            for entry in entries {
                if let Some(item) = build_diff_item(entry, &languages, worktree_id, cx).await {
                    built.push(item);
                }
            }
            built
        });

        self.after(built, cx, move |this, items, window, cx| {
            if this.diff_generation != generation {
                return;
            }
            this.fill_diff(title, items, window, cx);
            cx.notify();
        })
        .detach();
    }

    fn fill_diff(
        &mut self,
        title: Option<String>,
        items: Vec<(DiffEntry, Entity<Buffer>, Entity<BufferDiff>)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if items.is_empty() {
            self.notice = "empty diff".into();
            return;
        }
        let open = self
            .tabs
            .iter()
            .position(|tab| tab.overview.as_ref().is_some_and(|page| page.is_diff()));

        let page = open
            .and_then(|index| self.tabs.iter().nth(index)?.overview.as_ref())
            .map(|overview| overview.page())
            .unwrap_or_else(|| {
                cx.new(|cx| {
                    let mut page = MultiBuffer::new(Capability::ReadOnly);
                    page.set_all_diff_hunks_expanded(cx);
                    page
                })
            });

        let context = multibuffer_context_lines(cx);
        let old_files = open
            .and_then(|index| self.tabs.iter().nth(index)?.overview.as_ref())
            .map(|overview| overview.files().cloned().collect::<Vec<_>>())
            .unwrap_or_default();

        let shown = page.update(cx, |page, cx| {
            if !old_files.is_empty() {
                page.remove_excerpts_for_paths(old_files, cx);
            }
            let mut shown = BTreeSet::new();
            for (index, (entry, buffer, diff)) in items.into_iter().enumerate() {
                let ranges = excerpt_ranges_for_entry(&entry, &buffer, &diff, context, cx);
                if ranges.is_empty() {
                    continue;
                }
                let rel = rel_path_from_str(&entry.path);
                let key = PathKey::with_sort_prefix(index as u64, rel);
                // Excerpt ranges already include context clamped to real diff lines.
                page.set_excerpts_for_path(key.clone(), buffer, ranges, 0, cx);
                page.add_diff(diff, cx);
                shown.insert(key);
            }
            page.set_all_diff_hunks_expanded(cx);
            shown
        });

        let kind = Page::Diff { title };
        match open {
            Some(index) => {
                self.tabs.activate(index);
                if let Some(overview) = &mut self.tabs.current_mut().overview {
                    overview.replace_files(shown, kind);
                }
                self.tab().editor.update(cx, |editor, cx| {
                    let start = Point::zero();
                    editor.change_selections(
                        SelectionEffects::scroll(Autoscroll::top()),
                        window,
                        cx,
                        |selections| selections.select_ranges([start..start]),
                    );
                });
            }
            None => {
                let overview = Overview::read_only(kind, page, shown);
                let tab = Tab::overview(self.project.clone(), overview, window, cx);
                self.tabs.open(tab, cx);
            }
        }
        self.focus_active(window, cx);
    }
}

async fn build_diff_item(
    entry: DiffEntry,
    languages: &Arc<LanguageRegistry>,
    worktree_id: WorktreeId,
    cx: &mut gpui::AsyncApp,
) -> Option<(DiffEntry, Entity<Buffer>, Entity<BufferDiff>)> {
    let rel_path = rel_path_from_str(&entry.path);
    let display_name = rel_path
        .file_name()
        .map(str::to_string)
        .unwrap_or_else(|| entry.path.clone());
    let file: Arc<dyn File> = Arc::new(DiffFile {
        path: rel_path,
        display_name,
        is_deleted: entry.is_deleted,
        is_binary: entry.is_binary,
        worktree_id,
    });

    let mut new_text = entry.new_text.clone();
    LineEnding::normalize(&mut new_text);
    let language_id = cx.update(|_| languages.language_for_file_path(file.path().as_std_path()));
    let language = match language_id {
        Some(id) => languages.load_language(id).await.ok().and_then(Result::ok),
        None => None,
    };

    let buffer = cx.new(|cx| {
        let mut buffer = Buffer::local(new_text, cx);
        buffer.file_updated(file, cx);
        buffer.set_capability(Capability::ReadOnly, cx);
        buffer.set_language_registry(languages.clone());
        buffer.set_language(language.clone(), cx);
        buffer
    });

    let diff = if entry.is_binary {
        let snapshot = buffer.read_with(cx, |buffer, _| buffer.snapshot());
        cx.new(|cx| {
            BufferDiff::new_unchanged(&snapshot.text, language, Some(languages.clone()), cx)
        })
    } else {
        let mut old_text = entry.old_text.clone();
        if let Some(old) = &mut old_text {
            LineEnding::normalize(old);
        }
        let snapshot = buffer.read_with(cx, |buffer, _| buffer.snapshot());
        let diff =
            cx.new(|cx| BufferDiff::new(&snapshot.text, language, Some(languages.clone()), cx));
        let task = diff.update(cx, |diff, cx| {
            diff.set_base_text(
                old_text.map(|text| Arc::from(text.as_str())),
                snapshot.text.clone(),
                cx,
            )
        });
        task.await;
        diff
    };

    Some((entry, buffer, diff))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_git_show_with_multiple_hunks_and_line_numbers() {
        let patch = "\
commit 7974aa991234567890abcdef
Author: Jordan <jordan@example.com>
Date:   Tue Dec 29 23:15:16 2026 +0100

    feat: highlight changed words

diff --git a/src/lib.rs b/src/lib.rs
index 1111111..2222222 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -1,3 +1,3 @@
 fn alpha() {
-    let x: usize = 1;
+    let x: u32 = 1;
 }
@@ -20,3 +20,4 @@
 fn beta() {
     old();
+    added();
 }
";
        let parsed = parse_unified_diff(patch);
        assert_eq!(
            parsed.title.as_deref(),
            Some("7974aa99 feat: highlight changed words")
        );
        assert_eq!(parsed.files.len(), 1);
        let file = &parsed.files[0];
        assert_eq!(file.path, "src/lib.rs");
        assert!(!file.is_deleted);
        assert!(!file.is_binary);
        assert_eq!(file.present_ranges, vec![0..3, 19..23]);
        let new_lines: Vec<&str> = file.new_text.lines().collect();
        assert_eq!(new_lines[1], "    let x: u32 = 1;");
        assert_eq!(new_lines[19], "fn beta() {");
        assert_eq!(new_lines[21], "    added();");
        let old_lines: Vec<&str> = file.old_text.as_deref().unwrap().lines().collect();
        assert_eq!(old_lines[1], "    let x: usize = 1;");
        assert_eq!(old_lines[19], "fn beta() {");
    }

    #[test]
    fn parses_new_deleted_and_binary_files() {
        let patch = "\
Change ID: lyyuvnuwxyz
Commit ID: 7974aa99abc

    add and remove files

diff --git a/new.rs b/new.rs
new file mode 100644
--- /dev/null
+++ b/new.rs
@@ -0,0 +1,2 @@
+fn hello() {}
+fn world() {}
diff --git a/gone.rs b/gone.rs
deleted file mode 100644
--- a/gone.rs
+++ /dev/null
@@ -1,2 +0,0 @@
-let a = 1;
-let b = 2;
diff --git a/img.png b/img.png
Binary files a/img.png and b/img.png differ
";
        let parsed = parse_unified_diff(patch);
        assert_eq!(
            parsed.title.as_deref(),
            Some("lyyuvnuw add and remove files")
        );
        assert_eq!(parsed.files.len(), 3);

        assert_eq!(parsed.files[0].path, "new.rs");
        assert!(parsed.files[0].old_text.is_none());
        assert_eq!(parsed.files[0].new_text, "fn hello() {}\nfn world() {}\n");

        assert_eq!(parsed.files[1].path, "gone.rs");
        assert!(parsed.files[1].is_deleted);
        assert_eq!(
            parsed.files[1].old_text.as_deref(),
            Some("let a = 1;\nlet b = 2;\n")
        );
        assert_eq!(parsed.files[1].new_text, "");

        assert_eq!(parsed.files[2].path, "img.png");
        assert!(parsed.files[2].is_binary);
    }

    #[test]
    fn parses_pure_insertion_and_deletion_hunks_with_zero_counts() {
        let patch = "\
--- a/a.txt
+++ b/a.txt
@@ -10,0 +11,2 @@
+inserted1
+inserted2
@@ -15,2 +18,0 @@
-removed1
-removed2
";
        let parsed = parse_unified_diff(patch);
        assert_eq!(parsed.files.len(), 1);
        let file = &parsed.files[0];
        let new_lines: Vec<&str> = file.new_text.lines().collect();
        let old_lines: Vec<&str> = file.old_text.as_deref().unwrap().lines().collect();
        assert_eq!(new_lines[10], "inserted1");
        assert_eq!(new_lines[11], "inserted2");
        assert_eq!(old_lines[14], "removed1");
        assert_eq!(old_lines[15], "removed2");
        assert_eq!(file.present_ranges, vec![10..12, 18..18]);
    }

    #[test]
    fn infer_title_handles_multibyte_utf8_ids_without_panicking() {
        let patch = "\
commit aaaaaaaé note
Author: Test <test@example.com>

    subject line

diff --git a/a.txt b/a.txt
--- a/a.txt
+++ b/a.txt
@@ -1 +1 @@
-old
+new
";
        let parsed = parse_unified_diff(patch);
        assert_eq!(parsed.title.as_deref(), Some("aaaaaaaé subject line"));

        let jj_patch = "\
Change ID: aaaaaaaérest
Commit ID: bbbbbbbérest

    jj subject

diff --git a/a.txt b/a.txt
--- a/a.txt
+++ b/a.txt
@@ -1 +1 @@
-old
+new
";
        let jj_parsed = parse_unified_diff(jj_patch);
        assert_eq!(jj_parsed.title.as_deref(), Some("aaaaaaaé jj subject"));
    }

    #[test]
    fn decodes_git_octal_quoted_non_ascii_paths() {
        let patch = r#"diff --git "a/caf\303\251.txt" "b/caf\303\251.txt"
index 1111111..2222222 100644
--- "a/caf\303\251.txt"
+++ "b/caf\303\251.txt"
@@ -1 +1 @@
-old
+new
diff --git a/old.txt "b/my caf\303\251.txt"
rename from old.txt
rename to "my caf\303\251.txt"
"#;
        let parsed = parse_unified_diff(patch);
        assert_eq!(parsed.files.len(), 2);
        assert_eq!(parsed.files[0].path, "café.txt");
        assert_eq!(parsed.files[0].old_path.as_deref(), Some("café.txt"));
        assert_eq!(parsed.files[1].path, "my café.txt");
        assert_eq!(parsed.files[1].old_path.as_deref(), Some("old.txt"));
    }

    #[test]
    fn reports_combined_merge_diffs_as_unsupported() {
        let patch = "\
commit 1234567890abcdef
Merge: 1111111 2222222
Author: Test <test@example.com>

    Merge branch 'feature'

diff --cc conflict.txt
index 1111111,2222222..3333333
--- a/conflict.txt
+++ b/conflict.txt
@@@ -1,3 -1,3 +1,3 @@@
  keep
- left
 -right
++resolved
  end
";
        let parsed = parse_unified_diff(patch);
        assert_eq!(parsed.files.len(), 1);
        assert_eq!(parsed.files[0].path, "conflict.txt");
        assert!(
            parsed.files[0]
                .new_text
                .contains("merge diff not supported")
        );
        assert!(!parsed.files[0].new_text.contains("no text changes"));
    }
}
