use crossterm::event::{Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use editor::Direction;
use gpui::{Context, Keystroke, Modifiers, Window};

use super::{Root, prompt::PromptKind};
use crate::zed::mode::{Keys, Mode};

impl Root {
    pub fn handle_event(&mut self, event: Event, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            Event::Key(key) if key.kind != KeyEventKind::Release => {
                self.key_event(key, window, cx);
            }
            Event::Mouse(event) => self.mouse_event(event, window, cx),
            Event::FocusGained => self.mouse.focus_changed(true),
            Event::FocusLost => self.mouse.focus_changed(false),
            Event::Paste(text) => {
                self.interrupt(cx);
                self.paste(&text, window, cx);
            }
            _ => {}
        }
    }

    fn key_event(&mut self, key: KeyEvent, window: &mut Window, cx: &mut Context<Self>) {
        let kind = self.prompt.as_ref().map(|prompt| prompt.kind);
        let asking = matches!(kind, Some(PromptKind::Question));
        let page = matches!(key.code, KeyCode::PageUp | KeyCode::PageDown);
        let can_scroll = self.prompt.is_none()
            || (asking || self.comments_on_discussion()) && (page || self.control_scrolls());
        if can_scroll && self.picker.is_none() && self.scroll_key(key, cx) {
            return;
        }
        // Without modes, the key that stops following would end up in the text.
        let text = matches!(
            key.code,
            KeyCode::Char(_) | KeyCode::Enter | KeyCode::Backspace
        ) && !key
            .modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT);
        let only_stops = text && self.follow.is_some() && *cx.global::<Keys>() == Keys::Plain;
        self.interrupt(cx);
        if only_stops {
            return;
        }
        if self.picker.is_some() {
            self.picker_key(key, window, cx);
        } else if self.prompt.is_some() {
            self.prompt_key(key, window, cx);
            if asking && self.prompt.is_some() {
                self.popup.scrolled = usize::MAX;
            }
        } else if !self.workspace_key(key, window, cx)
            && let Some(keystroke) = keystroke(key)
        {
            // Dispatch re-enters `Root` through its action listeners, so leave this update first.
            window.defer(cx, move |window, cx| {
                window.dispatch_keystroke(keystroke, cx);
            });
        }
    }

    /// Otherwise ctrl-u is for the text that is being typed.
    pub fn control_scrolls(&self) -> bool {
        let prompt = self.prompt.as_ref();
        prompt.is_none_or(|prompt| prompt.text.is_empty())
    }

    fn scroll_key(&mut self, key: KeyEvent, cx: &mut Context<Self>) -> bool {
        let control = key.modifiers.contains(KeyModifiers::CONTROL);
        let step = self.popup.step as isize;
        match key.code {
            KeyCode::Char('d') if control => self.scroll_popup(step, cx),
            KeyCode::Char('u') if control => self.scroll_popup(-step, cx),
            KeyCode::PageDown => self.scroll_popup(step, cx),
            KeyCode::PageUp => self.scroll_popup(-step, cx),
            _ => false,
        }
    }

    /// Zed handles these keys in its workspace, which does not exist here. Left alone they would do
    /// nothing, and the text typed after them would run as normal mode commands.
    fn workspace_key(
        &mut self,
        key: KeyEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let editor = self.tab().editor.clone();
        let mode = editor.update(cx, |editor, cx| Mode::of(editor, window, cx));
        let normal = mode.is_normal();
        let first = !window.has_pending_keystrokes();
        let plain = !key
            .modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT);
        let command = first && plain && (normal || mode.is_selecting());
        let overview = self.tab().page().is_some();
        match key.code {
            KeyCode::Enter if command && overview => self.open_from_overview(window, cx),
            KeyCode::Char(':') if command => self.open_command("", cx),
            KeyCode::Char('/') if command => self.open_search(Direction::Next, cx),
            KeyCode::Char('?') if command => self.open_search(Direction::Prev, cx),
            KeyCode::Char('n') if command && self.search.is_set() => {
                self.repeat_search(Direction::Next, window, cx);
            }
            KeyCode::Char('N') if command && self.search.is_set() => {
                self.repeat_search(Direction::Prev, window, cx);
            }
            KeyCode::Char('*') if first && mode == Mode::HelixNormal => self.search_selection(cx),
            KeyCode::Char('*') if first && normal => {
                self.search_word(Direction::Next, window, cx);
            }
            KeyCode::Char('#') if first && mode == Mode::Normal => {
                self.search_word(Direction::Prev, window, cx);
            }
            KeyCode::Esc if normal || mode == Mode::Off => {
                self.search.hide();
                if let Some(file) = self.tabs.current_mut().file_mut() {
                    file.news.clear();
                }
                self.changes.close(cx);
                return false;
            }
            _ => return false,
        }
        true
    }

    fn paste(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        let line = text.chars().filter(|character| !character.is_control());
        if let Some(picker) = self.picker.as_mut() {
            picker.query.extend(line);
            self.picker_query_changed(cx);
        } else if let Some(prompt) = self.prompt.as_mut() {
            prompt.clear_completion();
            prompt.text.extend(line);
            self.preview_search(window, cx);
        } else {
            self.tab().editor.clone().update(cx, |editor, cx| {
                if Mode::of(editor, window, cx).is_typing() {
                    editor.insert(&text.replace("\r\n", "\n").replace('\r', "\n"), window, cx);
                }
            });
        }
    }
}

fn keystroke(key: KeyEvent) -> Option<Keystroke> {
    let mut modifiers = Modifiers {
        control: key.modifiers.contains(KeyModifiers::CONTROL),
        alt: key.modifiers.contains(KeyModifiers::ALT),
        shift: key.modifiers.contains(KeyModifiers::SHIFT),
        ..Default::default()
    };
    let mut key_char = None;
    let name = match key.code {
        KeyCode::Char(' ') => "space".into(),
        KeyCode::Char(character) => {
            modifiers.shift = character.is_uppercase();
            if !modifiers.control && !modifiers.alt {
                key_char = Some(character.to_string());
            }
            character.to_lowercase().collect()
        }
        KeyCode::BackTab => {
            modifiers.shift = true;
            "tab".into()
        }
        KeyCode::F(number) => format!("f{number}"),
        KeyCode::Enter => "enter".into(),
        KeyCode::Tab => "tab".into(),
        KeyCode::Esc => "escape".into(),
        KeyCode::Backspace => "backspace".into(),
        KeyCode::Delete => "delete".into(),
        KeyCode::Insert => "insert".into(),
        KeyCode::Up => "up".into(),
        KeyCode::Down => "down".into(),
        KeyCode::Left => "left".into(),
        KeyCode::Right => "right".into(),
        KeyCode::Home => "home".into(),
        KeyCode::End => "end".into(),
        KeyCode::PageUp => "pageup".into(),
        KeyCode::PageDown => "pagedown".into(),
        _ => return None,
    };
    Some(Keystroke {
        modifiers,
        key: name,
        key_char,
    })
}
