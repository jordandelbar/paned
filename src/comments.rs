//! Comments on the code for a coding agent in another herdr terminal. They are only shown, never
//! written to the file, and nothing leaves zedlib before `space M`.

use std::{
    ops::Range,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::Duration,
};

use anyhow::{Context as _, Result, bail};
use futures::future::{Either, select};
use gpui::{App, AppContext as _, ClipboardItem, Context, Entity};
use language::{Buffer, DiagnosticSeverity, Point, ToPoint as _};
use serde_json::Value;

use crate::{Root, picker, render, session::SavedComment};

/// Longer selections are only named, as the agent can read the file.
const MAX_LINES: u32 = 12;
/// Sending normally takes under a second.
const SLOW: Duration = Duration::from_secs(2);

pub struct Comment {
    buffer: Entity<Buffer>,
    path: PathBuf,
    range: Range<language::Anchor>,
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
        if rows.len() > 1 {
            text += &format!("-{}", rows.end);
        }
        let last = rows.end - 1;
        let whole = Point::new(rows.start, 0)..Point::new(last, buffer.line_len(last));
        if rows.len() as u32 <= MAX_LINES {
            text += "\n```\n";
            text.extend(buffer.text_for_range(whole.clone()));
            text += "\n```";
        }
        for entry in buffer.diagnostics_in_range::<_, Point>(whole, false) {
            let kind = match entry.diagnostic.severity {
                DiagnosticSeverity::ERROR => "error",
                DiagnosticSeverity::WARNING => "warning",
                _ => continue,
            };
            if entry.diagnostic.is_primary {
                text += &format!("\n{kind}: {}", entry.diagnostic.message);
            }
        }
        text + "\nComment: " + &self.text
    }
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

/// The agents in this herdr tab, or else in this space, or else anywhere. Also tells whether they
/// are near enough to send to without asking.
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

impl Root {
    /// The active file's lines that a comment typed now is about.
    pub fn commented_rows(&self, cx: &mut Context<Self>) -> Range<u32> {
        self.tab().editor.clone().update(cx, |editor, cx| {
            let (start, end) = render::buffer_selection(editor, cx);
            // Selecting a whole line ends at the start of the next one.
            let whole_lines = end.column == 0 && end.row > start.row;
            start.row..end.row + u32::from(!whole_lines)
        })
    }

    fn comment_on(&self, rows: &Range<u32>, cx: &App) -> Option<usize> {
        self.comments.iter().position(|comment| {
            let commented = comment.rows(cx);
            comment.buffer == self.tab().buffer
                && commented.start < rows.end
                && rows.start < commented.end
        })
    }

    pub fn start_comment(&mut self, cx: &mut Context<Self>) {
        cx.notify();
        if self.tab().path.is_none() {
            self.notice = "no file to comment on".into();
            return;
        }
        let rows = self.commented_rows(cx);
        let existing = self.comment_on(&rows, cx);
        let text = existing.map_or_else(String::new, |index| self.comments[index].text.clone());
        self.prompt = Some(('c', text));
    }

    /// Empty text removes the comment.
    pub fn finish_comment(&mut self, text: &str, cx: &mut Context<Self>) {
        let text = text.trim().to_string();
        let rows = self.commented_rows(cx);
        match self.comment_on(&rows, cx) {
            Some(index) if text.is_empty() => {
                self.comments.remove(index);
            }
            Some(index) => self.comments[index].text = text,
            None if text.is_empty() => return,
            None => {
                let tab = self.tab();
                let Some(path) = tab.path.clone() else {
                    return;
                };
                let buffer = tab.buffer.read(cx);
                self.comments.push(Comment {
                    range: comment_range(buffer, rows),
                    buffer: tab.buffer.clone(),
                    path,
                    text,
                });
            }
        }
        self.notice = match self.comments.len() {
            0 => "no comments left".into(),
            count => format!("{} to send (space M)", counted(count)),
        };
    }

    /// The comments to show in the active file, with their rows.
    pub fn shown_comments(&self, cx: &App) -> Vec<(Range<u32>, String)> {
        self.comments
            .iter()
            .filter(|comment| comment.buffer == self.tab().buffer)
            .map(|comment| (comment.rows(cx), format!("💬 {}", comment.text)))
            .collect()
    }

    pub fn saved_comments(&self, cx: &App) -> Vec<SavedComment> {
        let saved = self.comments.iter().map(|comment| {
            let rows = comment.rows(cx);
            SavedComment {
                path: comment.path.clone(),
                first_row: rows.start,
                last_row: rows.end - 1,
                line: line_text(comment.buffer.read(cx), rows.start),
                text: comment.text.clone(),
            }
        });
        saved.collect()
    }

    pub fn restore_comment(&mut self, saved: &SavedComment, buffer: Entity<Buffer>, cx: &App) {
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
        self.comments.push(Comment {
            buffer,
            path: saved.path.clone(),
            range,
            text: saved.text.clone(),
        });
    }

    pub fn unsent_comments(&self) -> usize {
        self.comments.len()
    }

    pub fn send_comments(&mut self, cx: &mut Context<Self>) {
        cx.notify();
        if self.comments.is_empty() {
            self.notice = "no comments to send (space m writes one)".into();
            return;
        }
        let Ok(own) = std::env::var("HC_TERMINAL_ID") else {
            let text = self.comments_text(Path::new(""), cx);
            cx.write_to_clipboard(ClipboardItem::new_string(text));
            let count = counted(self.comments.len());
            self.notice = format!("not in herdr, so {count} copied instead");
            self.comments.clear();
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
        let choices = agents.iter().map(|agent| picker::Match {
            name: format!(
                "{} {}, {}  {}",
                agent.name,
                agent.address,
                agent.status,
                agent.folder.display()
            ),
            positions: Vec::new(),
            path: PathBuf::from(&agent.address),
            location: None,
        });
        let mut picker = picker::Picker::locations(choices.collect());
        picker.agents = agents;
        self.picker = Some(picker);
    }

    pub fn agent_picked(&mut self, agents: &[Agent], address: &Path, cx: &mut Context<Self>) {
        let picked = agents
            .iter()
            .find(|agent| Path::new(&agent.address) == address);
        if let Some(agent) = picked {
            self.send_comments_to(agent.clone(), cx);
        }
    }

    fn comments_text(&self, folder: &Path, cx: &App) -> String {
        let comments = self
            .comments
            .iter()
            .map(|comment| comment.describe(folder, cx))
            .collect::<Vec<_>>();
        // Escape codes in a file must not reach the agent's terminal.
        format!("Comments on the code:\n\n{}", comments.join("\n\n"))
            .chars()
            .filter(|character| !character.is_control() || matches!(character, '\n' | '\t'))
            .collect()
    }

    fn send_comments_to(&mut self, agent: Agent, cx: &mut Context<Self>) {
        let text = self.comments_text(&agent.folder, cx);
        // Out of the way, so that they cannot be sent twice.
        let comments = std::mem::take(&mut self.comments);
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
                        this.comments.splice(0..0, comments);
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
