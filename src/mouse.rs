//! Mouse input. Zed's own editor element does the selecting, from cells translated to its pixels.

use std::time::{Duration, Instant};

use crossterm::event::{KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use editor::{Editor, display_map::DisplayRow};
use gpui::{
    Context, Modifiers, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, PlatformInput, Point,
    Window, point, px,
};
use unicode_width::UnicodeWidthChar as _;

use crate::{CELL_HEIGHT, CELL_WIDTH, Root, render};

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
    /// When, where and how many times in a row the button was last pressed.
    last: Option<(Instant, (u16, u16), usize)>,
    /// The button went down on text, so a drag selects.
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

    fn clicks(&mut self, at: (u16, u16)) -> usize {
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
        let in_popup = self.popup.columns.contains(&usize::from(event.column))
            && self.popup.rows.contains(&usize::from(event.row));
        let wheel = match event.kind {
            MouseEventKind::ScrollUp => -SCROLL_ROWS as isize,
            MouseEventKind::ScrollDown => SCROLL_ROWS as isize,
            _ => 0,
        };
        if wheel != 0 && in_popup && self.picker.is_none() && self.scroll_popup(wheel, cx) {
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
                let clicks = self.mouse.clicks((event.column, event.row));
                if self.picker.is_some() {
                    let at = (event.column, event.row);
                    self.picker_click(at, bar_rows + rows + 1, window, cx);
                } else if event.row < bar_rows {
                    let columns = (window.viewport_size().width / px(CELL_WIDTH)).round() as usize;
                    let labels = self.tab_labels(cx);
                    let clicked =
                        render::label_at(&labels, self.active, columns, event.column.into());
                    if let Some(index) = clicked {
                        self.active = index;
                        self.focus_active(window, cx);
                    }
                } else if event.row < bar_rows + rows {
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

    fn scroll(&mut self, (x, y): (f64, f64), window: &mut Window, cx: &mut Context<Self>) {
        if let Some(picker) = self.picker.as_mut() {
            let last = picker.matches.len().saturating_sub(1);
            picker.selected = picker.selected.saturating_add_signed(y as isize).min(last);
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
        let bar_rows = self.bar_rows();
        let position = self.tab().editor.clone().update(cx, |editor, cx| {
            pixels(editor, event.column, event.row, bar_rows, cx)
        });
        let modifiers = Modifiers {
            alt: event.modifiers.contains(KeyModifiers::ALT),
            shift: event.modifiers.contains(KeyModifiers::SHIFT),
            ..Default::default()
        };
        let button = gpui::MouseButton::Left;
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
        // As for keys: dispatching re-enters `Root`.
        window.defer(cx, move |window, cx| {
            window.dispatch_event(input, cx);
        });
    }
}

fn window_rows(window: &Window) -> u16 {
    (window.viewport_size().height / px(CELL_HEIGHT)).round() as u16
}

/// Where the editor drew the character in a cell. It gives every character the same width, unlike
/// the terminal.
fn pixels(
    editor: &mut Editor,
    column: u16,
    row: u16,
    bar_rows: u16,
    cx: &mut Context<Editor>,
) -> Point<Pixels> {
    let snapshot = editor.display_snapshot(cx);
    let scroll = editor.scroll_position(cx);
    let row = f32::from(row) - f32::from(bar_rows);
    let display_row = (scroll.y as f32 + row).max(0.) as u32;
    let first_column = scroll.x.max(0.) as usize;
    let cell = usize::from(column).saturating_sub(render::gutter(&snapshot)) + first_column;
    let mut end = 0;
    let mut character = 0;
    if display_row <= snapshot.max_point().row().0 {
        character = snapshot
            .text_chunks(DisplayRow(display_row))
            .flat_map(str::chars)
            .take_while(|character| *character != '\n')
            .take_while(|character| {
                end += character.width().unwrap_or(1);
                end <= cell
            })
            .count();
    }
    point(
        px((character as f32 - first_column as f32) * CELL_WIDTH + 1.),
        px((row + 0.5) * CELL_HEIGHT),
    )
}
