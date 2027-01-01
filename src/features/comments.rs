mod fork;
mod questions;

use std::{
    ops::Range,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::Duration,
};

use anyhow::{Context as _, Result, bail};
use editor::ToPoint as _;
use futures::future::{Either, select};
use gpui::{App, AppContext as _, ClipboardItem, Context, Entity};
use language::{Buffer, BufferId, Point, ToPoint as _};
use multi_buffer::{Anchor, MultiBufferRow};
use serde_json::Value;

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
    /// Diff title when commenting on a read-only historic diff view.
    context: Option<String>,
    text: String,
}

impl Comment {
    fn rows(&self, cx: &App) -> Range<u32> {
        let buffer = self.buffer.read(cx);
        let start = self.range.start.to_point(buffer).row;
        let end = self.range.end.to_point(buffer).row;
        // Rewriting all of the text can leave the ends in the wrong order.
        start.min(end)..start.max(end) + 1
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
        if let Some(removed) = &self.removed {
            let comment = &self.text;
            return format!("{text}, removed here:\n```\n{removed}\n```\n{label}: {comment}");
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
        format!("{text}\n{label}: {}", self.text)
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

fn comment_range(buffer: &Buffer, rows: Range<u32>) -> Range<language::Anchor> {
    let last = rows.end - 1;
    let end = Point::new(last, buffer.line_len(last));
    buffer.anchor_after(Point::new(rows.start, 0))..buffer.anchor_before(end)
}

#[derive(Clone)]
pub struct Agent {
    address: String,
    name: String,
    status: String,
    folder: PathBuf,
    /// These two are only looked up for a question.
    session: Option<fork::Session>,
    chat: Option<String>,
}

fn hc(arguments: &[&str]) -> Result<Vec<u8>> {
    let output = Command::new("hc")
        .args(arguments)
        .stdin(Stdio::null())
        .output()
        .context("running herdr's hc")?;
    if !output.status.success() {
        let error = String::from_utf8_lossy(&output.stderr);
        bail!("{}", error.lines().next().unwrap_or("herdr's hc failed"));
    }
    Ok(output.stdout)
}

/// The ones in the same tab come first. Without `whole_space`, they are the only ones if there are
/// any. Also returns whether they are nearby, in this tab or space.
fn find_agents(own: &str, whole_space: bool) -> Result<(Vec<Agent>, bool)> {
    let terminal: Value = serde_json::from_slice(&hc(&["get", own, "--json"])?)?;
    let label = |name: &str| Some(format!("{name}={}", terminal["labels"][name].as_str()?));
    let nearby = ["herdr.tab", "herdr.space"].into_iter().filter_map(label);
    let mut found = Vec::<Agent>::new();
    for label in nearby.map(Some).chain([None]) {
        if label.is_none() && !found.is_empty() {
            break;
        }
        let mut arguments = vec!["ls", "--json"];
        if let Some(label) = &label {
            arguments.extend(["--label", label]);
        }
        let listed: Value = serde_json::from_slice(&hc(&arguments)?)?;
        let text = |value: &Value| value.as_str().unwrap_or_default().to_string();
        let agents = listed["terminals"]
            .as_array()
            .into_iter()
            .flatten()
            // Only programs that report a status are agents.
            .filter(|terminal| terminal["status"].is_string() && terminal["address"] != own)
            .map(|terminal| Agent {
                address: text(&terminal["address"]),
                name: text(&terminal["agent"]),
                status: text(&terminal["status"]),
                folder: text(&terminal["cwd"]).into(),
                session: None,
                chat: None,
            })
            .collect::<Vec<_>>();
        for agent in agents {
            if found.iter().all(|known| known.address != agent.address) {
                found.push(agent);
            }
        }
        if !found.is_empty() && (label.is_none() || !whole_space) {
            return Ok((found, label.is_some()));
        }
    }
    if found.is_empty() {
        bail!("no agent is running in herdr");
    }
    Ok((found, true))
}

#[derive(Default)]
pub struct Comments {
    drafts: Vec<Comment>,
    threads: Vec<questions::Thread>,
    to: questions::To,
}

impl Comments {
    /// The comment on the fewest lines around all of these. One that only overlaps them is about
    /// other lines, as for discussions.
    fn on(&self, buffer: &Entity<Buffer>, rows: &Range<u32>, cx: &App) -> Option<usize> {
        let drafts = self.drafts.iter().enumerate();
        let around = drafts.filter_map(|(i, comment)| {
            let at = comment.rows(cx);
            (comment.buffer == *buffer && at.start <= rows.start && rows.end <= at.end)
                .then_some((at.len(), i))
        });
        around.min().map(|(_, i)| i)
    }

    pub fn buffer_of(&self, file: &FileIdentity) -> Option<&Entity<Buffer>> {
        let mut comments = self
            .drafts
            .iter()
            .chain(self.threads.iter().map(|t| &t.question));
        let comment = comments
            .find(|comment| comment.path.identity() == file && !comment.path.leads_elsewhere())?;
        Some(&comment.buffer)
    }

    pub fn shown(&self, cx: &App) -> Vec<ShownComment> {
        let shown = self.drafts.iter().map(|comment| ShownComment {
            file: comment.buffer.read(cx).remote_id(),
            rows: comment.rows(cx),
            text: format!("💬 {}", comment.text),
            discussion: Vec::new(),
            waiting: None,
            resolved: false,
            archived: false,
        });
        shown.chain(self.shown_threads(cx)).collect()
    }

    pub fn saved(&self, cx: &App) -> Vec<SavedComment> {
        let saved = self
            .drafts
            .iter()
            .filter(|comment| comment.context.is_none())
            .map(|comment| {
                let rows = comment.rows(cx);
                SavedComment {
                    path: comment.path.to_path_buf(),
                    first_row: rows.start,
                    last_row: rows.end - 1,
                    line: line_text(comment.buffer.read(cx), rows.start),
                    removed: comment.removed.clone(),
                    text: comment.text.clone(),
                }
            });
        saved.collect()
    }

    pub fn restore(&mut self, saved: &SavedComment, buffer: Entity<Buffer>, cx: &App) {
        let text = buffer.read(cx);
        let last_row = text.max_point().row;
        // The file may have changed since, so follow the line if it has moved.
        let row = (0..=last_row)
            .filter(|row| line_text(text, *row) == saved.line)
            .min_by_key(|row| row.abs_diff(saved.first_row))
            .unwrap_or(saved.first_row)
            .min(last_row);
        let end = (row + saved.last_row.saturating_sub(saved.first_row)).min(last_row);
        let range = comment_range(text, row..end + 1);
        self.drafts.push(Comment {
            buffer,
            path: saved.path.clone().into(),
            range,
            removed: saved.removed.clone(),
            context: None,
            text: saved.text.clone(),
        });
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
        let Some((buffer, rows)) = self.tab().selected_lines(cx) else {
            self.notice = "select lines of one file to comment on".into();
            return;
        };
        let existing = self.comments.on(&buffer, &rows, cx);
        let text = existing.map_or_else(String::new, |index| {
            self.comments.drafts[index].text.clone()
        });
        self.prompt = Some(Prompt::new(PromptKind::Comment, text));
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
            context,
            buffer,
            path: path.into(),
            text,
        })
    }

    pub fn finish_comment(&mut self, text: &str, cx: &mut Context<Self>) {
        let text = text.trim().to_string();
        let Some((buffer, rows)) = self.tab().selected_lines(cx) else {
            return;
        };
        match self.comments.on(&buffer, &rows, cx) {
            Some(index) if text.is_empty() => {
                self.comments.drafts.remove(index);
            }
            Some(index) => self.comments.drafts[index].text = text,
            None if text.is_empty() => return,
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

    pub fn send_comments(&mut self, cx: &mut Context<Self>) {
        cx.notify();
        if self.comments.drafts.is_empty() {
            self.notice = format!(
                "no comments to send ({} writes one)",
                Keys::name("space m", cx)
            );
            return;
        }
        let Ok(own) = std::env::var("HC_TERMINAL_ID") else {
            let text = self.comments.text_for(Path::new(""), cx);
            cx.write_to_clipboard(ClipboardItem::new_string(text));
            let count = counted(self.comments.len());
            self.notice = format!("not in herdr, so {count} copied instead");
            self.comments.drafts.clear();
            return;
        };
        self.choose_agent(own, None, cx);
    }

    fn choose_agent(&mut self, own: String, question: Option<String>, cx: &mut Context<Self>) {
        let asking = question.is_some();
        let asked = question
            .as_ref()
            .map_or_else(Vec::new, |id| self.comments.asked_already(id, cx));
        let agents = cx.background_spawn(async move {
            let (mut agents, nearby) = find_agents(&own, asking)?;
            if asking {
                for agent in &mut agents {
                    agent.look_up();
                }
                // Another chat in the same terminal is as good as another agent.
                agents.retain(|agent| {
                    let same = |other: &Agent| {
                        other.address == agent.address && other.session == agent.session
                    };
                    !asked.iter().any(same)
                });
                if agents.is_empty() {
                    bail!("no other agent is running in herdr");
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
                    Ok((agents, _)) => this.pick_agent(agents, question),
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

    fn pick_agent(&mut self, mut agents: Vec<Agent>, question: Option<String>) {
        if question.is_some() {
            // The ones that know why the code is there come first, then a new Codex chat, which is
            // the same whatever terminal it is for.
            let new_chat = |agent: &Agent| agent.session.is_none() && agent.in_background();
            agents.sort_by_key(|agent| (agent.session.is_none(), !agent.in_background()));
            agents.dedup_by(|a, b| new_chat(a) && new_chat(b));
        }
        let chat = |agent: &Agent| {
            let chat = agent.chat.as_ref();
            chat.map_or_else(String::new, |chat| format!(", {chat}"))
        };
        let choices = agents
            .into_iter()
            .map(|agent| {
                let (name, folder) = match (question.is_some(), agent.in_background()) {
                    (true, true) if agent.session.is_some() => (
                        format!(
                            "{} {}{} (copy of its chat, read-only)",
                            agent.title(),
                            agent.address,
                            chat(&agent)
                        ),
                        &agent.folder,
                    ),
                    (true, true) => (
                        "Codex (new chat without history, read-only)".into(),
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
                        format!("{} {}, {}", agent.name, agent.address, agent.status),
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
        let address = agent.address.clone();
        // This waits while someone is typing in the agent's prompt.
        let sent = cx.background_spawn(async move { hc(&["send", &address, &text]) });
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
                    Ok(_) => format!("sent {count} to {}", agent.name),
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
