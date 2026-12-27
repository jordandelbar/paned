use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use gpui::{Context, Window};
use unicode_width::UnicodeWidthStr as _;

use super::Root;
use crate::features::search::Case;
use editor::Direction;

#[derive(Clone, Copy)]
pub enum PromptKind {
    Command,
    Search(Direction),
    ProjectSearch,
    Rename,
    Comment,
}

impl PromptKind {
    fn label(self) -> &'static str {
        match self {
            Self::Command => ":",
            Self::Search(Direction::Next) => "/",
            Self::Search(Direction::Prev) => "?",
            Self::ProjectSearch => "search project: ",
            Self::Rename => "rename to: ",
            Self::Comment => "💬 ",
        }
    }
}

#[derive(Clone)]
pub struct Prompt {
    pub kind: PromptKind,
    pub text: String,
}

impl Prompt {
    pub fn new(kind: PromptKind, text: String) -> Self {
        Self { kind, text }
    }

    pub fn shown(&self, columns: usize) -> String {
        let label = self.kind.label();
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
                let Some(Prompt { kind, text }) = self.prompt.take() else {
                    return;
                };
                match kind {
                    PromptKind::Command => self.run_command(&text, window, cx),
                    PromptKind::Comment => self.finish_comment(&text, cx),
                    PromptKind::Rename => self.rename(text, cx),
                    PromptKind::ProjectSearch => self.search_project(&text, cx),
                    PromptKind::Search(to) => {
                        // The preview moved the cursor, so go back to search from where it was.
                        self.restore_origin(window, cx);
                        if text.is_empty() || self.set_search(&text, to, Case::Smart) {
                            self.remember_position(cx);
                            self.find_next(window, cx);
                        }
                    }
                }
            }
            KeyCode::Esc => self.cancel_prompt(window, cx),
            KeyCode::Backspace => {
                if prompt.text.pop().is_none() {
                    self.cancel_prompt(window, cx);
                }
                self.preview_search(window, cx);
            }
            KeyCode::Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                prompt.text.clear();
                self.preview_search(window, cx);
            }
            KeyCode::Char(character)
                if !key
                    .modifiers
                    .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) =>
            {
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
        if self.tab().overview.is_some() {
            self.no_search_here(cx);
            return;
        }
        self.start_search(cx);
        self.prompt = Some(Prompt::new(PromptKind::Search(to), String::new()));
        cx.notify();
    }

    fn cancel_prompt(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.prompt = None;
        self.restore_origin(window, cx);
    }
}
