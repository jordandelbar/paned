//! Answers a question from a new chat, or from a copy of the agent's own, which stays as it was.
//! A copy knows why the code is there, but sends everything that was said in it once more.
use std::{
    collections::HashMap,
    fs,
    os::unix::fs::PermissionsExt as _,
    path::{Path, PathBuf},
};

use anyhow::{Context as _, Result, bail};
use futures::{AsyncBufReadExt as _, AsyncWriteExt as _, StreamExt as _, io::BufReader};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use util::command::{Stdio, new_command};

use super::{Agent, find};
use crate::multiplexer::{self, Foreground, Multiplexer};

/// An answer is shown in a box and sent back with every follow-up, so it needs some limit.
const MAX_ANSWER: usize = 32 * 1024;
/// Leaves room for the rest of a line in the picker.
const MAX_NAME: usize = 36;

/// The agents that can answer without anything being typed in their terminal.
#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Claude,
    Codex,
    Pi,
    Antigravity,
    Vibe,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(super) enum Session {
    Codex(String),
    /// The file of the chat.
    Pi(PathBuf),
    Antigravity(String),
    /// The folder of the chat.
    Vibe(PathBuf),
    /// Claude only finds a session from the folder it belongs to.
    Claude {
        id: String,
        folder: PathBuf,
    },
}

impl Agent {
    fn kind(&self) -> Option<Kind> {
        let name = self.name.trim().to_lowercase();
        Some(match name.as_str() {
            "codex" => Kind::Codex,
            "pi" => Kind::Pi,
            "agy" => Kind::Antigravity,
            "vibe" | "mistral-vibe" => Kind::Vibe,
            _ if name.starts_with("claude") => Kind::Claude,
            _ if name.starts_with("antigravity") => Kind::Antigravity,
            _ => return None,
        })
    }

    /// Its name for people, as a multiplexer reports the name of the program.
    pub(super) fn title(&self) -> String {
        match self.kind() {
            Some(Kind::Claude) => return "Claude".into(),
            Some(Kind::Antigravity) => return "Antigravity".into(),
            Some(Kind::Vibe) => return "Vibe".into(),
            _ => {}
        }
        let mut name = self.name.trim().chars().filter(|c| !c.is_control());
        name.next().map_or_else(
            || "Agent".into(),
            |first| first.to_uppercase().chain(name).collect(),
        )
    }

    /// Whether it can answer without anything being typed in its terminal.
    pub(super) fn in_background(&self) -> bool {
        self.kind().is_some()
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

    /// Finds out which chat is open in its terminal. Only for a new discussion: a follow-up is for
    /// the chat that was open then, even if the terminal has another one by now.
    pub(super) fn look_up(&mut self, multiplexer: &dyn Multiplexer) {
        if let Ok(terminal) = multiplexer.foreground(&self.address) {
            self.session = self.session_in(&terminal, multiplexer);
            let name = match &self.session {
                // These do not show the name of the chat in the title.
                Some(Session::Pi(file)) => find::pi_name(file),
                Some(Session::Antigravity(id)) => find::antigravity_name(id),
                Some(Session::Vibe(folder)) => find::vibe_name(folder),
                _ => terminal.title,
            };
            self.chat = name.and_then(|name| chat_name(&name, &self.folder));
        }
    }

    /// None when it is not certain which chat it is.
    fn session_in(&self, terminal: &Foreground, multiplexer: &dyn Multiplexer) -> Option<Session> {
        match self.kind()? {
            Kind::Codex => {
                let index = config_folder("CODEX_HOME", ".codex")?.join("session_index.jsonl");
                let index = fs::read_to_string(index).ok()?;
                codex_session(&index, terminal.title.as_deref()?).map(Session::Codex)
            }
            Kind::Claude => {
                let pid = terminal.pid?;
                let file = config_folder("CLAUDE_CONFIG_DIR", ".claude")?.join("sessions");
                let session = fs::read(file.join(format!("{pid}.json"))).ok()?;
                let session: Value = serde_json::from_slice(&session).ok()?;
                Some(Session::Claude {
                    id: valid_id(session["sessionId"].as_str()?)?,
                    folder: session["cwd"].as_str()?.into(),
                })
            }
            Kind::Pi => {
                let screen = multiplexer.screen(&self.address).ok();
                find::pi(terminal.pid?, terminal.title.as_deref(), screen.as_deref())
                    .map(Session::Pi)
            }
            Kind::Antigravity => find::antigravity(terminal.pid?).map(Session::Antigravity),
            Kind::Vibe => find::vibe(terminal.pid?).map(Session::Vibe),
        }
    }
}

pub(super) fn config_folder(variable: &str, name: &str) -> Option<PathBuf> {
    std::env::var_os(variable)
        .map(PathBuf::from)
        .or_else(|| Some(std::env::home_dir()?.join(name)))
}

/// It becomes an argument, so it must not look like an option.
pub(super) fn valid_id(id: &str) -> Option<String> {
    let valid = id.starts_with(|c: char| c.is_ascii_alphanumeric())
        && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
    valid.then(|| id.into())
}

/// There is a spinner in front while an agent works.
pub(super) fn without_spinner(text: &str) -> &str {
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
    let kind = agent
        .kind()
        .context("this agent only answers in its terminal")?;
    let session = agent.session.as_ref().filter(|_| with_chat);
    if with_chat && session.is_none() {
        bail!("cannot tell which {} chat is open", agent.title());
    }
    // Holds the copy of a chat for agents that cannot do without a file, until they are done.
    let mut temporary = None;
    // Dropped after the process that has it open.
    let _chat;
    let mut folder = root.to_path_buf();
    let program = match kind {
        Kind::Claude => "claude",
        Kind::Codex => "codex",
        Kind::Pi => "pi",
        Kind::Antigravity => "agy",
        Kind::Vibe => "vibe",
    };
    let mut command = new_command(program);
    // With each of these, nothing can write or run a command.
    match kind {
        Kind::Codex => {
            command.args(["exec", "--sandbox", "read-only", "--skip-git-repo-check"]);
            command.args(["--color", "never"]);
            if let Some(Session::Codex(id)) = session {
                command.args(["fork", "--ephemeral", id, "-"]);
            } else {
                command.args(["--ephemeral", "-"]);
            }
        }
        Kind::Claude => {
            command.arg("--print");
            if let Some(Session::Claude { id, folder: own }) = session {
                command.args(["--resume", id, "--fork-session"]);
                folder = own.clone();
            }
            command.args(["--no-session-persistence", "--strict-mcp-config"]);
            command.args(["--tools", "Read,Grep,Glob", "--add-dir"]);
            command.arg(root);
        }
        Kind::Pi => {
            command.args(["--print", "--no-mcp", "--tools", "read,grep,find,ls"]);
            if let Some(Session::Pi(file)) = session {
                command.arg("--fork").arg(file);
                command
                    .arg("--session-dir")
                    .arg(new_temporary(&mut temporary)?);
            } else {
                command.arg("--no-session");
            }
        }
        Kind::Antigravity => {
            let from = match session {
                Some(Session::Antigravity(id)) => Some(id.as_str()),
                _ => None,
            };
            let chat = new_antigravity(from, root).await?;
            command.args(["--conversation", &chat.0]);
            _chat = chat;
            command.args(["--disable-slash-commands", "--output-format", "json"]);
            command.args(["--settings", &antigravity_settings(), "--add-dir"]);
            command.arg(root);
        }
        Kind::Vibe => {
            let chats = new_temporary(&mut temporary)?;
            if let Some(Session::Vibe(own)) = session {
                let (id, started_in) = copy_vibe(own, &chats).await?;
                command.args(["--resume", &id]);
                folder = started_in;
            }
            // Vibe does not fork a chat that is open, and has no option to keep one out of its list.
            // These win from any other way to set them, except for the same ones in another case.
            for (name, _) in std::env::vars_os() {
                let upper = name.to_string_lossy().to_uppercase();
                if upper.starts_with("VIBE_SESSION_LOGGING") {
                    command.env_remove(name);
                }
            }
            command.env("VIBE_SESSION_LOGGING__SAVE_DIR", chats);
            command.env("VIBE_SESSION_LOGGING__GENERATE_TITLES", "false");
            // It has no tool to search with that cannot also run commands.
            command.args(["--prompt", "--output", "text"]);
            command.args(["--enabled-tools", "read_file", "--add-dir"]);
            command.arg(root);
        }
    }
    without_multiplexer(&mut command);
    let mut child = command
        .current_dir(folder)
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
    let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
    if kind == Kind::Antigravity
        && let Ok(result) = serde_json::from_str::<Value>(&text)
    {
        text = antigravity_answer(&result)?;
    }
    if !output.status.success() {
        let errors = String::from_utf8_lossy(&output.stderr);
        let reason = [&errors, text.as_str()]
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

/// It can fail without saying so in its exit code.
fn antigravity_answer(result: &Value) -> Result<String> {
    let error = &result["error"];
    let reason = [error, &error["message"]]
        .into_iter()
        .find_map(Value::as_str);
    if result["status"] == "ERROR" || !(error.is_null() || reason == Some("")) {
        match reason.filter(|reason| !reason.trim().is_empty()) {
            Some(reason) => bail!("agy: {reason}"),
            None => bail!("agy: {result}"),
        }
    }
    Ok(result["response"].as_str().unwrap_or_default().into())
}

fn without_multiplexer(command: &mut util::command::Command) {
    for variable in multiplexer::VARIABLES {
        command.env_remove(variable);
    }
}

/// Returns its path. Nobody else may read what is in there.
fn new_temporary(temporary: &mut Option<Temporary>) -> Result<PathBuf> {
    let folder = tempfile::Builder::new()
        .permissions(fs::Permissions::from_mode(0o700))
        .tempdir()
        .context("creating a temporary folder")?;
    let path = folder.path().to_path_buf();
    *temporary = Some(Temporary(folder));
    Ok(path)
}

/// Vibe takes away the right to write in its folders, and then they cannot be removed.
struct Temporary(tempfile::TempDir);

impl Drop for Temporary {
    fn drop(&mut self) {
        std::process::Command::new("chmod")
            .args(["-R", "u+w"])
            .arg(self.0.path())
            .output()
            .ok();
    }
}

/// A chat that only exists for one answer. Antigravity saves every chat, so this removes it again,
/// also when the question is cancelled.
struct AntigravityCopy(String);

impl Drop for AntigravityCopy {
    fn drop(&mut self) {
        // Without an id this would remove all chats, so it only takes a checked one.
        let Some(id) = valid_id(&self.0) else {
            return;
        };
        let mut command = std::process::Command::new("agy");
        for variable in multiplexer::VARIABLES {
            command.env_remove(variable);
        }
        let removing = command
            .args(["conversations", "clean", "--yes", &id])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn();
        if let Ok(mut removing) = removing {
            std::thread::spawn(move || removing.wait());
        }
    }
}

/// Starts an empty chat, or a copy of another one. Its command line cannot copy, and only says which
/// chat it made after it answered, but the server that it has for editors can do both.
async fn new_antigravity(from: Option<&str>, root: &Path) -> Result<AntigravityCopy> {
    // Dropped after the process that has it open.
    let mut chat = None;
    let mut command = new_command("agy");
    without_multiplexer(&mut command);
    let mut child = command
        .arg("acp")
        .current_dir(root)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .context("starting agy")?;
    let mut input = child.stdin.take().context("missing stdin")?;
    let output = child.stdout.take().context("missing stdout")?;
    let mut lines = BufReader::new(output).lines();
    let hello = json!({ "protocolVersion": 1, "clientCapabilities": {} });
    let mut start = json!({ "cwd": root, "mcpServers": [] });
    let mut method = "session/new";
    if let Some(from) = from {
        start["sessionId"] = from.into();
        method = "session/fork";
    }
    for (number, method, params) in [(1, "initialize", hello), (2, method, start)] {
        let request = json!({ "jsonrpc": "2.0", "id": number, "method": method, "params": params });
        input.write_all(format!("{request}\n").as_bytes()).await?;
        input.flush().await?;
        let reply = loop {
            let line = lines.next().await.context("agy stopped early")??;
            let Ok(reply) = serde_json::from_str::<Value>(&line) else {
                continue;
            };
            if reply["id"] == number && reply["method"].is_null() {
                break reply;
            }
        };
        if let Some(error) = reply["error"]["message"].as_str() {
            bail!("agy cannot start a chat: {error}");
        }
        let id = reply["result"]["sessionId"].as_str().and_then(valid_id);
        // It would be removed afterwards, so never the original.
        chat = id
            .filter(|id| from != Some(id.as_str()))
            .map(AntigravityCopy);
    }
    // It lets go of the chat when it stops.
    drop(input);
    drop(lines);
    child.status().await?;
    chat.context("agy did not start a chat")
}

/// What is forbidden wins from what is allowed. These replace the user's own rules, so those have to
/// be in here too.
fn antigravity_settings() -> String {
    let own = find::antigravity_folder()
        .and_then(|folder| fs::read(folder.join("settings.json")).ok())
        .and_then(|settings| serde_json::from_slice::<Value>(&settings).ok());
    antigravity_rules(own.as_ref().map(|own| &own["permissions"]))
}

fn antigravity_rules(own: Option<&Value>) -> String {
    let own = |name: &str| {
        let rules = own.and_then(|own| own[name].as_array());
        rules.cloned().unwrap_or_default()
    };
    let mut deny = own("deny");
    deny.extend(
        [
            "write_file",
            "command",
            "mcp",
            "execute_url",
            "read_url",
            "download_url",
        ]
        .map(|action| format!("{action}(*)").into()),
    );
    json!({ "permissions": { "allow": own("allow"), "ask": own("ask"), "deny": deny } }).to_string()
}

/// Returns its id and the folder that it was started in.
async fn copy_vibe(own: &Path, to: &Path) -> Result<(String, PathBuf)> {
    let id = own.file_name().and_then(|id| valid_id(id.to_str()?));
    let id = id.context("not a chat of vibe")?;
    let folder = find::vibe_meta(own)
        .and_then(|meta| Some(meta["environment"]["working_directory"].as_str()?.into()))
        .context("cannot read the chat of vibe")?;
    let chats = to.join("unified");
    fs::create_dir(&chats)?;
    // A chat does not open without the plugins that it was started with.
    let plugins = own.ancestors().nth(2).map(|store| store.join("plugins"));
    let plugins = plugins.filter(|plugins| plugins.exists());
    for (from, to) in [(Some(own), chats.as_path()), (plugins.as_deref(), to)] {
        let Some(from) = from else {
            continue;
        };
        let copied = new_command("cp")
            .arg("-R")
            .arg(from)
            .arg(to)
            .output()
            .await?;
        if !copied.status.success() {
            let error = String::from_utf8_lossy(&copied.stderr);
            bail!("cannot copy the chat of vibe: {}", error.trim());
        }
    }
    Ok((id, folder))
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

    #[test]
    fn reads_what_antigravity_answers() {
        let read = |result| antigravity_answer(&result).map_err(|error| error.to_string());
        let answer = json!({ "status": "SUCCESS", "response": "Yes." });
        assert_eq!(read(answer), Ok("Yes.".into()));
        let failed = json!({ "status": "ERROR", "response": "Part", "error": "over quota" });
        assert_eq!(read(failed), Err("agy: over quota".into()));
        let object = json!({ "status": "ERROR", "error": { "message": "too slow" } });
        assert_eq!(read(object), Err("agy: too slow".into()));
        let unknown = read(json!({ "status": "ERROR", "error": { "code": 7 } })).unwrap_err();
        assert!(unknown.contains(r#""code":7"#), "{unknown}");
    }

    #[test]
    fn keeps_the_rules_of_the_user_for_antigravity() {
        let own = json!({ "allow": ["command(git)"], "deny": ["read_file(/secret)"] });
        let rules: Value = serde_json::from_str(&antigravity_rules(Some(&own))).unwrap();
        let rules = &rules["permissions"];
        assert_eq!(rules["allow"], json!(["command(git)"]));
        assert_eq!(rules["ask"], json!([]));
        let denied = rules["deny"].as_array().unwrap();
        for rule in [
            "read_file(/secret)",
            "write_file(*)",
            "command(*)",
            "mcp(*)",
        ] {
            assert!(denied.contains(&rule.into()), "{rule}");
        }
        assert!(antigravity_rules(None).contains("write_file(*)"));
    }
}
