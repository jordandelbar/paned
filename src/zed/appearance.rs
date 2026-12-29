use std::io::{self, IsTerminal as _, Read as _, Write as _};
use std::time::{Duration, Instant};

use crossterm::event::{Event, KeyCode, KeyEventKind, KeyModifiers};
use gpui::WindowAppearance;

const TIMEOUT: Duration = Duration::from_millis(100);
const MAX_OSC_BODY: usize = 64;

pub struct Detected {
    pub appearance: WindowAppearance,
    /// True when the terminal was queried and did not finish replying before `TIMEOUT`,
    /// so a late OSC 11 reply may still arrive on stdin (e.g. over SSH).
    pub pending_reply: bool,
}

/// Detects whether the terminal has a light or dark background.
///
/// Must be called after enabling raw mode and before starting the input reader thread.
pub fn detect() -> Detected {
    let (appearance, pending_reply) = query_terminal();
    if let Some(appearance) = appearance {
        return Detected {
            appearance,
            pending_reply,
        };
    }
    if let Ok(value) = std::env::var("COLORFGBG")
        && let Some(appearance) = parse_colorfgbg(&value)
    {
        return Detected {
            appearance,
            pending_reply,
        };
    }
    Detected {
        appearance: WindowAppearance::Dark,
        pending_reply,
    }
}

/// Swallows a late OSC 11 reply (`ESC ] 11;... BEL` or `ST`) that crossterm would otherwise
/// split into `Alt+]` followed by literal keystrokes and `Ctrl+g` / `Alt+\`.
pub struct LateReplyFilter {
    active: bool,
    buffering: bool,
    events: Vec<Event>,
    text: String,
}

pub struct Filtered {
    pub events: Vec<Event>,
    pub appearance: Option<WindowAppearance>,
}

impl LateReplyFilter {
    pub fn new(active: bool) -> Self {
        Self {
            active,
            buffering: false,
            events: Vec::new(),
            text: String::new(),
        }
    }

    pub fn is_buffering(&self) -> bool {
        self.buffering
    }

    pub fn flush(&mut self) -> Vec<Event> {
        self.buffering = false;
        self.text.clear();
        std::mem::take(&mut self.events)
    }

    pub fn push(&mut self, event: Event) -> Filtered {
        if !self.active {
            return Filtered {
                events: vec![event],
                appearance: None,
            };
        }

        if !self.buffering {
            if is_osc_start(&event) {
                self.buffering = true;
                self.events.push(event);
                return Filtered {
                    events: Vec::new(),
                    appearance: None,
                };
            }
            return Filtered {
                events: vec![event],
                appearance: None,
            };
        }

        if is_osc_end(&event) {
            let text = std::mem::take(&mut self.text);
            if text.starts_with("11;") {
                self.buffering = false;
                self.events.clear();
                self.active = false;
                let appearance = parse_osc11(&format!("\x1b]{text}\x07"));
                return Filtered {
                    events: Vec::new(),
                    appearance,
                };
            }
            self.events.push(event);
            return Filtered {
                events: self.flush(),
                appearance: None,
            };
        }

        if let Some(character) = plain_ascii_char(&event)
            && self.text.len() < MAX_OSC_BODY
        {
            self.text.push(character);
            self.events.push(event);
            if is_valid_osc11_prefix(&self.text) {
                return Filtered {
                    events: Vec::new(),
                    appearance: None,
                };
            }
            return Filtered {
                events: self.flush(),
                appearance: None,
            };
        }

        self.events.push(event);
        Filtered {
            events: self.flush(),
            appearance: None,
        }
    }
}

fn is_osc_start(event: &Event) -> bool {
    matches!(
        event,
        Event::Key(key)
            if key.kind != KeyEventKind::Release
                && key.code == KeyCode::Char(']')
                && key.modifiers == KeyModifiers::ALT
    )
}

fn is_osc_end(event: &Event) -> bool {
    matches!(
        event,
        Event::Key(key)
            if key.kind != KeyEventKind::Release
                && ((key.code == KeyCode::Char('g') && key.modifiers == KeyModifiers::CONTROL)
                    || (key.code == KeyCode::Char('\\') && key.modifiers == KeyModifiers::ALT))
    )
}

fn plain_ascii_char(event: &Event) -> Option<char> {
    match event {
        Event::Key(key)
            if key.kind != KeyEventKind::Release
                && !key
                    .modifiers
                    .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) =>
        {
            match key.code {
                KeyCode::Char(character) if character.is_ascii_graphic() => Some(character),
                _ => None,
            }
        }
        _ => None,
    }
}

fn is_valid_osc11_prefix(text: &str) -> bool {
    const PREFIX: &str = "11;";
    if text.len() <= PREFIX.len() {
        PREFIX.starts_with(text)
    } else {
        text.starts_with(PREFIX)
    }
}

#[cfg(unix)]
fn query_terminal() -> (Option<WindowAppearance>, bool) {
    use std::os::fd::AsRawFd as _;

    if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        return (None, false);
    }
    let wrote = {
        let mut stdout = io::stdout().lock();
        // Query background color (OSC 11) and primary device attributes (DA1). Do not send
        // CSI ? 996 n: crossterm does not recognize its `?997;...n` reply and would scan past
        // it up to the first `c` in a late OSC 11 color, leaking the remainder as keystrokes.
        stdout
            .write_all(b"\x1b]11;?\x07\x1b[c")
            .and_then(|()| stdout.flush())
            .is_ok()
    };
    if !wrote {
        return (None, false);
    }

    let stdin = io::stdin();
    let fd = stdin.as_raw_fd();
    let mut handle = stdin.lock();
    let deadline = Instant::now() + TIMEOUT;
    let mut response = Vec::with_capacity(128);
    let mut chunk = [0u8; 64];

    while let Some(remaining) = deadline.checked_duration_since(Instant::now()) {
        let timeout_ms = remaining.as_millis().min(i32::MAX as u128) as i32;
        if !poll_readable(fd, timeout_ms) {
            break;
        }
        match handle.read(&mut chunk) {
            Ok(0) | Err(_) => break,
            Ok(count) => {
                response.extend_from_slice(&chunk[..count]);
                if has_da1_response(&response) || response.len() >= 1024 {
                    break;
                }
            }
        }
    }

    let timed_out = !has_da1_response(&response);
    (parse_response(&response), timed_out)
}

#[cfg(not(unix))]
fn query_terminal() -> (Option<WindowAppearance>, bool) {
    (None, false)
}

#[cfg(unix)]
fn poll_readable(fd: std::os::fd::RawFd, timeout_ms: i32) -> bool {
    const POLLIN: i16 = 0x0001;

    #[repr(C)]
    struct PollFd {
        fd: i32,
        events: i16,
        revents: i16,
    }

    unsafe extern "C" {
        fn poll(fds: *mut PollFd, nfds: usize, timeout: i32) -> i32;
    }

    let mut pfd = PollFd {
        fd,
        events: POLLIN,
        revents: 0,
    };
    // SAFETY: `pfd` is a valid, properly aligned `PollFd` pointer with length 1.
    let ready = unsafe { poll(&mut pfd, 1, timeout_ms) };
    ready > 0 && (pfd.revents & POLLIN) != 0
}

fn has_da1_response(bytes: &[u8]) -> bool {
    let mut index = 0;
    while index + 3 < bytes.len() {
        if bytes[index] == 0x1b && bytes[index + 1] == b'[' && bytes[index + 2] == b'?' {
            let mut cursor = index + 3;
            while cursor < bytes.len() && (bytes[cursor].is_ascii_digit() || bytes[cursor] == b';')
            {
                cursor += 1;
            }
            if cursor < bytes.len() && bytes[cursor] == b'c' {
                return true;
            }
        }
        index += 1;
    }
    false
}

fn parse_response(bytes: &[u8]) -> Option<WindowAppearance> {
    parse_osc11(&String::from_utf8_lossy(bytes))
}

fn parse_osc11(text: &str) -> Option<WindowAppearance> {
    let after = text.split("\x1b]11;").nth(1)?;
    let body = after
        .split('\x07')
        .next()
        .and_then(|part| part.split("\x1b\\").next())?;
    let rgb = body.strip_prefix("rgb:")?;
    let mut parts = rgb.split('/');
    let r = parse_hex_channel(parts.next()?)?;
    let g = parse_hex_channel(parts.next()?)?;
    let b = parse_hex_channel(parts.next()?)?;
    if parts.next().is_some() {
        return None;
    }
    let luminance = 0.2126 * r + 0.7152 * g + 0.0722 * b;
    Some(if luminance > 0.5 {
        WindowAppearance::Light
    } else {
        WindowAppearance::Dark
    })
}

fn parse_hex_channel(hex: &str) -> Option<f32> {
    if hex.is_empty() || hex.len() > 4 {
        return None;
    }
    let value = u32::from_str_radix(hex, 16).ok()?;
    let max = (1u32 << (4 * hex.len())) - 1;
    Some(value as f32 / max as f32)
}

fn parse_colorfgbg(value: &str) -> Option<WindowAppearance> {
    let background: u8 = value.rsplit(';').next()?.trim().parse().ok()?;
    match background {
        7 | 9..=15 => Some(WindowAppearance::Light),
        0..=6 | 8 => Some(WindowAppearance::Dark),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use crossterm::event::KeyEvent;

    use super::*;

    fn key(code: KeyCode, modifiers: KeyModifiers) -> Event {
        Event::Key(KeyEvent::new(code, modifiers))
    }

    #[test]
    fn parses_osc11_light_and_dark_colors() {
        assert_eq!(
            parse_response(b"\x1b]11;rgb:fdfd/f6f6/e3e3\x07\x1b[?62;c"),
            Some(WindowAppearance::Light)
        );
        assert_eq!(
            parse_response(b"\x1b]11;rgb:2828/2c2c/3434\x1b\\\x1b[?62;c"),
            Some(WindowAppearance::Dark)
        );
        assert_eq!(
            parse_response(b"\x1b]11;rgb:ff/ff/ff\x07"),
            Some(WindowAppearance::Light)
        );
        assert_eq!(
            parse_response(b"\x1b]11;rgb:0/0/0\x07"),
            Some(WindowAppearance::Dark)
        );
    }

    #[test]
    fn da1_detection_ignores_hex_c_inside_osc11() {
        assert!(!has_da1_response(b"\x1b]11;rgb:cccc/cccc/cccc\x07"));
        assert!(has_da1_response(
            b"\x1b]11;rgb:cccc/cccc/cccc\x07\x1b[?1;2c"
        ));
    }

    #[test]
    fn parses_colorfgbg_fallback() {
        assert_eq!(parse_colorfgbg("0;15"), Some(WindowAppearance::Light));
        assert_eq!(
            parse_colorfgbg("0;default;15"),
            Some(WindowAppearance::Light)
        );
        assert_eq!(parse_colorfgbg("0;7"), Some(WindowAppearance::Light));
        assert_eq!(parse_colorfgbg("15;0"), Some(WindowAppearance::Dark));
        assert_eq!(parse_colorfgbg("7;8"), Some(WindowAppearance::Dark));
        assert_eq!(parse_colorfgbg("invalid"), None);
    }

    #[test]
    fn late_reply_filter_swallows_osc11_and_extracts_appearance() {
        let mut filter = LateReplyFilter::new(true);
        let mut stream = vec![key(KeyCode::Char(']'), KeyModifiers::ALT)];
        stream.extend(
            "11;rgb:fdfd/f6f6/e3e3"
                .chars()
                .map(|c| key(KeyCode::Char(c), KeyModifiers::NONE)),
        );
        stream.push(key(KeyCode::Char('g'), KeyModifiers::CONTROL));

        let mut forwarded = Vec::new();
        let mut detected = None;
        for event in stream {
            let result = filter.push(event);
            forwarded.extend(result.events);
            detected = detected.or(result.appearance);
        }
        assert!(forwarded.is_empty());
        assert_eq!(detected, Some(WindowAppearance::Light));
        assert!(!filter.is_buffering());
    }

    #[test]
    fn late_reply_filter_swallows_st_terminated_osc11() {
        let mut filter = LateReplyFilter::new(true);
        let mut stream = vec![key(KeyCode::Char(']'), KeyModifiers::ALT)];
        stream.extend(
            "11;rgb:1010/1010/1010"
                .chars()
                .map(|c| key(KeyCode::Char(c), KeyModifiers::NONE)),
        );
        stream.push(key(KeyCode::Char('\\'), KeyModifiers::ALT));

        let mut forwarded = Vec::new();
        let mut detected = None;
        for event in stream {
            let result = filter.push(event);
            forwarded.extend(result.events);
            detected = detected.or(result.appearance);
        }
        assert!(forwarded.is_empty());
        assert_eq!(detected, Some(WindowAppearance::Dark));
    }

    #[test]
    fn late_reply_filter_passes_normal_alt_bracket_through() {
        let mut filter = LateReplyFilter::new(true);
        let first = filter.push(key(KeyCode::Char(']'), KeyModifiers::ALT));
        assert!(first.events.is_empty());
        assert!(filter.is_buffering());

        let second = filter.push(key(KeyCode::Char('x'), KeyModifiers::NONE));
        assert_eq!(second.events.len(), 2);
        assert_eq!(second.appearance, None);
        assert!(!filter.is_buffering());
    }
}
