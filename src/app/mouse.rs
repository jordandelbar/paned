use std::time::{Duration, Instant};

use crossterm::{
    event::{KeyModifiers, MouseButton, MouseEvent, MouseEventKind},
    terminal,
};
use editor::display_map::DisplayRow;
use gpui::{
    Context, Modifiers, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PlatformInput, Window, point,
    px,
};

use super::{CELL_HEIGHT, CELL_WIDTH, Root};
use crate::render::{self, Cell};

const SCROLL_ROWS: f64 = 3.;
const DOUBLE_CLICK: Duration = Duration::from_millis(400);
/// A click this soon after the terminal gained focus is the one that gave it focus.
const FOCUS_CLICK: Duration = Duration::from_millis(200);

/// Clicks, drags and the wheel, without the hover events that crossterm also asks for. Focus is
/// reported too, to recognize the click that only switches panes.
pub const ENABLE: &str = "\x1b[?1000h\x1b[?1002h\x1b[?1006h\x1b[?1004h";
pub const DISABLE: &str = "\x1b[?1004l\x1b[?1006l\x1b[?1002l\x1b[?1000l";

#[derive(Default)]
pub struct Mouse {
    last: Option<(Instant, Cell, usize)>,
    selecting: bool,
    unfocused: bool,
    focused_at: Option<Instant>,
}

impl Mouse {
    pub fn focus_changed(&mut self, focused: bool) {
        self.unfocused = !focused;
        self.focused_at = focused.then(Instant::now);
    }

    fn only_focuses(&self) -> bool {
        self.unfocused || self.focused_at.is_some_and(|at| at.elapsed() < FOCUS_CLICK)
    }

    fn clicks(&mut self, at: Cell) -> usize {
        let count = match self.last {
            Some((when, place, count)) if place == at && when.elapsed() < DOUBLE_CLICK => {
                count % 3 + 1
            }
            _ => 1,
        };
        self.last = Some((Instant::now(), at, count));
        count
    }
}

impl Root {
    pub fn mouse_event(&mut self, event: MouseEvent, window: &mut Window, cx: &mut Context<Self>) {
        let rows = window_rows(window);
        let bar_rows = self.bar_rows();
        let at = point(event.column.into(), event.row.into());
        let wheel = match event.kind {
            MouseEventKind::ScrollUp => -SCROLL_ROWS as isize,
            MouseEventKind::ScrollDown => SCROLL_ROWS as isize,
            _ => 0,
        };
        if wheel != 0
            && self.popup.contains(at)
            && self.picker.is_none()
            && self.scroll_popup(wheel, cx)
        {
            return;
        }
        match event.kind {
            MouseEventKind::ScrollUp => self.scroll((0., -SCROLL_ROWS), window, cx),
            MouseEventKind::ScrollDown => self.scroll((0., SCROLL_ROWS), window, cx),
            MouseEventKind::ScrollLeft => self.scroll((-SCROLL_ROWS, 0.), window, cx),
            MouseEventKind::ScrollRight => self.scroll((SCROLL_ROWS, 0.), window, cx),
            MouseEventKind::Down(MouseButton::Left) => {
                self.mouse.selecting = false;
                // Switching to this pane is no reason to stop following.
                if self.prompt.is_some() || self.follow.is_some() && self.mouse.only_focuses() {
                    return;
                }
                self.interrupt(cx);
                let clicks = self.mouse.clicks(at);
                if self.picker.is_some() {
                    self.picker_click(at, bar_rows + rows + 1, window, cx);
                } else if event.row < bar_rows {
                    let columns = terminal::size().map_or(0, |(columns, _)| columns.into());
                    let labels = self.tabs.labels(&self.search_root, cx);
                    let clicked =
                        render::label_at(&labels, self.tabs.active_label(), columns, at.x);
                    let clicked = clicked.and_then(|label| self.tabs.at_label(label));
                    if let Some(tab) = clicked {
                        self.tabs.activate(tab);
                        self.focus_active(window, cx);
                    }
                } else if event.row < bar_rows + rows && !self.on_heading(event.row, cx) {
                    self.mouse.selecting = true;
                    self.send(event, clicks, window, cx);
                }
            }
            MouseEventKind::Drag(MouseButton::Left) if self.mouse.selecting => {
                self.send(event, 1, window, cx);
            }
            MouseEventKind::Up(MouseButton::Left) if self.mouse.selecting => {
                self.mouse.selecting = false;
                self.send(event, 1, window, cx);
            }
            _ => {}
        }
    }

    /// Zed's own headings have buttons there, which are not drawn here.
    fn on_heading(&self, row: u16, cx: &mut Context<Self>) -> bool {
        let row = u32::from(row - self.bar_rows());
        self.tab().editor.clone().update(cx, |editor, cx| {
            let top = editor.scroll_position(cx).y.max(0.) as u32;
            let snapshot = editor.display_snapshot(cx);
            snapshot.is_block_line(DisplayRow(top + row))
        })
    }

    fn scroll(&mut self, (x, y): (f64, f64), window: &mut Window, cx: &mut Context<Self>) {
        if let Some(picker) = self.picker.as_mut() {
            picker.scroll(y as isize);
            cx.notify();
            return;
        }
        self.interrupt(cx);
        self.tab().editor.clone().update(cx, |editor, cx| {
            let position = editor.scroll_position(cx);
            let position = point((position.x + x).max(0.), (position.y + y).max(0.));
            editor.set_scroll_position(position, window, cx);
        });
    }

    fn send(
        &mut self,
        event: MouseEvent,
        click_count: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let row = f32::from(event.row) - f32::from(self.bar_rows());
        let editor = self.tab().editor.clone();
        let columns = render::cells::editor_columns(window);
        let presses = matches!(event.kind, MouseEventKind::Down(_));
        let (character, scrolls) = editor.update(cx, |editor, cx| {
            let snapshot = editor.display_snapshot(cx);
            let mut scroll = editor.scroll_position(cx);
            let display_row = DisplayRow((scroll.y as f32 + row).max(0.) as u32);
            let first = render::cells::first_cell(editor, &snapshot, window, cx);
            let at = usize::from(event.column).saturating_sub(render::gutter(&snapshot));
            let character = render::cells::character_at(&snapshot, display_row, first + at);
            // The editor ignores a press that it thinks is outside of its window.
            let seen = render::cells::first_character(editor, cx);
            let scrolls = presses && !(seen..seen + columns).contains(&character);
            if scrolls {
                scroll.x = render::cells::character_at(&snapshot, display_row, first) as f64;
                editor.set_scroll_position(scroll, window, cx);
            }
            (character, scrolls)
        });
        let modifiers = Modifiers {
            alt: event.modifiers.contains(KeyModifiers::ALT),
            shift: event.modifiers.contains(KeyModifiers::SHIFT),
            ..Default::default()
        };
        let button = gpui::MouseButton::Left;
        // As for keys: dispatching re-enters `Root`.
        window.defer(cx, move |window, cx| {
            if scrolls {
                window.draw(cx).clear(cx);
            }
            let first = editor.update(cx, |editor, cx| render::cells::first_character(editor, cx));
            let position = point(
                px((character as f32 - first as f32) * CELL_WIDTH + 1.),
                px((row + 0.5) * CELL_HEIGHT),
            );
            let input = match event.kind {
                MouseEventKind::Down(_) => PlatformInput::MouseDown(MouseDownEvent {
                    button,
                    position,
                    modifiers,
                    click_count,
                    first_mouse: false,
                }),
                MouseEventKind::Up(_) => PlatformInput::MouseUp(MouseUpEvent {
                    button,
                    position,
                    modifiers,
                    click_count,
                }),
                _ => PlatformInput::MouseMove(MouseMoveEvent {
                    position,
                    pressed_button: Some(button),
                    modifiers,
                }),
            };
            window.dispatch_event(input, cx);
        });
    }
}

pub fn window_rows(window: &Window) -> u16 {
    (window.viewport_size().height / px(CELL_HEIGHT)).round() as u16
}
