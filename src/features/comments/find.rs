//! Finds the chat that is open in the terminal of an agent that does not say so itself. Each of these
//! gives None when it is not certain, as answering from another chat is worse than not answering.
use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
    process::Command,
};

use serde_json::Value;

use super::fork::{config_folder, valid_id, without_spinner};

/// How many letters of a message have to be on the screen to recognize it, and how many it takes to
/// tell a chat from others.
const TAIL: usize = 40;
const ENOUGH: usize = 20;

fn output_of(program: &str, arguments: &[&str]) -> Option<String> {
    let output = Command::new(program).args(arguments).output().ok()?;
    Some(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// The files that a process has open, or only its working folder.
fn files_of(pid: u64, only_folder: bool) -> Vec<PathBuf> {
    if cfg!(target_os = "linux") {
        let process = PathBuf::from(format!("/proc/{pid}"));
        if only_folder {
            return fs::read_link(process.join("cwd")).into_iter().collect();
        }
        let open = fs::read_dir(process.join("fd")).into_iter().flatten();
        return open
            .filter_map(|file| fs::read_link(file.ok()?.path()).ok())
            .collect();
    }
    let pid = pid.to_string();
    let mut arguments = vec!["-a", "-p", &pid, "-Fn"];
    if only_folder {
        arguments.extend(["-d", "cwd"]);
    }
    let listed = output_of("lsof", &arguments).unwrap_or_default();
    let names = listed.lines().filter_map(|line| line.strip_prefix('n'));
    names.map(PathBuf::from).collect()
}

/// The only `<folder>/<id>.lock` that a process has open, or else the processes that it started. An
/// agent can be behind a script, or have a server of its own.
fn lock(pid: u64, folder: &str) -> Option<(PathBuf, String)> {
    let listed = output_of("ps", &["-A", "-o", "pid=,ppid="])?;
    let parents = listed.lines().filter_map(|line| {
        let (child, parent) = line.trim().split_once(' ')?;
        Some((child.parse().ok()?, parent.trim().parse().ok()?))
    });
    let mut parents = parents.collect::<Vec<(u64, u64)>>();
    let mut level = vec![pid];
    while !level.is_empty() {
        let mut locks = level
            .iter()
            .flat_map(|pid| files_of(*pid, false))
            .filter(|file| file.extension().is_some_and(|end| end == "lock"))
            .filter(|file| file.parent().is_some_and(|parent| parent.ends_with(folder)))
            .filter_map(|file| Some((file.clone(), valid_id(file.file_stem()?.to_str()?)?)))
            .collect::<Vec<_>>();
        locks.sort();
        locks.dedup();
        if !locks.is_empty() {
            return (locks.len() == 1).then(|| locks.remove(0));
        }
        // Each is only looked at once, as process 0 can be its own parent.
        let (started, rest) = parents
            .into_iter()
            .partition::<Vec<_>, _>(|(_, parent)| level.contains(parent));
        parents = rest;
        level = started.into_iter().map(|(child, _)| child).collect();
    }
    None
}

pub(super) fn antigravity_folder() -> Option<PathBuf> {
    Some(std::env::home_dir()?.join(".gemini/antigravity-cli"))
}

pub(super) fn antigravity(pid: u64) -> Option<String> {
    lock(pid, "presence").map(|(_, id)| id)
}

/// What was asked first, as its own list shows for a chat without a title.
pub(super) fn antigravity_name(id: &str) -> Option<String> {
    let history = fs::read_to_string(antigravity_folder()?.join("history.jsonl")).ok()?;
    let mut asked = history
        .lines()
        .filter(|line| line.contains(id))
        .filter_map(|line| serde_json::from_str::<Value>(line).ok());
    let first = asked.find(|asked| asked["conversationId"] == id)?;
    first["display"].as_str().map(str::to_string)
}

pub(super) fn vibe(pid: u64) -> Option<PathBuf> {
    let (file, id) = lock(pid, "active")?;
    let chat = file.ancestors().nth(2)?.join("unified").join(id);
    chat.is_dir().then_some(chat)
}

pub(super) fn vibe_meta(chat: &Path) -> Option<Value> {
    serde_json::from_slice(&fs::read(chat.join("meta.json")).ok()?).ok()
}

pub(super) fn vibe_name(chat: &Path) -> Option<String> {
    let meta = vibe_meta(chat)?;
    let title = meta["title"].as_str();
    if let Some(title) = title.filter(|title| !title.trim().is_empty()) {
        return Some(title.into());
    }
    // A short one has no title, and its list shows the start of what was asked instead.
    let listed = fs::read(chat.join("listing-summary.json")).ok()?;
    let listed: Value = serde_json::from_slice(&listed).ok()?;
    let preview = listed["entry"]["session"]["preview"].as_str()?;
    Some(preview.into())
}

/// Pi does not say which chat it has open. Its title has the name of a chat that got one, and for the
/// others the end of the chat has to be on its screen, which is empty after `/new`. The time a file was
/// written says nothing, as opening a chat does not change it.
// ponytail: does not look at the `sessionDir` setting of pi, only at its variable.
pub(super) fn pi(pid: u64, title: Option<&str>, screen: Option<&str>) -> Option<PathBuf> {
    let folder = files_of(pid, true).pop()?;
    let chats = match std::env::var_os("PI_CODING_AGENT_SESSION_DIR") {
        Some(chats) => chats.into(),
        None => config_folder("PI_CODING_AGENT_DIR", ".pi/agent")?
            .join("sessions")
            .join(pi_folder(&folder)),
    };
    // Without a title of pi the chat can have a name or not.
    let named = title.and_then(|title| name_in_title(title, &folder));
    let mut found = fs::read_dir(chats)
        .ok()?
        .filter_map(|file| {
            let file = file.ok()?.path();
            let chat = PiChat::read(&file)?;
            let fits = named.as_ref().is_none_or(|named| chat.name == *named);
            (chat.folder == folder && fits).then_some((file, chat))
        })
        .collect::<Vec<_>>();
    if !matches!(named, Some(Some(_))) || found.len() > 1 {
        let screen = letters(screen?);
        let on_screen = |index: usize| {
            let others = found
                .iter()
                .enumerate()
                .filter(|(other, _)| *other != index);
            let others = others.flat_map(|(_, (_, chat))| &chat.said).collect();
            found[index].1.is_on(&screen, &others)
        };
        let shown = (0..found.len())
            .filter(|index| on_screen(*index))
            .collect::<Vec<_>>();
        let [index] = shown[..] else {
            return None;
        };
        return Some(found.swap_remove(index).0);
    }
    (found.len() == 1).then(|| found.remove(0).0)
}

pub(super) fn pi_name(file: &Path) -> Option<String> {
    let chat = PiChat::read(file)?;
    chat.name.or(chat.asked)
}

/// How pi names the folder with the chats of a project.
fn pi_folder(folder: &Path) -> String {
    let folder = folder.to_string_lossy();
    let folder = folder.trim_start_matches('/').replace(['/', ':'], "-");
    format!("--{folder}--")
}

/// The title is `π - name - folder`, or without the name. None if it is not one of these.
fn name_in_title(title: &str, folder: &Path) -> Option<Option<String>> {
    let folder = folder.file_name()?.to_string_lossy();
    let (_, title) = title.split_once("π - ")?;
    let before = title.trim_end().strip_suffix(&*folder)?;
    if before.is_empty() {
        return Some(None);
    }
    Some(Some(before.strip_suffix(" - ")?.trim().into()))
}

/// What is left of a text however it is wrapped, framed or formatted.
fn letters(text: &str) -> String {
    text.chars().filter(|c| c.is_alphanumeric()).collect()
}

#[derive(Debug, PartialEq)]
struct PiChat {
    folder: PathBuf,
    name: Option<String>,
    asked: Option<String>,
    /// The letters at the end of each text. A message has several when it used tools in between.
    said: Vec<String>,
}

impl PiChat {
    fn read(file: &Path) -> Option<Self> {
        Self::parse(&fs::read_to_string(file).ok()?)
    }

    fn parse(text: &str) -> Option<Self> {
        let mut lines = text.lines();
        let first = serde_json::from_str::<Value>(lines.next()?).ok()?;
        let mut chat = Self {
            folder: first["cwd"].as_str()?.into(),
            name: None,
            asked: None,
            said: Vec::new(),
        };
        for line in lines {
            // The output of tools is most of a chat.
            let wanted = [r#""session_info""#, r#""user""#, r#""assistant""#];
            if !wanted.iter().any(|wanted| line.contains(wanted)) {
                continue;
            }
            let Ok(entry) = serde_json::from_str::<Value>(line) else {
                continue;
            };
            if entry["type"] == "session_info" {
                // The last one counts, and an empty one takes the name away.
                let name = entry["name"].as_str().map(str::trim);
                chat.name = name.filter(|name| !name.is_empty()).map(str::to_string);
                continue;
            }
            let message = &entry["message"];
            let asked = message["role"] == "user";
            if !asked && message["role"] != "assistant" {
                continue;
            }
            let content = &message["content"];
            let parts = content.as_array().into_iter().flatten();
            let texts = parts.filter_map(|part| part["text"].as_str());
            for text in texts.chain(content.as_str()) {
                let letters = letters(text);
                if letters.is_empty() {
                    continue;
                }
                if asked && chat.asked.is_none() {
                    chat.asked = Some(without_spinner(text).to_string());
                }
                let start = letters.char_indices().rev().nth(TAIL - 1);
                let start = start.map_or(0, |(index, _)| index);
                chat.said.push(letters[start..].to_string());
            }
        }
        Some(chat)
    }

    /// Whether the letters of a screen have the end of this chat. That only says something if enough of
    /// it is in no other chat, as a copy of a chat has all that was said before it too.
    fn is_on(&self, screen: &str, others: &HashSet<&String>) -> bool {
        let mut own = 0;
        let Some(start) = self.said.iter().rposition(|said| {
            if !others.contains(said) {
                own += said.chars().count();
            }
            own >= ENOUGH
        }) else {
            return false;
        };
        let mut rest = screen;
        self.said[start..].iter().all(|said| {
            let found = rest.split_once(said.as_str());
            found.map(|(_, after)| rest = after).is_some()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_name_of_a_pi_chat() {
        let start = r#"{"type":"session","id":"a","cwd":"/x/demo"}
{"type":"message","message":{"role":"user","content":[{"type":"text","text":"Why two?"}]}}
{"type":"message","message":{"role":"user","content":"And three?"}}
"#;
        let chat = PiChat::parse(start).unwrap();
        assert_eq!(chat.folder, Path::new("/x/demo"));
        assert_eq!((chat.name, chat.asked.as_deref()), (None, Some("Why two?")));
        let renamed = format!(
            "{start}{}\n{}\n",
            r#"{"type":"session_info","name":"Old"}"#, r#"{"type":"session_info","name":"New "}"#
        );
        assert_eq!(
            PiChat::parse(&renamed).unwrap().name.as_deref(),
            Some("New")
        );
        let cleared = format!("{renamed}{}", r#"{"type":"session_info","name":""}"#);
        assert_eq!(PiChat::parse(&cleared).unwrap().name, None);
        assert_eq!(PiChat::parse("not json"), None);
        let parts = r#"{"cwd":"/x"}
{"message":{"role":"user","content":[{"type":"image"},{"type":"text","text":" "}]}}
{"message":{"role":"assistant","content":[{"text":"Looking."},{"type":"toolCall"},{"text":"Found."}]}}
{"message":{"role":"user","content":"Thanks"}}"#;
        let chat = PiChat::parse(parts).unwrap();
        assert_eq!(chat.said, ["Looking", "Found", "Thanks"]);
        assert_eq!(chat.asked.as_deref(), Some("Thanks"));
    }

    #[test]
    fn reads_the_title_of_pi() {
        let named = |title| name_in_title(title, Path::new("/x/demo"));
        assert_eq!(named("π - demo"), Some(None));
        assert_eq!(named("π - Fix - it - demo"), Some(Some("Fix - it".into())));
        assert_eq!(named("⠋ π - Fix it - demo"), Some(Some("Fix it".into())));
        assert_eq!(named("π - elsewhere"), None);
        assert_eq!(named("Reviewer"), None);
        assert_eq!(pi_folder(Path::new("/home/me/a-b")), "--home-me-a-b--");
    }

    /// Which of these chats are on a screen that has all of these messages.
    fn shown(chats: &[&[&str]], screen: &[&str]) -> Vec<usize> {
        let chats = chats.iter().map(|said| {
            let lines = said.iter().map(|text| {
                let message =
                    serde_json::json!({ "role": "assistant", "content": [{ "text": text }] });
                serde_json::json!({ "message": message }).to_string()
            });
            let start = r#"{"cwd":"/x"}"#.to_string();
            let lines = std::iter::once(start).chain(lines).collect::<Vec<_>>();
            PiChat::parse(&lines.join("\n")).unwrap()
        });
        let chats = chats.collect::<Vec<_>>();
        let screen = letters(&screen.join("\n"));
        let on = |index: &usize| {
            let others = chats.iter().enumerate().filter(|(other, _)| other != index);
            let others = others.flat_map(|(_, chat)| &chat.said).collect();
            chats[*index].is_on(&screen, &others)
        };
        (0..chats.len()).filter(on).collect()
    }

    #[test]
    fn recognizes_a_chat_on_the_screen() {
        let screen = [
            "> Why is this value cached?",
            " │ It avoids a second\n │ read, see x (http://y)",
            "ok",
        ];
        let on = |said: &[&str]| shown(&[said], &screen) == [0];
        assert!(on(&[
            "Gone",
            "It **avoids** a second `read`, see [x](http://y)"
        ]));
        assert!(!on(&[
            "Why is this value cached?",
            "It avoids a third read, as said before"
        ]));
        // Too short to be sure about, unless the question is there too.
        assert!(on(&["Why is this value cached?", "ok"]));
        assert!(!on(&["Why is that value cached?", "ok"]));
        assert!(!on(&["ok"]));
        assert!(!on(&[]));
    }

    #[test]
    fn tells_a_chat_from_its_copies() {
        let long = "This is an answer that is long enough to recognize";
        let more = "And this is another one that is just as long";
        let other = "Something that is nowhere on this screen at all";
        // The copy went on, but with too little to be sure, and the original is not what is open.
        let none: &[usize] = &[];
        assert_eq!(
            shown(
                &[&[long], &[long, "Do it.", "Done."]],
                &[long, "Do it.", "Done."]
            ),
            none
        );
        assert_eq!(
            shown(&[&[long], &[long, "Go", more]], &[long, "Go", more]),
            [1]
        );
        // It can look different from what is in the file.
        assert_eq!(
            shown(&[&[long], &[long, "Go", other]], &[long, "Go", "a table"]),
            none
        );
        // Or the original went on in another way first.
        assert_eq!(
            shown(&[&[other, long], &[long, "Do it."]], &[long, "Do it."]),
            none
        );
        assert_eq!(shown(&[&[long], &[long]], &[long]), none);
        assert_eq!(shown(&[&[long, "ok"], &[more, "ok"]], &[more, "ok"]), [1]);
    }
}
