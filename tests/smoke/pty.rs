use std::fs;
use std::io::{Read, Write};
use std::num::NonZero;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use portable_pty::{Child, CommandBuilder, MasterPty, PtySize, native_pty_system};
use tempfile::TempDir;
use vt100::Color;

const DEFAULT_TIMEOUT: Duration = Duration::from_secs(10);
const KEY_DELAY: Duration = Duration::from_millis(20);
// Paned puts these around every frame.
const FRAME_START: &[u8] = b"\x1b[?2026h";
const FRAME_END: &[u8] = b"\x1b[?2026l";

pub fn paned_binary() -> PathBuf {
    std::env::var_os("BINARY")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_BIN_EXE_paned")))
}

/// Isolated temporary workspace with Zed config/data/state/runtime folders and git helpers.
pub struct TestEnv {
    _temp: TempDir,
    work: PathBuf,
    project: PathBuf,
    config_dir: PathBuf,
    data_dir: PathBuf,
    state_dir: PathBuf,
    runtime_dir: PathBuf,
    #[cfg(target_os = "macos")]
    home_dir: PathBuf,
}

impl TestEnv {
    pub fn new() -> Self {
        let temp = TempDir::new().expect("create temp dir");
        // Resolve symlinks (macOS /var -> /private/var) so paths match real paths from paned.
        let work = fs::canonicalize(temp.path()).expect("canonicalize temp dir");
        let project = work.join("project");
        // Zed ignores the XDG folders on macOS. No symlinks, as file events come with the real path.
        #[cfg(target_os = "macos")]
        let home_dir = work.join("home");
        #[cfg(target_os = "macos")]
        let config_dir = home_dir.join(".config");
        #[cfg(not(target_os = "macos"))]
        let config_dir = work.join("config");
        let data_dir = work.join("data");
        let state_dir = work.join("state");
        let runtime_dir = work.join("runtime");

        fs::create_dir_all(config_dir.join("zed/themes")).expect("create zed themes dir");
        fs::create_dir_all(data_dir.join("zed")).expect("create zed data dir");
        fs::create_dir_all(&state_dir).expect("create state dir");
        fs::create_dir_all(&runtime_dir).expect("create runtime dir");
        fs::create_dir_all(&project).expect("create project dir");

        #[cfg(target_os = "macos")]
        {
            use std::os::unix::fs::PermissionsExt as _;
            fs::create_dir_all(home_dir.join("Library/Application Support/Zed"))
                .expect("create Zed data dir");
            // Found before the real clipboard.
            let bin = home_dir.join("bin");
            fs::create_dir_all(&bin).expect("create bin dir");
            for name in ["pbcopy", "pbpaste"] {
                let stub = bin.join(name);
                fs::write(&stub, "#!/bin/sh\nexit 1\n").expect("write clipboard stub");
                fs::set_permissions(&stub, fs::Permissions::from_mode(0o755))
                    .expect("make clipboard stub executable");
            }
        }

        Self {
            _temp: temp,
            work,
            project,
            config_dir,
            data_dir,
            state_dir,
            runtime_dir,
            #[cfg(target_os = "macos")]
            home_dir,
        }
    }

    #[allow(dead_code)]
    pub fn project_dir(&self) -> &Path {
        &self.project
    }

    pub fn write_settings(&self, json: &str) {
        fs::write(self.config_dir.join("zed/settings.json"), json).expect("write settings.json");
    }

    pub fn write_theme(&self, name: &str, json: &str) {
        fs::write(
            self.config_dir
                .join("zed/themes")
                .join(format!("{name}.json")),
            json,
        )
        .expect("write theme json");
    }

    pub fn write_file(&self, rel: &str, content: &str) {
        let path = self.project.join(rel);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("create parent dirs");
        }
        fs::write(path, content).expect("write project file");
    }

    pub fn clear_state(&self) {
        let _ = fs::remove_dir_all(&self.state_dir);
        fs::create_dir_all(&self.state_dir).expect("recreate state dir");
    }

    pub fn git_init(&self) {
        self.git(&["init", "-q"]);
    }

    pub fn git_commit_all(&self) {
        self.git(&["add", "."]);
        self.git(&[
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-qm",
            "init",
        ]);
    }

    fn git(&self, args: &[&str]) {
        let status = Command::new("git")
            .arg("-C")
            .arg(&self.project)
            .args(args)
            .status()
            .expect("run git");
        assert!(status.success(), "git {args:?} failed with {status}");
    }

    pub fn app(&self) -> SpawnBuilder<'_> {
        SpawnBuilder {
            env: self,
            cols: 80,
            rows: 24,
            trust: true,
            args: Vec::new(),
            extra_env: Vec::new(),
            cwd: None,
        }
    }
}

pub struct SpawnBuilder<'a> {
    env: &'a TestEnv,
    cols: u16,
    rows: u16,
    trust: bool,
    args: Vec<String>,
    extra_env: Vec<(String, String)>,
    cwd: Option<PathBuf>,
}

impl<'a> SpawnBuilder<'a> {
    pub fn size(mut self, cols: u16, rows: u16) -> Self {
        self.cols = cols;
        self.rows = rows;
        self
    }

    pub fn arg(mut self, arg: impl Into<String>) -> Self {
        self.args.push(arg.into());
        self
    }

    pub fn env(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.extra_env.push((key.into(), value.into()));
        self
    }

    pub fn restricted(mut self) -> Self {
        self.trust = false;
        self
    }

    pub fn spawn(self) -> PtySession {
        let pty_system = native_pty_system();
        let pair = pty_system
            .openpty(PtySize {
                rows: self.rows,
                cols: self.cols,
                pixel_width: 0,
                pixel_height: 0,
            })
            .expect("open PTY");

        let mut cmd = CommandBuilder::new(paned_binary());
        if self.trust {
            cmd.arg("--trust");
        }
        for arg in &self.args {
            cmd.arg(arg);
        }
        cmd.cwd(self.cwd.unwrap_or_else(|| self.env.project.clone()));

        // Mirror smoke-lib.sh: isolate from the developer's environment and clipboard.
        for removed in [
            "WAYLAND_DISPLAY",
            "DISPLAY",
            "HC_TERMINAL_ID",
            "TMUX",
            "COLORFGBG",
            "NO_COLOR",
        ] {
            cmd.env_remove(removed);
        }
        cmd.env("TERM", "xterm-256color");
        cmd.env("XDG_CONFIG_HOME", &self.env.config_dir);
        cmd.env("XDG_DATA_HOME", &self.env.data_dir);
        cmd.env("XDG_STATE_HOME", &self.env.state_dir);
        cmd.env("XDG_RUNTIME_DIR", &self.env.runtime_dir);

        #[cfg(target_os = "macos")]
        {
            if let Some(rustup) = std::env::var_os("RUSTUP_HOME") {
                cmd.env("RUSTUP_HOME", rustup);
            } else if let Some(home) = std::env::var_os("HOME") {
                cmd.env("RUSTUP_HOME", PathBuf::from(&home).join(".rustup"));
                cmd.env("CARGO_HOME", PathBuf::from(home).join(".cargo"));
            }
            if let Some(cargo) = std::env::var_os("CARGO_HOME") {
                cmd.env("CARGO_HOME", cargo);
            }
            cmd.env("HOME", &self.env.home_dir);
            let mut path = self.env.home_dir.join("bin").into_os_string();
            path.push(":");
            path.push(std::env::var_os("PATH").unwrap_or_default());
            cmd.env("PATH", path);
        }

        for (key, value) in self.extra_env {
            cmd.env(key, value);
        }

        let child = pair.slave.spawn_command(cmd).expect("spawn paned in PTY");
        // Drop slave immediately so master sees EOF when child exits.
        drop(pair.slave);

        let mut reader = pair.master.try_clone_reader().expect("clone PTY reader");
        let writer = pair.master.take_writer().expect("take PTY writer");

        let shared = Arc::new((
            Mutex::new(PtyState {
                parser: vt100::Parser::new(
                    NonZero::new(self.rows).expect("non-zero rows"),
                    NonZero::new(self.cols).expect("non-zero cols"),
                    0,
                ),
                raw_output: Vec::new(),
                shown: 0,
                eof: false,
            }),
            Condvar::new(),
        ));

        let reader_shared = Arc::clone(&shared);
        let reader_thread = thread::spawn(move || {
            let mut buf = [0u8; 4096];
            loop {
                match reader.read(&mut buf) {
                    Ok(0) | Err(_) => {
                        let (lock, cvar) = &*reader_shared;
                        let mut state = lock.lock().expect("lock PTY state");
                        state.eof = true;
                        let end = state.raw_output.len();
                        state.show_until(end);
                        cvar.notify_all();
                        break;
                    }
                    Ok(n) => {
                        let (lock, cvar) = &*reader_shared;
                        let mut state = lock.lock().expect("lock PTY state");
                        state.raw_output.extend_from_slice(&buf[..n]);
                        let end = state.shown + complete_len(&state.raw_output[state.shown..]);
                        state.show_until(end);
                        cvar.notify_all();
                    }
                }
            }
        });

        let _ = &self.env.work;

        PtySession {
            master: Some(pair.master),
            writer: Some(writer),
            child,
            shared,
            reader_thread: Some(reader_thread),
        }
    }
}

struct PtyState {
    parser: vt100::Parser,
    raw_output: Vec<u8>,
    /// How much of `raw_output` the parser has seen.
    shown: usize,
    eof: bool,
}

impl PtyState {
    fn show_until(&mut self, end: usize) {
        self.parser.process(&self.raw_output[self.shown..end]);
        self.shown = end;
    }
}

/// How much of `bytes` can be shown without a half-drawn frame.
fn complete_len(bytes: &[u8]) -> usize {
    let last = |needle: &[u8]| bytes.windows(needle.len()).rposition(|w| w == needle);
    if let Some(start) = last(FRAME_START)
        && last(FRAME_END).is_none_or(|end| end < start)
    {
        return start;
    }
    // The start of a frame can itself be cut in two.
    let cut = (1..FRAME_START.len())
        .rev()
        .find(|&len| bytes.ends_with(&FRAME_START[..len]))
        .unwrap_or(0);
    bytes.len() - cut
}

#[test]
fn half_drawn_frames_are_held_back() {
    assert_eq!(complete_len(b"plain"), 5);
    assert_eq!(complete_len(b"ab\x1b[?2026hhalf"), 2);
    assert_eq!(complete_len(b"ab\x1b[?20"), 2);
    assert_eq!(complete_len(b"\x1b[?2026hwhole\x1b[?2026l"), 21);
    assert_eq!(
        complete_len(b"\x1b[?2026hwhole\x1b[?2026l\x1b[?2026hhalf"),
        21
    );
}

#[allow(dead_code)]
#[derive(Clone, Copy)]
pub enum Key {
    Escape,
    Enter,
    Space,
    Tab,
    Char(char),
    Ctrl(char),
}

impl Key {
    fn to_bytes(self) -> Vec<u8> {
        match self {
            Key::Escape => vec![0x1b],
            Key::Enter => vec![b'\r'],
            Key::Space => vec![b' '],
            Key::Tab => vec![b'\t'],
            Key::Char(c) => c.to_string().into_bytes(),
            Key::Ctrl(c) => {
                let lower = c.to_ascii_lowercase() as u8;
                assert!(
                    lower.is_ascii_lowercase(),
                    "Key::Ctrl expects ASCII letter, got {c:?}"
                );
                vec![lower - b'a' + 1]
            }
        }
    }
}

pub struct PtySession {
    master: Option<Box<dyn MasterPty + Send>>,
    writer: Option<Box<dyn Write + Send>>,
    child: Box<dyn Child + Send + Sync>,
    shared: Arc<(Mutex<PtyState>, Condvar)>,
    reader_thread: Option<JoinHandle<()>>,
}

impl PtySession {
    pub fn send_bytes(&mut self, bytes: &[u8]) {
        let writer = self.writer.as_mut().expect("PTY writer open");
        writer.write_all(bytes).expect("write to PTY");
        writer.flush().expect("flush PTY");
    }

    pub fn type_text(&mut self, text: &str) {
        self.send_bytes(text.as_bytes());
    }

    pub fn send_keys(&mut self, keys: &[Key]) {
        for key in keys {
            self.send_bytes(&key.to_bytes());
            thread::sleep(KEY_DELAY);
        }
    }

    /// Sends an SGR left mouse click at 0-indexed `(col, row)`.
    pub fn click(&mut self, col: u16, row: u16) {
        let seq = format!(
            "\x1b[<0;{};{}M\x1b[<0;{};{}m",
            col + 1,
            row + 1,
            col + 1,
            row + 1
        );
        self.send_bytes(seq.as_bytes());
        thread::sleep(KEY_DELAY);
    }

    #[allow(dead_code)]
    pub fn resize(&mut self, cols: u16, rows: u16) {
        if let Some(master) = self.master.as_ref() {
            master
                .resize(PtySize {
                    rows,
                    cols,
                    pixel_width: 0,
                    pixel_height: 0,
                })
                .expect("resize PTY");
        }
        let (lock, _) = &*self.shared;
        let mut state = lock.lock().expect("lock PTY state");
        state.parser.screen_mut().set_size(
            NonZero::new(rows).expect("non-zero rows"),
            NonZero::new(cols).expect("non-zero cols"),
        );
    }

    pub fn screen_text(&self) -> String {
        let (lock, _) = &*self.shared;
        let state = lock.lock().expect("lock PTY state");
        state.parser.screen().contents()
    }

    pub fn row_text(&self, row: u16) -> String {
        let (lock, _) = &*self.shared;
        let state = lock.lock().expect("lock PTY state");
        row_string(state.parser.screen(), row)
    }

    /// Returns cursor position as 0-indexed `(col, row)`.
    pub fn cursor(&self) -> (u16, u16) {
        let (lock, _) = &*self.shared;
        let state = lock.lock().expect("lock PTY state");
        let (row, col) = state.parser.screen().cursor_position();
        (col, row)
    }

    pub fn raw_output(&self) -> Vec<u8> {
        let (lock, _) = &*self.shared;
        lock.lock().expect("lock PTY state").raw_output.clone()
    }

    fn wait_until<F>(&self, timeout: Duration, mut pred: F) -> bool
    where
        F: FnMut(&PtyState) -> bool,
    {
        let (lock, cvar) = &*self.shared;
        let deadline = Instant::now() + timeout;
        let mut state = lock.lock().expect("lock PTY state");
        loop {
            if pred(&state) {
                return true;
            }
            let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
                return false;
            };
            if state.eof {
                return pred(&state);
            }
            let (next_state, wait_res) = cvar
                .wait_timeout(state, remaining)
                .expect("condvar wait on PTY state");
            state = next_state;
            if wait_res.timed_out() {
                return pred(&state);
            }
        }
    }

    pub fn expect(&self, needle: &str, label: &str) {
        let ok = self.wait_until(DEFAULT_TIMEOUT, |state| {
            state.parser.screen().contents().contains(needle)
        });
        assert!(
            ok,
            "FAILED: {label} (expected {needle:?})\n--- screen ---\n{}\n--------------",
            self.screen_text()
        );
    }

    pub fn expect_not(&self, needle: &str, label: &str) {
        thread::sleep(Duration::from_millis(200));
        let screen = self.screen_text();
        assert!(
            !screen.contains(needle),
            "FAILED: {label} (unexpected {needle:?})\n--- screen ---\n{screen}\n--------------"
        );
    }

    /// Waits until cursor is at 0-indexed `(col, row)`.
    pub fn expect_cursor(&self, col: u16, row: u16, label: &str) {
        let ok = self.wait_until(DEFAULT_TIMEOUT, |state| {
            let (r, c) = state.parser.screen().cursor_position();
            c == col && r == row
        });
        let actual = self.cursor();
        assert!(
            ok,
            "FAILED: {label} (expected cursor ({col}, {row}), got {actual:?})\n--- screen ---\n{}\n--------------",
            self.screen_text()
        );
    }

    pub fn has_bg(&self, color: Color) -> bool {
        let (lock, _) = &*self.shared;
        let state = lock.lock().expect("lock PTY state");
        screen_has_bg(state.parser.screen(), color)
    }

    /// Waits until at least one cell on screen has the given RGB background color.
    pub fn expect_bg_color(&self, rgb: (u8, u8, u8), label: &str) {
        let target = Color::Rgb(rgb.0, rgb.1, rgb.2);
        let ok = self.wait_until(DEFAULT_TIMEOUT, |state| {
            screen_has_bg(state.parser.screen(), target)
        });
        assert!(
            ok,
            "FAILED: {label} (expected bg RGB {rgb:?})\n--- screen ---\n{}\n--------------",
            self.screen_text()
        );
    }

    /// Waits until the raw PTY output stream contains `needle`.
    pub fn expect_raw(&self, needle: &[u8], label: &str) {
        let ok = self.wait_until(DEFAULT_TIMEOUT, |state| {
            contains_bytes(&state.raw_output, needle)
        });
        assert!(
            ok,
            "FAILED: {label} (raw output missing {:?})",
            String::from_utf8_lossy(needle)
        );
    }

    /// Finds the first row containing `row_needle` and returns the background colors of every
    /// cell covered by `token` on that row.
    pub fn token_bgs(&self, row_needle: &str, token: &str) -> Vec<Color> {
        let (lock, _) = &*self.shared;
        let state = lock.lock().expect("lock PTY state");
        let screen = state.parser.screen();
        let (rows, cols) = screen.size();
        for row in 0..rows.get() {
            let mut text = String::new();
            let mut byte_to_col: Vec<(usize, u16)> = Vec::new();
            for col in 0..cols.get() {
                let Some(cell) = screen.cell(row, col) else {
                    continue;
                };
                if cell.is_wide_continuation() {
                    continue;
                }
                let start = text.len();
                let ch = cell.contents();
                if ch.is_empty() {
                    text.push(' ');
                } else {
                    text.push_str(ch);
                }
                byte_to_col.push((start, col));
            }
            if !text.contains(row_needle) {
                continue;
            }
            let Some(start_byte) = text.find(token) else {
                panic!("token {token:?} not found in row {text:?}");
            };
            let end_byte = start_byte + token.len();
            let mut colors = Vec::new();
            for (b, col) in byte_to_col {
                if b >= start_byte && b < end_byte {
                    colors.push(screen.cell(row, col).expect("cell").bgcolor());
                }
            }
            return colors;
        }
        panic!(
            "row containing {row_needle:?} not found\n--- screen ---\n{}\n--------------",
            screen.contents()
        );
    }

    pub fn wait_exit(&mut self, timeout: Duration) {
        let deadline = Instant::now() + timeout;
        loop {
            if let Some(status) = self.child.try_wait().expect("poll child status") {
                assert!(status.success(), "paned exited with {status}");
                return;
            }
            assert!(
                Instant::now() < deadline,
                "paned did not exit within {timeout:?}\n--- screen ---\n{}\n--------------",
                self.screen_text()
            );
            thread::sleep(Duration::from_millis(10));
        }
    }
}

impl Drop for PtySession {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        // Close master & writer so the reader thread unblocks if still active.
        drop(self.writer.take());
        drop(self.master.take());
        if let Some(handle) = self.reader_thread.take() {
            let _ = handle.join();
        }
    }
}

fn row_string(screen: &vt100::Screen, row: u16) -> String {
    let (_, cols) = screen.size();
    let mut out = String::new();
    for col in 0..cols.get() {
        if let Some(cell) = screen.cell(row, col)
            && !cell.is_wide_continuation()
        {
            let ch = cell.contents();
            if ch.is_empty() {
                out.push(' ');
            } else {
                out.push_str(ch);
            }
        }
    }
    out
}

fn screen_has_bg(screen: &vt100::Screen, target: Color) -> bool {
    let (rows, cols) = screen.size();
    for row in 0..rows.get() {
        for col in 0..cols.get() {
            if let Some(cell) = screen.cell(row, col)
                && cell.bgcolor() == target
            {
                return true;
            }
        }
    }
    false
}

pub fn contains_bytes(haystack: &[u8], needle: &[u8]) -> bool {
    !needle.is_empty() && haystack.windows(needle.len()).any(|w| w == needle)
}
