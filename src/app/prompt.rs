use std::path::Path;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use gpui::{Context, Window};
use unicode_width::UnicodeWidthStr as _;

use super::{Root, command::Edit};
use crate::features::{files::expand_tilde, search::Pattern};
use editor::Direction;

#[derive(Clone, Copy)]
pub enum PromptKind {
    Command,
    Search(Direction),
    ProjectSearch,
    Rename,
    Comment,
    Question,
}

impl PromptKind {
    fn label(self) -> &'static str {
        match self {
            Self::Command => ":",
            Self::Search(Direction::Next) => "/",
            Self::Search(Direction::Prev) => "?",
            Self::ProjectSearch => "search project: ",
            Self::Rename => "rename to: ",
            Self::Question => "💭 ",
            Self::Comment => "💬 ",
        }
    }
}

#[derive(Clone)]
struct Completion {
    prefix: String,
    matches: Vec<String>,
    index: usize,
}

#[derive(Clone)]
pub struct Prompt {
    pub kind: PromptKind,
    pub text: String,
    /// Instead of the usual one: the whole one, and what is left of it where that does not fit.
    pub label: Option<[String; 2]>,
    completion: Option<Completion>,
}

impl Prompt {
    pub fn new(kind: PromptKind, text: String) -> Self {
        Self {
            kind,
            text,
            label: None,
            completion: None,
        }
    }

    pub fn clear_completion(&mut self) {
        self.completion = None;
    }

    pub fn shown(&self, columns: usize) -> String {
        let label = self
            .label
            .as_ref()
            .map_or(self.kind.label(), |[whole, short]| {
                if whole.width() <= columns / 2 {
                    whole
                } else {
                    short
                }
            });
        let room = columns.saturating_sub(label.width() + 1);
        let mut shown = self.text.as_str();
        while shown.width() > room {
            let mut rest = shown.chars();
            rest.next();
            shown = rest.as_str();
        }
        format!("{label}{shown}")
    }
}

impl Root {
    pub fn prompt_key(&mut self, key: KeyEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(prompt) = self.prompt.as_mut() else {
            return;
        };
        match key.code {
            KeyCode::Enter => {
                let Some(Prompt { kind, text, .. }) = self.prompt.take() else {
                    return;
                };
                match kind {
                    PromptKind::Command => self.run_command(&text, window, cx),
                    PromptKind::Question => self.ask(text, cx),
                    PromptKind::Comment => self.finish_comment(&text, cx),
                    PromptKind::Rename => self.rename(text, cx),
                    PromptKind::ProjectSearch => self.confirm_project_search(&text, window, cx),
                    PromptKind::Search(to) => {
                        // The preview moved the cursor, so go back to search from where it was.
                        self.restore_origin(window, cx);
                        if text.is_empty() || self.set_search(Pattern::smart(text), to) {
                            self.remember_position(cx);
                            self.find_next(window, cx);
                        }
                    }
                }
            }
            KeyCode::Tab if matches!(prompt.kind, PromptKind::Question) => {
                self.next_destination(cx);
            }
            KeyCode::Tab | KeyCode::BackTab => {
                if matches!(prompt.kind, PromptKind::Command) {
                    let forward =
                        key.code == KeyCode::Tab && !key.modifiers.contains(KeyModifiers::SHIFT);
                    complete_command_path(prompt, &self.search_root, forward);
                }
            }
            KeyCode::Esc => self.cancel_prompt(window, cx),
            KeyCode::Backspace => {
                prompt.clear_completion();
                if prompt.text.pop().is_none() {
                    self.cancel_prompt(window, cx);
                }
                self.preview_search(window, cx);
            }
            KeyCode::Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                prompt.clear_completion();
                prompt.text.clear();
                self.preview_search(window, cx);
            }
            KeyCode::Char(character)
                if !key
                    .modifiers
                    .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) =>
            {
                prompt.clear_completion();
                prompt.text.push(character);
                self.preview_search(window, cx);
            }
            _ => {}
        }
    }

    pub fn open_command(&mut self, text: &str, cx: &mut Context<Self>) {
        self.prompt = Some(Prompt::new(PromptKind::Command, text.into()));
        cx.notify();
    }

    pub fn open_search(&mut self, to: Direction, cx: &mut Context<Self>) {
        self.start_search(cx);
        self.prompt = Some(Prompt::new(PromptKind::Search(to), String::new()));
        cx.notify();
    }

    fn cancel_prompt(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.prompt = None;
        self.restore_origin(window, cx);
        self.cancel_project_search(window, cx);
    }
}

fn complete_command_path(prompt: &mut Prompt, root: &Path, forward: bool) {
    if let Some(completion) = prompt.completion.as_mut() {
        let len = completion.matches.len();
        completion.index = if forward {
            (completion.index + 1) % len
        } else {
            (completion.index + len - 1) % len
        };
        prompt.text = format!(
            "{}{}",
            completion.prefix, completion.matches[completion.index]
        );
        return;
    }

    let edit = Edit::parse(&prompt.text);
    let Some(edit) = edit.filter(|edit| edit.before.ends_with(char::is_whitespace)) else {
        return;
    };
    let (command, typed) = (edit.before, edit.path);
    let (dir_text, name_prefix) = match typed.rfind('/') {
        Some(slash) => (&typed[..=slash], &typed[slash + 1..]),
        None => ("", typed),
    };
    let search_dir = if dir_text.is_empty() {
        root.to_path_buf()
    } else {
        root.join(expand_tilde(dir_text))
    };
    let Ok(entries) = std::fs::read_dir(&search_dir) else {
        return;
    };
    let show_hidden = name_prefix.starts_with('.');
    let mut matches = entries
        .filter_map(|entry| {
            let entry = entry.ok()?;
            let mut name = entry.file_name().into_string().ok()?;
            if (!show_hidden && name.starts_with('.')) || !name.starts_with(name_prefix) {
                return None;
            }
            if entry.path().is_dir() {
                name.push('/');
            }
            Some(name)
        })
        .collect::<Vec<_>>();
    matches.sort();
    if matches.is_empty() {
        return;
    }
    let prefix = format!("{command}{dir_text}");
    if matches.len() == 1 {
        prompt.text = format!("{prefix}{}", matches[0]);
        return;
    }
    let common = common_prefix(&matches);
    if common.len() > name_prefix.len() {
        prompt.text = format!("{prefix}{common}");
        return;
    }
    let index = if forward { 0 } else { matches.len() - 1 };
    prompt.text = format!("{prefix}{}", matches[index]);
    prompt.completion = Some(Completion {
        prefix,
        matches,
        index,
    });
}

fn common_prefix(items: &[String]) -> String {
    let Some(first) = items.first() else {
        return String::new();
    };
    let mut end = first.len();
    for item in &items[1..] {
        end = first[..end]
            .char_indices()
            .zip(item.chars())
            .take_while(|((_, a), b)| a == b)
            .last()
            .map_or(0, |((index, ch), _)| index + ch.len_utf8());
    }
    first[..end].to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn completes_and_cycles_paths_in_edit_command() {
        let dir = std::env::temp_dir().join(format!("paned-complete-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(dir.join("src/alpha.rs"), "").unwrap();
        std::fs::write(dir.join("src/alpine.rs"), "").unwrap();
        std::fs::write(dir.join(".hidden"), "").unwrap();

        let mut prompt = Prompt::new(PromptKind::Command, "e s".into());
        complete_command_path(&mut prompt, &dir, true);
        assert_eq!(prompt.text, "e src/");

        complete_command_path(&mut prompt, &dir, true);
        assert_eq!(prompt.text, "e src/alp");

        complete_command_path(&mut prompt, &dir, true);
        assert_eq!(prompt.text, "e src/alpha.rs");

        complete_command_path(&mut prompt, &dir, true);
        assert_eq!(prompt.text, "e src/alpine.rs");

        complete_command_path(&mut prompt, &dir, false);
        assert_eq!(prompt.text, "e src/alpha.rs");

        let _ = std::fs::remove_dir_all(&dir);
    }
}
