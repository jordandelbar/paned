use std::io;

use crossterm::{
    cursor::MoveTo,
    queue,
    style::{Attribute, Color, Print, SetAttribute, SetBackgroundColor, SetForegroundColor},
    terminal,
};
use gpui::{App, Hsla, Rgba};
use theme::{ActiveTheme as _, StatusColors, ThemeColors};
use unicode_width::UnicodeWidthChar as _;

use super::popup;
use crate::app::Root;

pub type Cell = gpui::Point<usize>;

pub struct Canvas {
    pub out: Vec<u8>,
    pub colors: ThemeColors,
    pub status: StatusColors,
    pub columns: usize,
    pub rows: usize,
    pub bar_rows: usize,
    pub text_rows: usize,
}

impl Canvas {
    pub fn new(root: &Root, cx: &App) -> io::Result<Self> {
        let (columns, rows) = terminal::size()?;
        let bar_rows = root.bar_rows();
        let status_rows = root.status_rows(columns, rows);
        Ok(Self {
            out: Vec::with_capacity(16 * 1024),
            colors: cx.theme().colors().clone(),
            status: cx.theme().status().clone(),
            columns: columns.into(),
            rows: rows.into(),
            bar_rows: bar_rows.into(),
            text_rows: rows.saturating_sub(status_rows + bar_rows).into(),
        })
    }

    pub fn start(&mut self, column: usize, row: usize, background: Hsla) -> io::Result<()> {
        queue!(self.out, MoveTo(column as u16, row as u16))?;
        self.restyle(background)
    }

    pub fn restyle(&mut self, background: Hsla) -> io::Result<()> {
        queue!(
            self.out,
            SetAttribute(Attribute::Reset),
            SetBackgroundColor(color(background))
        )
    }

    pub fn print(&mut self, foreground: Hsla, text: &str) -> io::Result<()> {
        queue!(self.out, SetForegroundColor(color(foreground)), Print(text))
    }

    pub fn blank(&mut self, columns: usize) -> io::Result<()> {
        queue!(self.out, Print(" ".repeat(columns)))
    }

    pub fn text(
        &mut self,
        text: &popup::Text,
        width: usize,
        background: Hsla,
        code_background: Hsla,
    ) -> io::Result<usize> {
        let mut used = 0;
        for (character, look) in text {
            let character = printable(*character);
            let cells = character.width().unwrap_or(0);
            if used + cells > width {
                break;
            }
            used += cells;
            let behind = if look.code {
                code_background
            } else {
                background
            };
            let foreground = background.blend(look.color.unwrap_or(self.colors.text));
            self.restyle(behind)?;
            queue!(self.out, SetForegroundColor(color(foreground)))?;
            if look.bold {
                queue!(self.out, SetAttribute(Attribute::Bold))?;
            }
            if look.italic {
                queue!(self.out, SetAttribute(Attribute::Italic))?;
            }
            queue!(self.out, Print(character))?;
        }
        Ok(used)
    }
}

/// Control characters are never forwarded: file contents and names must not drive the terminal.
pub fn printable(character: char) -> char {
    if character.is_control() {
        '\u{fffd}'
    } else {
        character
    }
}

pub fn color(color: Hsla) -> Color {
    let Rgba { r, g, b, .. } = color.into();
    let channel = |value: f32| (value.clamp(0., 1.) * 255.).round() as u8;
    Color::Rgb {
        r: channel(r),
        g: channel(g),
        b: channel(b),
    }
}

pub fn fit(text: &str, width: usize) -> String {
    let mut used = 0;
    text.chars()
        .map(|character| match character {
            '\t' => ' ',
            _ => printable(character),
        })
        .take_while(|character| {
            used += character.width().unwrap_or(0);
            used <= width
        })
        .collect()
}
