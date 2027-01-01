mod find;
mod fork;
mod questions;

use std::{
    ops::Range,
    path::{Path, PathBuf},
    time::Duration,
};

use anyhow::{Context as _, Result, bail};
use editor::ToPoint as _;
use futures::future::{Either, select};
use gpui::{App, AppContext as _, ClipboardItem, Context, Entity, Window};
use language::{Buffer, BufferId, Point, ToPoint as _};
use multi_buffer::{Anchor, MultiBufferRow, MultiBufferSnapshot};
use serde::{Deserialize, Serialize};

pub use questions::SavedThread;

use super::{
    files::{FileIdentity, FilePath},
    navigation::path_of,
    problems,
    session::SavedComment,
};
use crate::{
    app::{
        Root,
        prompt::{Prompt, PromptKind},
        tabs::Tab,
    },
    multiplexer::{self, AgentTerminal, Multiplexer, Scope},
    picker::{Kind, Match, Picker, Target},
    render::popup::{self, Look},
    zed::mode::Keys,
};

/// Longer selections are only named, as the agent can read the file.
const MAX_LINES: u32 = 12;
/// Sending normally takes under a second.
const SLOW: Duration = Duration::from_secs(2);

#[derive(Clone)]
pub struct Comment {
    buffer: Entity<Buffer>,
    path: FilePath,
    range: Range<language::Anchor>,
    /// The old text, for a comment on lines that are gone. `range` is then where they were.
    removed: Option<String>,
    /// Where those are in the old text, which has no id yet if the comment is from an earlier session.
    /// A deleted line and its replacement share a live anchor but have distinct diff buffers.
    deleted: Option<(Option<BufferId>, Range<u32>)>,
    /// Diff title when commenting on a read-only historic diff view.
    context: Option<String>,
    /// What was said about these lines before, for the agent that gets the comment.
    discussion: Option<Discussion>,
    text: String,
    /// Where it was in unsaved edits that are not back yet, as the file is not open. `range` is only
    /// a guess until then.
    place: Option<SavedComment>,
}

/// What a comment would be about.
struct Selected {
    buffer: Entity<Buffer>,
    rows: Range<u32>,
    removed: Option<String>,
    deleted: Option<(BufferId, Range<u32>)>,
}

/// A copy, as discussions can go on after the comment is written.
#[derive(Clone)]
struct Discussion {
    /// Of the last questions in it, so that one with a later question is not resolved.
    ids: Vec<String>,
    text: String,
}

impl Comment {
    fn saved(&self, cx: &App) -> SavedComment {
        let rows = self.rows(cx);
        let said = self.discussion.as_ref();
        let said_ids = said.map_or_else(Vec::new, |said| said.ids.clone());
        if let Some(place) = &self.place {
            return SavedComment {
                discussion: said.map(|said| said.text.clone()),
                discussion_ids: said_ids,
                text: self.text.clone(),
                ..place.clone()
            };
        }
        SavedComment {
            path: self.path.to_path_buf(),
            first_row: rows.start,
            last_row: rows.end - 1,
            line: line_text(self.buffer.read(cx), rows.start),
            removed: self.removed.clone(),
            removed_row: self.deleted.as_ref().map(|(_, rows)| rows.start),
            discussion: said.map(|said| said.text.clone()),
            discussion_ids: said_ids,
            text: self.text.clone(),
        }
    }

    /// `waits` is whether the file has unsaved edits that are not back yet.
    fn restored(saved: &SavedComment, buffer: Entity<Buffer>, waits: bool, cx: &App) -> Self {
        Self {
            range: saved_range(saved, buffer.read(cx)),
            buffer,
            place: waits.then(|| saved.clone()),
            path: saved.path.clone().into(),
            removed: saved.removed.clone(),
            deleted: saved
                .removed_row
                .zip(saved.removed.as_ref())
                .map(|(row, removed)| {
                    let count = removed.split('\n').count() as u32;
                    (None, row..row.saturating_add(count))
                }),
            context: None,
            discussion: saved.discussion.clone().map(|text| Discussion {
                ids: saved.discussion_ids.clone(),
                text,
            }),
            text: saved.text.clone(),
        }
    }

    fn rows(&self, cx: &App) -> Range<u32> {
        let buffer = self.buffer.read(cx);
        let start = self.range.start.to_point(buffer).row;
        let end = self.range.end.to_point(buffer).row;
        // Rewriting all of the text can leave the ends in the wrong order.
        start.min(end)..start.max(end) + 1
    }

    fn location(&self, cx: &App) -> (BufferId, Range<u32>) {
        match &self.deleted {
            Some((Some(file), rows)) => (*file, rows.clone()),
            _ => (self.buffer.read(cx).remote_id(), self.rows(cx)),
        }
    }

    /// Where the removed lines are in the old text of this page. None if that has something else
    /// there, as after a commit or in a diff with another one.
    fn removed_on(&self, page: &MultiBufferSnapshot, cx: &App) -> Option<(BufferId, Range<u32>)> {
        let (removed, (_, rows)) = (self.removed.as_ref()?, self.deleted.as_ref()?);
        let file = self.buffer.read(cx).remote_id();
        let old = page.diff_for_buffer_id(file)?.base_text();
        let last = rows.end.checked_sub(1)?;
        if last > old.max_point().row {
            return None;
        }
        let lines = Point::new(rows.start, 0)..Point::new(last, old.line_len(last));
        let same = old.text_for_range(lines).collect::<String>() == *removed;
        same.then(|| (old.remote_id(), rows.clone()))
    }

    /// How many lines it is about, if those are around all of the selected ones. A removed line and its
    /// replacement are at the same place in the file, but have comments of their own.
    fn around(&self, selected: &Selected, page: &MultiBufferSnapshot, cx: &App) -> Option<usize> {
        if self.buffer != selected.buffer {
            return None;
        }
        let encloses =
            |at: &Range<u32>, rows: &Range<u32>| at.start <= rows.start && rows.end <= at.end;
        let live = self.rows(cx);
        match (&self.removed, &selected.removed) {
            (None, None) => encloses(&live, &selected.rows).then_some(live.len()),
            (Some(removed), Some(lines)) => match (self.removed_on(page, cx), &selected.deleted) {
                (Some((file, at)), Some((other, rows))) if file == *other => {
                    encloses(&at, rows).then_some(at.len())
                }
                // The old text has changed, so only the lines themselves can tell.
                _ => {
                    let has_lines = format!("\n{removed}\n").contains(&format!("\n{lines}\n"));
                    (encloses(&live, &selected.rows) && has_lines)
                        .then(|| removed.split('\n').count())
                }
            },
            _ => None,
        }
    }

    fn describe(&self, folder: &Path, label: &str, cx: &App) -> String {
        let buffer = self.buffer.read(cx).snapshot();
        let rows = self.rows(cx);
        let path = self.path.strip_prefix(folder).unwrap_or(&self.path);
        let mut text = format!("{}:{}", path.display(), rows.start + 1);
        if self.removed.is_none() && rows.len() > 1 {
            text += &format!("-{}", rows.end);
        }
        if let Some(context) = &self.context {
            text += &format!(" (in diff: {context})");
        }
        let said = self.discussion.as_ref();
        let said = said.map_or_else(String::new, |said| format!("{}\n", said.text));
        if let Some(removed) = &self.removed {
            let comment = &self.text;
            return format!("{text}, removed here:\n```\n{removed}\n```\n{said}{label}: {comment}");
        }
        let last = rows.end - 1;
        let whole = Point::new(rows.start, 0)..Point::new(last, buffer.line_len(last));
        if rows.len() as u32 <= MAX_LINES {
            text += "\n```\n";
            text.extend(buffer.text_for_range(whole.clone()));
            text += "\n```";
        }
        for entry in buffer.diagnostics_in_range::<_, Point>(whole, false) {
            if entry.diagnostic.is_primary
                && let Some(kind) = problems::problem_kind(entry.diagnostic.severity)
            {
                text += &format!("\n{kind}: {}", entry.diagnostic.message);
            }
        }
        format!("{text}\n{said}{label}: {}", self.text)
    }
}

pub struct ShownComment {
    pub file: BufferId,
    pub rows: Range<u32>,
    /// Beside the code. Empty if another discussion there already says it.
    pub text: String,
    /// Empty for an ordinary comment.
    pub discussion: Vec<questions::Message>,
    /// Shown where the answer will be.
    pub waiting: Option<String>,
    pub resolved: bool,
    pub archived: bool,
}

fn line_text(buffer: &Buffer, row: u32) -> String {
    let line = Point::new(row, 0)..Point::new(row, buffer.line_len(row));
    buffer.text_for_range(line).collect()
}

/// The file may have changed since, so this follows the line if it has moved.
fn saved_range(saved: &SavedComment, text: &Buffer) -> Range<language::Anchor> {
    let last_row = text.max_point().row;
    let row = (0..=last_row)
        .filter(|row| line_text(text, *row) == saved.line)
        .min_by_key(|row| row.abs_diff(saved.first_row))
        .unwrap_or(saved.first_row)
        .min(last_row);
    let end = (row + saved.last_row.saturating_sub(saved.first_row)).min(last_row);
    comment_range(text, row..end + 1)
}

fn comment_range(buffer: &Buffer, rows: Range<u32>) -> Range<language::Anchor> {
    let last = rows.end - 1;
    let end = Point::new(last, buffer.line_len(last));
    buffer.anchor_after(Point::new(rows.start, 0))..buffer.anchor_before(end)
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Agent {
    address: String,
    name: String,
    status: Option<String>,
    process: Option<u64>,
    folder: PathBuf,
    /// These two are only looked up for a question.
    session: Option<fork::Session>,
    chat: Option<String>,
}

impl From<AgentTerminal> for Agent {
    fn from(terminal: AgentTerminal) -> Self {
        Self {
            address: terminal.address,
            name: terminal.name,
            status: terminal.status,
            process: terminal.process,
            folder: terminal.folder,
            session: None,
            chat: None,
        }
    }
}

/// The ones in the same tab come first. Without `whole_space`, they are the only ones if there are
/// any. Also returns whether they are nearby, in this tab or space.
fn find_agents(multiplexer: &dyn Multiplexer, whole_space: bool) -> Result<(Vec<Agent>, bool)> {
    let place = multiplexer.place()?;
    let tab = place.tab.as_deref().map(Scope::Tab);
    let space = place.space.as_deref().map(Scope::Space);
    let mut found = Vec::<Agent>::new();
    for scope in [tab, space].into_iter().flatten() {
        for agent in multiplexer.agents(scope)? {
            if found.iter().all(|known| known.address != agent.address) {
                found.push(agent.into());
            }
        }
        if !found.is_empty() && !whole_space {
            break;
        }
    }
    if !found.is_empty() {
        return Ok((found, true));
    }
    let found = multiplexer.agents(Scope::Everywhere)?;
    if found.is_empty() {
        bail!("no agent is running in {}", multiplexer.name());
    }
    Ok((found.into_iter().map(Agent::from).collect(), false))
}

fn send(agent: &Agent, text: &str) -> Result<()> {
    multiplexer::current()
        .context("not in a multiplexer")?
        .send(&agent.address, agent.process, text)
}

#[derive(Default)]
pub struct Comments {
    drafts: Vec<Comment>,
    threads: Vec<questions::Thread>,
    /// Discussions from last time about files that are gone, such as on another branch. Only kept to
    /// be saved again.
    gone: Vec<SavedThread>,
    to: questions::To,
    with_chat: bool,
    /// Whether the comment that is being typed takes the discussion along.
    with_discussion: bool,
}

impl Comments {
    pub fn buffer_of(&self, file: &FileIdentity) -> Option<&Entity<Buffer>> {
        let mut comments = self
            .drafts
            .iter()
            .chain(self.threads.iter().map(|t| &t.question));
        let comment = comments
            .find(|comment| comment.path.identity() == file && !comment.path.leads_elsewhere())?;
        Some(&comment.buffer)
    }

    pub fn shown(&self, page: &MultiBufferSnapshot, cx: &App) -> Vec<ShownComment> {
        // ponytail: goes through the whole page on each frame while there is a comment on a removed
        // line. Look only around its hunk if that gets slow in large files.
        let on_page = |file: BufferId, row: u32| {
            let mut rows = page.row_infos(MultiBufferRow(0));
            rows.any(|info| info.buffer_id == Some(file) && info.buffer_row == Some(row))
        };
        let shown = self.drafts.iter().map(|comment| {
            // Beside what replaced them where the removed lines are not shown.
            let removed = comment.removed_on(page, cx);
            let removed = removed.filter(|(file, rows)| on_page(*file, rows.end - 1));
            let live = || (comment.buffer.read(cx).remote_id(), comment.rows(cx));
            let (file, rows) = removed.unwrap_or_else(live);
            ShownComment {
                file,
                rows,
                text: format!("💬 {}", comment.text),
                discussion: Vec::new(),
                waiting: None,
                resolved: false,
                archived: false,
            }
        });
        shown.chain(self.shown_threads(cx)).collect()
    }

    pub fn saved(&self, cx: &App) -> Vec<SavedComment> {
        let saved = self
            .drafts
            .iter()
            .filter(|comment| comment.context.is_none())
            .map(|comment| comment.saved(cx));
        saved.collect()
    }

    pub fn restore(&mut self, saved: &SavedComment, buffer: Entity<Buffer>, waits: bool, cx: &App) {
        let comment = Comment::restored(saved, buffer, waits, cx);
        self.drafts.push(comment);
    }

    /// Once the unsaved edits are back in this file.
    pub fn place_again(&mut self, buffer: &Entity<Buffer>, cx: &App) {
        let asked = self.threads.iter_mut().map(|thread| &mut thread.question);
        for comment in self.drafts.iter_mut().chain(asked) {
            if comment.buffer == *buffer
                && let Some(place) = comment.place.take()
            {
                comment.range = saved_range(&place, buffer.read(cx));
            }
        }
    }

    pub fn len(&self) -> usize {
        self.drafts.len()
    }

    pub fn on_diffs(&self) -> usize {
        self.drafts
            .iter()
            .filter(|comment| comment.context.is_some())
            .count()
    }

    fn text_for(&self, folder: &Path, cx: &App) -> String {
        let comments = self
            .drafts
            .iter()
            .map(|comment| comment.describe(folder, "Comment", cx))
            .collect::<Vec<_>>();
        // Escape codes in a file must not reach the agent's terminal.
        format!("Comments on the code:\n\n{}", comments.join("\n\n"))
            .chars()
            .filter(|character| !character.is_control() || matches!(character, '\n' | '\t'))
            .collect()
    }
}

impl Tab {
    /// From the first to the last selection, as a block has one on each line.
    fn whole_selection(&self, cx: &App) -> Range<Anchor> {
        let editor = self.editor.read(cx);
        let snapshot = editor.buffer().read(cx).snapshot(cx);
        let newest = editor.selections.newest_anchor().range();
        let all = editor.selections.disjoint_anchor_ranges();
        all.fold(newest, |whole, next| {
            let start = if next.start.cmp(&whole.start, &snapshot).is_lt() {
                next.start
            } else {
                whole.start
            };
            let end = if next.end.cmp(&whole.end, &snapshot).is_gt() {
                next.end
            } else {
                whole.end
            };
            start..end
        })
    }

    /// The selected lines, unless they are from different files.
    ///
    /// Counted in the file, unlike `selected_rows`.
    pub fn selected_lines(&self, cx: &App) -> Option<(Entity<Buffer>, Range<u32>)> {
        let editor = self.editor.read(cx);
        let page = editor.buffer().read(cx);
        let snapshot = page.snapshot(cx);
        let Range { start, mut end } = self.whole_selection(cx);
        let (first, last) = (start.to_point(&snapshot), end.to_point(&snapshot));
        // Selecting a whole line ends at the start of the next one, which can be from another file.
        if last.column == 0 && last.row > first.row {
            let row = last.row - 1;
            let column = snapshot.line_len(MultiBufferRow(row));
            end = snapshot.anchor_before(Point::new(row, column));
        }
        let (start, text) = snapshot.anchor_to_buffer_anchor(start)?;
        let (end, _) = snapshot.anchor_to_buffer_anchor(end)?;
        if start.buffer_id != end.buffer_id {
            return None;
        }
        let (start, end) = (start.to_point(text).row, end.to_point(text).row);
        Some((page.buffer(text.remote_id())?, start..end.max(start) + 1))
    }

    /// Counted on the page, which can have removed lines and parts of several files. Of several
    /// selections only the newest, so that `:s` leaves the lines between them alone.
    pub fn selected_rows(&self, cx: &App) -> Range<MultiBufferRow> {
        self.rows_of(self.editor.read(cx).selections.newest_anchor().range(), cx)
    }

    /// Like `selected_rows`, but for the lines of `selected_lines`.
    fn all_selected_rows(&self, cx: &App) -> Range<MultiBufferRow> {
        self.rows_of(self.whole_selection(cx), cx)
    }

    fn rows_of(&self, selected: Range<Anchor>, cx: &App) -> Range<MultiBufferRow> {
        let snapshot = self.editor.read(cx).buffer().read(cx).snapshot(cx);
        let (first, last) = (
            selected.start.to_point(&snapshot),
            selected.end.to_point(&snapshot),
        );
        let whole_lines = last.column == 0 && last.row > first.row;
        MultiBufferRow(first.row)..MultiBufferRow(last.row + u32::from(!whole_lines))
    }

    /// The selected lines if all of them are old ones.
    fn removed_lines(&self, cx: &App) -> Option<String> {
        let editor = self.editor.read(cx);
        let snapshot = editor.buffer().read(cx).snapshot(cx);
        let Range { start, end } = self.all_selected_rows(cx);
        let mut infos = snapshot.row_infos(start).take((end.0 - start.0) as usize);
        if !infos.all(|info| info.diff_status.is_some_and(|status| status.is_deleted())) {
            return None;
        }
        let last = end.0 - 1;
        let end = Point::new(last, snapshot.line_len(MultiBufferRow(last)));
        let text = snapshot.text_for_range(Point::new(start.0, 0)..end);
        Some(text.collect())
    }
}

impl Root {
    pub fn start_comment(&mut self, cx: &mut Context<Self>) {
        cx.notify();
        if self.tab().page().is_none() && self.tab().path().is_none() {
            self.notice = "no file to comment on".into();
            return;
        }
        if self.tab().selected_lines(cx).is_none() {
            self.notice = "select lines of one file to comment on".into();
            return;
        }
        let existing = self.comment_here(cx);
        let text = existing.map_or_else(String::new, |index| {
            self.comments.drafts[index].text.clone()
        });
        self.prompt = Some(Prompt::new(PromptKind::Comment, text));
        self.comments.with_discussion = false;
        if self.has_discussion(existing, cx) {
            // One that was written without it stays that way.
            let with = existing.is_none_or(|i| self.comments.drafts[i].discussion.is_some());
            self.attach_discussion(with);
        }
    }

    /// The comment on the fewest lines around all of the selected ones. One that only overlaps them is
    /// about other lines, as for discussions.
    fn comment_here(&self, cx: &App) -> Option<usize> {
        let (buffer, rows) = self.tab().selected_lines(cx)?;
        let selected = Selected {
            buffer,
            rows,
            removed: self.tab().removed_lines(cx),
            deleted: self.selected_deletion(cx),
        };
        let page = self.tab().editor.read(cx).buffer().read(cx).snapshot(cx);
        let drafts = self.comments.drafts.iter().enumerate();
        let around =
            drafts.filter_map(|(i, comment)| Some((comment.around(&selected, &page, cx)?, i)));
        around.min().map(|(_, i)| i)
    }

    fn has_discussion(&self, existing: Option<usize>, cx: &App) -> bool {
        existing.is_some_and(|i| self.comments.drafts[i].discussion.is_some())
            || !self.answered_for(existing, cx).is_empty()
    }

    fn attach_discussion(&mut self, with: bool) {
        self.comments.with_discussion = with;
        if let Some(prompt) = &mut self.prompt {
            let (now, other) = if with {
                ("with", "without")
            } else {
                ("without", "with")
            };
            prompt.label = Some([
                format!("💬 {now} discussion (tab: {other}): "),
                format!("💬 {now} discussion: "),
            ]);
        }
    }

    pub fn toggle_discussion(&mut self, cx: &App) {
        if self.has_discussion(self.comment_here(cx), cx) {
            self.attach_discussion(!self.comments.with_discussion);
        }
    }

    /// Whether the discussion has to stay in view for the comment that is being typed.
    pub fn comments_on_discussion(&self) -> bool {
        let kind = self.prompt.as_ref().map(|prompt| prompt.kind);
        matches!(kind, Some(PromptKind::Comment)) && self.comments.with_discussion
    }

    /// The discussions that the comment that is being typed takes along.
    pub fn discussions_to_attach(&self, cx: &App) -> Vec<usize> {
        self.answered_for(self.comment_here(cx), cx)
    }

    fn new_comment(
        &self,
        buffer: Entity<Buffer>,
        rows: Range<u32>,
        text: String,
        cx: &App,
    ) -> Option<Comment> {
        let path = path_of(&buffer, cx)
            .or_else(|| self.tab().path().cloned().map(PathBuf::from))
            .or_else(|| {
                buffer
                    .read(cx)
                    .file()
                    .map(|file| self.search_root.join(file.full_path(cx)))
            })?;
        let context = self
            .tab()
            .page()
            .and_then(|overview| overview.diff_context());
        Some(Comment {
            range: comment_range(buffer.read(cx), rows),
            removed: self.tab().removed_lines(cx),
            deleted: self
                .selected_deletion(cx)
                .map(|(file, rows)| (Some(file), rows)),
            context,
            discussion: None,
            place: None,
            buffer,
            path: path.into(),
            text,
        })
    }

    pub fn finish_comment(&mut self, text: &str, cx: &mut Context<Self>) {
        let text = text.trim().to_string();
        let with_discussion = std::mem::take(&mut self.comments.with_discussion);
        let Some((buffer, rows)) = self.tab().selected_lines(cx) else {
            return;
        };
        let existing = self.comment_here(cx);
        let answered = if with_discussion {
            self.answered_for(existing, cx)
        } else {
            Vec::new()
        };
        match existing {
            Some(index) if text.is_empty() => {
                self.comments.drafts.remove(index);
            }
            Some(index) => {
                let discussion = self.comments.discussion(&answered);
                let comment = &mut self.comments.drafts[index];
                comment.text = text;
                if !with_discussion {
                    comment.discussion = None;
                } else if discussion.is_some() {
                    comment.discussion = discussion;
                }
            }
            None if text.is_empty() => return,
            None if !answered.is_empty() => {
                let comment = self.comments.about_discussion(&answered, text);
                self.comments.drafts.extend(comment);
            }
            None => {
                if let Some(comment) = self.new_comment(buffer, rows, text, cx) {
                    self.comments.drafts.push(comment);
                } else {
                    return;
                }
            }
        }
        self.notice = match self.comments.len() {
            0 => "no comments left".into(),
            count => format!("{} to send ({})", counted(count), Keys::name("space M", cx)),
        };
    }

    /// Opens the files whose unsaved edits are not back yet, as comments there are about those.
    fn open_commented(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let drafts = self.comments.drafts.iter();
        let waiting = drafts.filter(|comment| comment.place.is_some());
        let waiting = waiting.map(|comment| (comment.buffer.clone(), comment.path.to_path_buf()));
        for (buffer, path) in waiting.collect::<Vec<_>>() {
            self.restore_unsaved(&buffer, &path, cx);
            // Only edits in a tab are saved again.
            if self.tabs.with_buffer(&buffer).is_none() {
                let tab = Tab::new(self.project.clone(), buffer, Some(path), window, cx);
                self.tabs.add_hidden(tab);
            }
        }
        // Shows the new tabs, as there is no page with their edits.
        self.tabs.settle_hidden(cx);
    }

    pub fn send_comments(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        cx.notify();
        if self.comments.drafts.is_empty() {
            self.notice = format!(
                "no comments to send ({} writes one)",
                Keys::name("space m", cx)
            );
            return;
        }
        self.open_commented(window, cx);
        let Some(multiplexer) = multiplexer::current() else {
            let text = self.comments.text_for(Path::new(""), cx);
            cx.write_to_clipboard(ClipboardItem::new_string(text));
            let count = counted(self.comments.len());
            self.notice = format!("not in herdr or tmux, so {count} copied instead");
            let comments = std::mem::take(&mut self.comments.drafts);
            self.comments.resolve_sent(&comments);
            return;
        };
        self.choose_agent(multiplexer, None, cx);
    }

    fn choose_agent(
        &mut self,
        multiplexer: Box<dyn Multiplexer>,
        question: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let asking = question.is_some();
        let (with_chat, asked) = question
            .as_ref()
            .map_or_else(Default::default, |id| self.comments.asked_already(id, cx));
        let agents = cx.background_spawn(async move {
            let (mut agents, nearby) = find_agents(&*multiplexer, asking)?;
            if asking {
                for agent in &mut agents {
                    agent.look_up(&*multiplexer);
                }
                // The ones that answer next to the code come first.
                agents.sort_by_key(|agent| !agent.in_background());
                let mut known = asked;
                agents.retain(|agent| {
                    let new = !known.iter().any(|a| a.answers_like(agent, with_chat));
                    known.push(agent.clone());
                    new
                });
                if agents.is_empty() {
                    bail!("no other agent is running in {}", multiplexer.name());
                }
                if with_chat {
                    agents.retain(|agent| agent.session.is_some() || !agent.in_background());
                    if agents.is_empty() {
                        bail!("cannot tell which chat is open");
                    }
                }
            }
            anyhow::Ok((agents, nearby))
        });
        cx.spawn(async move |this, cx| {
            let agents = agents.await;
            this.update(cx, |this, cx| {
                cx.notify();
                match agents {
                    // Only a background question can be sent without selecting a visible destination.
                    Ok((agents, true))
                        if agents.len() == 1
                            && (question.is_none() || agents[0].in_background()) =>
                    {
                        this.send_to(agents[0].clone(), question, cx);
                    }
                    Ok((agents, _)) => this.pick_agent(agents, question, with_chat),
                    Err(error) if question.is_some() => {
                        this.notice = format!("question not sent: {error:#}")
                    }
                    Err(error) => this.notice = format!("comments not sent: {error:#}"),
                }
            })
            .ok();
        })
        .detach();
    }

    fn pick_agent(&mut self, agents: Vec<Agent>, question: Option<String>, with_chat: bool) {
        let chat = |agent: &Agent| {
            let chat = agent.chat.as_ref();
            chat.map_or_else(String::new, |chat| format!(", {chat}"))
        };
        let choices = agents
            .into_iter()
            .map(|agent| {
                let (name, folder) = match (question.is_some(), agent.in_background()) {
                    (true, true) if with_chat => (
                        format!(
                            "{} {}{} (copy of its chat, read-only)",
                            agent.title(),
                            agent.address,
                            chat(&agent)
                        ),
                        &agent.folder,
                    ),
                    (true, true) => (
                        format!("{} (new chat, read-only)", agent.title()),
                        &self.search_root,
                    ),
                    (true, false) => (
                        format!(
                            "{} {}{} (visible in terminal)",
                            agent.title(),
                            agent.address,
                            chat(&agent)
                        ),
                        &agent.folder,
                    ),
                    (false, _) => (
                        match &agent.status {
                            Some(status) => {
                                format!("{} {}, {status}", agent.name, agent.address)
                            }
                            None => format!("{} {}", agent.name, agent.address),
                        },
                        &agent.folder,
                    ),
                };
                let folder = popup::text(&folder.display().to_string(), Look::default());
                Match::new(name, Target::Agent(agent)).with_details(folder)
            })
            .collect();
        self.picker = Some(Picker::new(Kind::Agents { question }, choices));
    }

    pub fn send_to(&mut self, agent: Agent, question: Option<String>, cx: &mut Context<Self>) {
        if let Some(id) = question {
            self.send_question(id, Some(agent), cx);
            return;
        }
        let text = self.comments.text_for(&agent.folder, cx);
        // Out of the way, so that they cannot be sent twice.
        let comments = std::mem::take(&mut self.comments.drafts);
        if comments.is_empty() {
            return;
        }
        let count = counted(comments.len());
        self.notice = format!("sending {count} to {}", agent.name);
        let to = agent.clone();
        // This waits while someone is typing in the agent's prompt.
        let sent = cx.background_spawn(async move { send(&to, &text) });
        let slow = cx.background_executor().timer(SLOW);
        cx.spawn(async move |this, cx| {
            let sent = match select(sent, slow).await {
                Either::Left((sent, _)) => sent,
                Either::Right((_, sent)) => {
                    this.update(cx, |this, cx| {
                        let name = &agent.name;
                        this.notice = format!("waiting: a draft in {name}'s prompt?");
                        cx.notify();
                    })
                    .ok();
                    sent.await
                }
            };
            this.update(cx, |this, cx| {
                this.notice = match sent {
                    Ok(_) => {
                        this.comments.resolve_sent(&comments);
                        format!("sent {count} to {}", agent.name)
                    }
                    Err(error) => {
                        this.comments.drafts.splice(0..0, comments);
                        format!("comments not sent: {error:#}")
                    }
                };
                cx.notify();
            })
            .ok();
        })
        .detach();
    }
}

pub fn counted(count: usize) -> String {
    format!("{count} comment{}", if count == 1 { "" } else { "s" })
}
