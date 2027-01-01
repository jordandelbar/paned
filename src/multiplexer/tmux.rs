use std::{
    io::Write as _,
    process::{Command, Stdio},
    thread::sleep,
    time::Duration,
};

use anyhow::{Context as _, Result, bail};

use super::{AgentTerminal, Foreground, Multiplexer, Place, Scope};

/// Tmux does not know what an agent is, so these go by the name of their program.
const AGENTS: &[&str] = &["claude", "codex", "pi"];
/// These show as themselves, with the program that they run as their first argument.
const INTERPRETERS: &[&str] = &["node", "bun", "sh", "bash", "python3"];
/// Enough of the end of a message to recognize it on the screen.
const TAIL: usize = 20;

pub struct Tmux {
    /// Its socket and process, as every server counts its windows from 0.
    server: String,
    /// Paned's own pane.
    own: String,
}

impl Tmux {
    pub fn from_env() -> Option<Self> {
        let tmux = std::env::var("TMUX").ok()?;
        let (server, _session) = tmux.rsplit_once(',')?;
        Some(Self {
            server: server.into(),
            own: std::env::var("TMUX_PANE").ok()?,
        })
    }
}

fn run(program: &str, arguments: &[&str], input: &str) -> Result<String> {
    let running = || format!("running {program}");
    let mut child = Command::new(program)
        .args(arguments)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .with_context(running)?;
    // One that fails early closes its input, and its own error says more.
    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(input.as_bytes()).ok();
    }
    let output = child.wait_with_output().with_context(running)?;
    if !output.status.success() {
        let error = String::from_utf8_lossy(&output.stderr);
        bail!("{program}: {}", error.lines().next().unwrap_or("failed"));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

fn tmux(arguments: &[&str]) -> Result<String> {
    // Without -u it replaces what is not ASCII in some locales.
    run("tmux", &[&["-u"], arguments].concat(), "")
}

fn processes() -> Result<String> {
    let columns = "pid=,pgid=,tpgid=,tty=,args=";
    run("ps", &["-A", "-ww", "-o", columns], "")
}

/// The name of the program in a command line, without its folder.
fn program(command: &[&str]) -> Option<String> {
    let name = |word: &&str| word.rsplit('/').next().unwrap_or_default().to_string();
    let first = name(command.first()?);
    if INTERPRETERS.contains(&first.as_str()) {
        return command.get(1).map(name);
    }
    Some(first)
}

/// The agent in the foreground of a terminal, with its process.
fn agent_on(tty: &str, processes: &str) -> Option<(u64, String)> {
    let tty = tty.trim_start_matches("/dev/");
    let mut found = processes
        .lines()
        .filter_map(|line| {
            let words = line.split_whitespace().collect::<Vec<_>>();
            let [pid, group, foreground, on, command @ ..] = words.as_slice() else {
                return None;
            };
            let name = program(command)?;
            let known = name == "paned" || AGENTS.contains(&name.as_str());
            let shown = *on == tty && group == foreground;
            (known && shown).then_some((pid != group, pid.parse().ok()?, name))
        })
        .collect::<Vec<(bool, u64, String)>>();
    // The leader of the group is what was started there, and the others are its children.
    found.sort();
    let (_, pid, name) = found.into_iter().next()?;
    // Another paned can have an agent of its own in the background.
    (name != "paned").then_some((pid, name))
}

fn letters(text: &str) -> String {
    text.chars().filter(|c| c.is_alphanumeric()).collect()
}

/// How often a screen shows the end of a message, whatever way it is wrapped or framed. Agents show
/// a long one as something like `[Pasted text #1 +12 lines]` instead.
fn times_shown(message: &str, screen: &str) -> usize {
    let message = letters(message);
    let start = message.char_indices().rev().nth(TAIL - 1);
    let tail = &message[start.map_or(0, |(index, _)| index)..];
    let written = if tail.is_empty() {
        0
    } else {
        letters(screen).matches(tail).count()
    };
    written + screen.to_lowercase().matches("[paste").count()
}

impl Multiplexer for Tmux {
    fn name(&self) -> &'static str {
        "tmux"
    }

    fn place(&self) -> Result<Place> {
        let format = "#{window_id} #{session_id}";
        let ids = tmux(&["display-message", "-p", "-t", &self.own, format])?;
        let (window, session) = ids.trim().split_once(' ').context("no such tmux pane")?;
        let unique = |id: &str| Some(format!("tmux:{}:{id}", self.server));
        Ok(Place {
            tab: unique(window),
            space: unique(session),
        })
    }

    fn agents(&self, scope: Scope) -> Result<Vec<AgentTerminal>> {
        let id = |place: &str| place.rsplit(':').next().unwrap_or_default().to_string();
        let target;
        let within: &[&str] = match scope {
            Scope::Tab(window) => {
                target = id(window);
                &["-t", &target]
            }
            Scope::Space(session) => {
                target = id(session);
                &["-s", "-t", &target]
            }
            Scope::Everywhere => &["-a"],
        };
        let format = ["-F", "#{pane_id} #{pane_tty} #{pane_current_path}"];
        let panes = tmux(&[&["list-panes"], within, &format].concat())?;
        let processes = processes()?;
        let mut agents = Vec::<AgentTerminal>::new();
        for pane in panes.lines() {
            let mut fields = pane.splitn(3, ' ');
            let (Some(address), Some(tty)) = (fields.next(), fields.next()) else {
                continue;
            };
            // A window can be in several sessions.
            if address == self.own || agents.iter().any(|agent| agent.address == address) {
                continue;
            }
            if let Some((_, name)) = agent_on(tty, &processes) {
                agents.push(AgentTerminal {
                    address: address.into(),
                    name,
                    status: None,
                    folder: fields.next().unwrap_or_default().into(),
                });
            }
        }
        Ok(agents)
    }

    fn foreground(&self, address: &str) -> Result<Foreground> {
        let format = "#{pane_tty} #{pane_title}";
        let shown = tmux(&["display-message", "-p", "-t", address, format])?;
        let (tty, title) = shown.trim_end().split_once(' ').unwrap_or((&shown, ""));
        Ok(Foreground {
            title: (!title.is_empty()).then(|| title.into()),
            pid: agent_on(tty.trim(), &processes()?).map(|(pid, _)| pid),
        })
    }

    // ponytail: a draft in the agent's prompt is sent along, as tmux cannot tell that there is one.
    // Waiting for it to go would need to know how each agent draws its prompt.
    fn send(&self, address: &str, text: &str) -> Result<()> {
        // In a shell this would run as commands.
        if self.foreground(address)?.pid.is_none() {
            bail!("the agent in {address} is gone");
        }
        // An escape code in the code could end the paste early, and the rest would count as keys.
        let text = text.replace(|c: char| c.is_control() && !matches!(c, '\n' | '\t'), " ");
        let screen = || tmux(&["capture-pane", "-p", "-t", address]);
        // Keys would go to the copy mode instead.
        tmux(&["copy-mode", "-q", "-t", address])?;
        let before = times_shown(&text, &screen()?);
        let buffer = format!("paned-{}", std::process::id());
        run("tmux", &["load-buffer", "-b", &buffer, "-"], &text)?;
        // With -r, or every new line would be an enter where pastes are not marked as such.
        tmux(&[
            "paste-buffer",
            "-p",
            "-r",
            "-d",
            "-b",
            &buffer,
            "-t",
            address,
        ])?;
        // An agent that asks for permission ignores the text, but enter would say yes.
        for _ in 0..40 {
            sleep(Duration::from_millis(50));
            if times_shown(&text, &screen()?) > before {
                return tmux(&["send-keys", "-t", address, "Enter"]).map(drop);
            }
        }
        bail!("no text in the prompt of {address}, is it asking something?")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_agent_in_the_foreground() {
        let processes = "
  10 10 20 pts/1 -fish
  21 20 20 pts/1 /opt/codex/codex
  20 20 20 pts/1 node /usr/bin/codex --full-auto
  30 30 31 pts/2 claude
  31 31 31 pts/2 vim claude
  40 40 40 pts/3 /usr/bin/paned
  41 40 40 pts/3 claude --print
  50 50 50 pts/11 claude
  60 60 60 ttys003 /bin/sh /home/me/pi";
        let found = |tty| agent_on(tty, processes);
        assert_eq!(found("/dev/pts/1"), Some((20, "codex".into())));
        assert_eq!(found("/dev/pts/2"), None);
        assert_eq!(found("/dev/pts/3"), None);
        assert_eq!(found("/dev/pts/11"), Some((50, "claude".into())));
        assert_eq!(found("/dev/ttys003"), Some((60, "pi".into())));
        assert_eq!(found(""), None);
    }

    #[test]
    fn recognizes_a_message_on_the_screen() {
        let message = "src/a.rs:1\nComment: rename this to something é";
        let framed = "│ > Comment: rename this to │\n│ something é               │";
        assert_eq!(times_shown(message, framed), 1);
        assert_eq!(times_shown(message, "> [Pasted text #1 +12 lines]"), 1);
        assert_eq!(times_shown(message, "Allow this command? 1. Yes"), 0);
        assert_eq!(times_shown("?!", "anything"), 0);
    }
}
