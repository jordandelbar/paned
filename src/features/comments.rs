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
use multi_buffer::MultiBufferRow;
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

    fn describe(&self, folder: &Path, cx: &App) -> String {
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
            return format!("{text}, removed here:\n```\n{removed}\n```\nComment: {comment}");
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
        text + "\nComment: " + &self.text
    }
}

pub struct ShownComment {
    pub file: BufferId,
    pub rows: Range<u32>,
    pub text: String,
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

fn find_agents(own: &str) -> Result<(Vec<Agent>, bool)> {
    let terminal: Value = serde_json::from_slice(&hc(&["get", own, "--json"])?)?;
    let label = |name: &str| Some(format!("{name}={}", terminal["labels"][name].as_str()?));
    let nearby = ["herdr.tab", "herdr.space"].into_iter().filter_map(label);
    for label in nearby.map(Some).chain([None]) {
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
            })
            .collect::<Vec<_>>();
        if !agents.is_empty() {
            return Ok((agents, label.is_some()));
        }
    }
    bail!("no agent is running in herdr")
}

/// The ones that no agent has yet.
#[derive(Default)]
pub struct Comments(Vec<Comment>);

impl Comments {
    fn on(&self, buffer: &Entity<Buffer>, rows: &Range<u32>, cx: &App) -> Option<usize> {
        self.0.iter().position(|comment| {
            let commented = comment.rows(cx);
            comment.buffer == *buffer && commented.start < rows.end && rows.start < commented.end
        })
    }

    pub fn buffer_of(&self, file: &FileIdentity) -> Option<&Entity<Buffer>> {
        let mut comments = self.0.iter();
        let comment = comments
            .find(|comment| comment.path.identity() == file && !comment.path.leads_elsewhere())?;
        Some(&comment.buffer)
    }

    pub fn shown(&self, cx: &App) -> Vec<ShownComment> {
        let shown = self.0.iter().map(|comment| ShownComment {
            file: comment.buffer.read(cx).remote_id(),
            rows: comment.rows(cx),
            text: format!("💬 {}", comment.text),
        });
        shown.collect()
    }

    pub fn saved(&self, cx: &App) -> Vec<SavedComment> {
        let saved = self
            .0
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
        self.0.push(Comment {
            buffer,
            path: saved.path.clone().into(),
            range,
            removed: saved.removed.clone(),
            context: None,
            text: saved.text.clone(),
        });
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn on_diffs(&self) -> usize {
        self.0
            .iter()
            .filter(|comment| comment.context.is_some())
            .count()
    }

    fn text_for(&self, folder: &Path, cx: &App) -> String {
        let comments = self
            .0
            .iter()
            .map(|comment| comment.describe(folder, cx))
            .collect::<Vec<_>>();
        // Escape codes in a file must not reach the agent's terminal.
        format!("Comments on the code:\n\n{}", comments.join("\n\n"))
            .chars()
            .filter(|character| !character.is_control() || matches!(character, '\n' | '\t'))
            .collect()
    }
}

impl Tab {
    /// The selected lines, unless they are from different files.
    ///
    /// Counted in the file, unlike `selected_rows`.
    pub fn selected_lines(&self, cx: &App) -> Option<(Entity<Buffer>, Range<u32>)> {
        let editor = self.editor.read(cx);
        let page = editor.buffer().read(cx);
        let snapshot = page.snapshot(cx);
        let Range { start, mut end } = editor.selections.newest_anchor().range();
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

    /// Counted on the page, which can have removed lines and parts of several files.
    pub fn selected_rows(&self, cx: &App) -> Range<MultiBufferRow> {
        let editor = self.editor.read(cx);
        let snapshot = editor.buffer().read(cx).snapshot(cx);
        let selected = editor.selections.newest_anchor().range();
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
        let Range { start, end } = self.selected_rows(cx);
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
        let text = existing.map_or_else(String::new, |index| self.comments.0[index].text.clone());
        self.prompt = Some(Prompt::new(PromptKind::Comment, text));
    }

    pub fn finish_comment(&mut self, text: &str, cx: &mut Context<Self>) {
        let text = text.trim().to_string();
        let Some((buffer, rows)) = self.tab().selected_lines(cx) else {
            return;
        };
        match self.comments.on(&buffer, &rows, cx) {
            Some(index) if text.is_empty() => {
                self.comments.0.remove(index);
            }
            Some(index) => self.comments.0[index].text = text,
            None if text.is_empty() => return,
            None => {
                let path = path_of(&buffer, cx)
                    .or_else(|| self.tab().path().cloned().map(PathBuf::from))
                    .or_else(|| {
                        buffer
                            .read(cx)
                            .file()
                            .map(|file| self.search_root.join(file.full_path(cx)))
                    });
                let Some(path) = path else {
                    return;
                };
                let context = self
                    .tab()
                    .page()
                    .and_then(|overview| overview.diff_context());
                self.comments.0.push(Comment {
                    range: comment_range(buffer.read(cx), rows),
                    removed: self.tab().removed_lines(cx),
                    context,
                    buffer,
                    path: path.into(),
                    text,
                });
            }
        }
        self.notice = match self.comments.len() {
            0 => "no comments left".into(),
            count => format!("{} to send ({})", counted(count), Keys::name("space M", cx)),
        };
    }

    pub fn send_comments(&mut self, cx: &mut Context<Self>) {
        cx.notify();
        if self.comments.0.is_empty() {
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
            self.comments.0.clear();
            return;
        };
        let agents = cx.background_spawn(async move { find_agents(&own) });
        cx.spawn(async move |this, cx| {
            let agents = agents.await;
            this.update(cx, |this, cx| {
                cx.notify();
                match agents {
                    Ok((agents, true)) if agents.len() == 1 => {
                        this.send_comments_to(agents[0].clone(), cx);
                    }
                    Ok((agents, _)) => this.pick_agent(agents),
                    Err(error) => this.notice = format!("comments not sent: {error:#}"),
                }
            })
            .ok();
        })
        .detach();
    }

    fn pick_agent(&mut self, agents: Vec<Agent>) {
        let choices = agents.into_iter().map(|agent| {
            let name = format!("{} {}, {}", agent.name, agent.address, agent.status);
            let folder = popup::text(&agent.folder.display().to_string(), Look::default());
            Match::new(name, Target::Agent(agent)).with_details(folder)
        });
        self.picker = Some(Picker::new(Kind::Agents, choices.collect()));
    }

    pub fn send_comments_to(&mut self, agent: Agent, cx: &mut Context<Self>) {
        let text = self.comments.text_for(&agent.folder, cx);
        // Out of the way, so that they cannot be sent twice.
        let comments = std::mem::take(&mut self.comments.0);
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
                        this.comments.0.splice(0..0, comments);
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
