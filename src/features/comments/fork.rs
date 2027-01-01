//! Answers a question from a new chat, or from a copy of the agent's own, which stays as it was.
//! A copy knows why the code is there, but sends everything that was said in it once more.
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
};

use anyhow::{Context as _, Result, bail};
use futures::AsyncWriteExt as _;
use serde_json::Value;
use util::command::{Stdio, new_command};

use super::{Agent, hc};

/// An answer is shown in a box and sent back with every follow-up, so it needs some limit.
const MAX_ANSWER: usize = 32 * 1024;
/// Leaves room for the rest of a line in the picker.
const MAX_NAME: usize = 36;

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Session {
    Codex(String),
    /// Claude only finds a session from the folder it belongs to.
    Claude {
        id: String,
        folder: PathBuf,
    },
}

impl Agent {
    pub(super) fn is_codex(&self) -> bool {
        self.name.trim().eq_ignore_ascii_case("codex")
    }

    fn is_claude(&self) -> bool {
        self.name.trim().to_lowercase().starts_with("claude")
    }

    /// Its name for people, as herdr reports the name of the program.
    pub(super) fn title(&self) -> String {
        if self.is_claude() {
            return "Claude".into();
        }
        let mut name = self.name.trim().chars().filter(|c| !c.is_control());
        name.next().map_or_else(
            || "Agent".into(),
            |first| first.to_uppercase().chain(name).collect(),
        )
    }

    /// Whether it can answer without anything being typed in its terminal.
    pub(super) fn in_background(&self) -> bool {
        self.is_codex() || self.is_claude()
    }

    /// With the chat that answers, as there can be several of the same kind.
    pub(super) fn full_title(&self, with_chat: bool) -> String {
        match &self.chat {
            _ if self.in_background() && !with_chat => format!("{} (new chat)", self.title()),
            Some(chat) => format!("{} ({chat})", self.title()),
            None => self.title(),
        }
    }

    /// Whether both would answer from the same chat. New ones of the same kind are alike, whatever
    /// terminal they are for.
    pub(super) fn answers_like(&self, other: &Self, with_chat: bool) -> bool {
        if self.in_background() && !with_chat {
            return self.title() == other.title();
        }
        self.address == other.address && self.session == other.session
    }

    fn terminal(&self) -> Result<Value> {
        Ok(serde_json::from_slice(&hc(&[
            "get",
            &self.address,
            "--json",
        ])?)?)
    }

    /// Finds out which chat is open in its terminal. Only for a new discussion: a follow-up is for
    /// the chat that was open then, even if the terminal has another one by now.
    pub(super) fn look_up(&mut self) {
        if let Ok(terminal) = self.terminal() {
            self.session = self.session_in(&terminal);
            self.chat = self.chat_in(&terminal);
        }
    }

    fn chat_in(&self, terminal: &Value) -> Option<String> {
        chat_name(terminal["title"].as_str()?, &self.folder)
    }

    /// None when it is not certain which chat it is.
    fn session_in(&self, terminal: &Value) -> Option<Session> {
        if self.is_codex() {
            let index = config_folder("CODEX_HOME", ".codex")?.join("session_index.jsonl");
            let index = fs::read_to_string(index).ok()?;
            return codex_session(&index, terminal["title"].as_str()?).map(Session::Codex);
        }
        if !self.is_claude() {
            return None;
        }
        let pid = terminal["foreground"]["pid"].as_u64()?;
        let file = config_folder("CLAUDE_CONFIG_DIR", ".claude")?.join("sessions");
        let session = fs::read(file.join(format!("{pid}.json"))).ok()?;
        let session: Value = serde_json::from_slice(&session).ok()?;
        Some(Session::Claude {
            id: valid_id(session["sessionId"].as_str()?)?,
            folder: session["cwd"].as_str()?.into(),
        })
    }
}

fn config_folder(variable: &str, name: &str) -> Option<PathBuf> {
    std::env::var_os(variable)
        .map(PathBuf::from)
        .or_else(|| Some(std::env::home_dir()?.join(name)))
}

/// It becomes an argument, so it must not look like an option.
fn valid_id(id: &str) -> Option<String> {
    let valid = id.starts_with(|c: char| c.is_ascii_alphanumeric())
        && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
    valid.then(|| id.into())
}

/// There is a spinner in front while an agent works.
fn without_spinner(text: &str) -> &str {
    text.trim_start_matches(|c: char| !c.is_alphanumeric())
        .trim_end()
}

fn chat_name(title: &str, folder: &Path) -> Option<String> {
    let title = without_spinner(title);
    // Codex adds the project, which is the same for all of them.
    let project = folder.file_name().unwrap_or_default().to_string_lossy();
    let name = title
        .strip_suffix(&*project)
        .and_then(|name| name.strip_suffix(" | "))
        .unwrap_or(title);
    let mut name = name.chars().filter(|c| !c.is_control());
    let mut short = name.by_ref().take(MAX_NAME).collect::<String>();
    if name.next().is_some() {
        short.push('…');
    }
    (!short.is_empty()).then_some(short)
}

/// Codex shows the name of the chat in the terminal's title, next to the project's.
fn codex_session(index: &str, title: &str) -> Option<String> {
    let title = without_spinner(title);
    // A chat that was renamed has several lines, and the last one counts.
    let mut names = HashMap::new();
    for line in index.lines() {
        let Ok(entry) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        if let (Some(id), Some(name)) = (entry["id"].as_str(), entry["thread_name"].as_str()) {
            names.insert(id.to_string(), without_spinner(name).to_string());
        }
    }
    let mut open = names.iter().filter(|(_, name)| {
        !name.is_empty()
            && (title == *name
                || title.starts_with(&format!("{name} | "))
                || title.ends_with(&format!(" | {name}")))
    });
    let (id, _) = open.next()?;
    // Answering from someone else's chat is worse than answering without one.
    open.next().is_none().then(|| valid_id(id))?
}

/// Never falls back to typing in the agent's terminal, even when its CLI fails.
pub(super) async fn ask(
    agent: Agent,
    with_chat: bool,
    root: &Path,
    prompt: &str,
) -> Result<String> {
    let session = agent.session.as_ref().filter(|_| with_chat);
    if with_chat && session.is_none() {
        bail!("cannot tell which {} chat is open", agent.title());
    }
    let program = if agent.is_codex() { "codex" } else { "claude" };
    let mut folder = root;
    let mut command = new_command(program);
    if agent.is_codex() {
        command.args(["exec", "--sandbox", "read-only", "--skip-git-repo-check"]);
        command.args(["--color", "never"]);
        if let Some(Session::Codex(id)) = session {
            command.args(["fork", "--ephemeral", id, "-"]);
        } else {
            command.args(["--ephemeral", "-"]);
        }
    } else {
        command.arg("--print");
        if let Some(Session::Claude { id, folder: own }) = session {
            command.args(["--resume", id, "--fork-session"]);
            folder = own;
        }
        command.args(["--no-session-persistence", "--strict-mcp-config"]);
        // Nothing here can write or run a command.
        command.args(["--tools", "Read,Grep,Glob", "--add-dir"]);
        command.arg(root);
    }
    let mut child = command
        .current_dir(folder)
        // Or its hooks would report to herdr that paned's own terminal runs an agent.
        .env_remove("HC_TERMINAL_ID")
        .env_remove("HERDR_ENV")
        .env_remove("CODEX_THREAD_ID")
        .env_remove("CLAUDECODE")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .with_context(|| format!("starting {program}"))?;
    let mut input = child.stdin.take().context("missing stdin")?;
    // One that stops early closes its input, and what it printed says more than the broken pipe.
    let write = async move {
        input.write_all(prompt.as_bytes()).await.ok();
        drop(input);
        Ok(())
    };
    let ((), output) = futures::try_join!(write, child.output())?;
    let text = String::from_utf8_lossy(&output.stdout);
    if !output.status.success() {
        let errors = String::from_utf8_lossy(&output.stderr);
        let reason = [&errors, &text]
            .into_iter()
            .find_map(|text| text.lines().rev().find(|line| !line.trim().is_empty()))
            .unwrap_or("no details");
        bail!("{program} {}: {reason}", output.status);
    }
    let answer = shorten(&text.replace(|c: char| c.is_control() && c != '\n', " "));
    if answer.is_empty() {
        bail!("{program} gave no answer");
    }
    Ok(answer)
}

fn shorten(answer: &str) -> String {
    let answer = answer.trim();
    if answer.len() <= MAX_ANSWER {
        return answer.into();
    }
    format!(
        "{}\n(cut, the answer was too long)",
        &answer[..answer.floor_char_boundary(MAX_ANSWER)]
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const INDEX: &str = r#"{"id":"a-1","thread_name":"Old name"}
{"id":"b-2","thread_name":"Twice"}
{"id":"c-3","thread_name":"Twice"}
not json
{"id":"--bad","thread_name":"Option"}
{"id":"a-1","thread_name":"Fix the parser"}
"#;

    #[test]
    fn finds_the_codex_chat_by_its_title() {
        let found = |title| codex_session(INDEX, title);
        assert_eq!(found("Fix the parser | paned").as_deref(), Some("a-1"));
        assert_eq!(found("⠋ Fix the parser").as_deref(), Some("a-1"));
        assert_eq!(found("paned | Fix the parser").as_deref(), Some("a-1"));
        assert_eq!(found("Fix the parser again | paned"), None);
        assert_eq!(found("Old name | paned"), None);
        assert_eq!(found("Twice | paned"), None);
        assert_eq!(found("Option | paned"), None);
        assert_eq!(found("paned"), None);
    }

    #[test]
    fn names_a_chat_by_its_title() {
        let named = |title| chat_name(title, Path::new("/projects/paned"));
        assert_eq!(named("⠋ Fix it | paned").as_deref(), Some("Fix it"));
        assert_eq!(named("Reviewer").as_deref(), Some("Reviewer"));
        assert_eq!(named("paned").as_deref(), Some("paned"));
        assert_eq!(named("✳ "), None);
        let long = named(&"é".repeat(50)).unwrap();
        assert!(long.ends_with('…') && long.chars().count() == MAX_NAME + 1);
    }

    #[test]
    fn cuts_a_long_answer_between_characters() {
        assert_eq!(shorten(" short\n"), "short");
        let cut = shorten(&"é".repeat(MAX_ANSWER));
        assert!(cut.starts_with('é') && cut.ends_with("too long)"));
        assert!(cut.len() < MAX_ANSWER + 50);
        // An odd offset falls inside a character.
        assert!(shorten(&format!("a{}", "é".repeat(MAX_ANSWER))).contains("(cut"));
    }
}
