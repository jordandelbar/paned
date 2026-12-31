//! gpui's platform for a terminal: a window that nobody sees, and the system clipboard, which gpui
//! does not reach without a display connection of its own.

use std::{
    cell::RefCell,
    ffi::OsString,
    io::{self, Read as _, Write as _},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    rc::Rc,
    sync::{Arc, Mutex, mpsc},
    time::Duration,
};

use anyhow::Result;
use base64::Engine as _;
use futures::channel::oneshot;
use gpui::{
    ActivityGuard, AnyWindowHandle, ClipboardItem, CursorStyle, ForegroundExecutor,
    PathPromptOptions, Platform, PlatformDisplay, PlatformInfo, PlatformKeyboardLayout,
    PlatformTextSystem, PlatformWindow, Task, WindowAppearance, WindowParams,
};

use super::window::TerminalWindow;

/// A clipboard owner that hangs must not freeze the editor for longer than this.
const TIMEOUT: Duration = Duration::from_millis(500);

pub struct TerminalPlatform {
    headless: Rc<dyn Platform>,
    appearance: Arc<Mutex<WindowAppearance>>,
    /// The last copies, which know more than their text, such as the cursor each part came from.
    clipboard: RefCell<Option<ClipboardItem>>,
    primary: RefCell<Option<ClipboardItem>>,
    #[cfg(target_os = "macos")]
    quit: RefCell<Option<Box<dyn FnMut() -> bool>>>,
}

impl TerminalPlatform {
    pub fn new(headless: Rc<dyn Platform>, appearance: Arc<Mutex<WindowAppearance>>) -> Self {
        Self {
            headless,
            appearance,
            clipboard: RefCell::default(),
            primary: RefCell::default(),
            #[cfg(target_os = "macos")]
            quit: RefCell::default(),
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Board {
    Clipboard,
    Primary,
}

impl Board {
    fn name(self) -> &'static str {
        match self {
            Self::Clipboard => "clipboard",
            Self::Primary => "primary",
        }
    }
}

/// Apple's programs go by the locale, and without one they garble everything but ASCII.
fn utf8(program: &str) -> Command {
    let mut command = Command::new(program);
    command.env("LC_ALL", "en_US.UTF-8");
    command
}

fn copy_command(board: Board) -> Option<Command> {
    let set = |name| std::env::var_os(name).is_some_and(|value| !value.is_empty());
    if cfg!(target_os = "macos") {
        Some(utf8("pbcopy"))
    } else if set("WAYLAND_DISPLAY") {
        let mut command = Command::new("wl-copy");
        command.args(["--type", "text/plain"]);
        command.args((board == Board::Primary).then_some("--primary"));
        Some(command)
    } else if set("DISPLAY") {
        let mut command = Command::new("xclip");
        command.args(["-in", "-selection"]);
        command.arg(board.name());
        Some(command)
    } else {
        None
    }
}

fn paste_command(board: Board) -> Option<Command> {
    let mut command = match copy_command(board)?.get_program().to_str()? {
        "pbcopy" => return Some(utf8("pbpaste")),
        "wl-copy" => {
            let mut command = Command::new("wl-paste");
            command.args(["--no-newline", "--type", "text"]);
            command.args((board == Board::Primary).then_some("--primary"));
            return Some(command);
        }
        program => Command::new(program),
    };
    command.args(["-out", "-selection"]);
    command.arg(board.name());
    Some(command)
}

fn run(mut command: Command, input: Option<String>) -> Option<String> {
    let mut child = command
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        // Copying leaves a process behind that serves the text, and it would keep a pipe open.
        .stdout(if input.is_some() {
            Stdio::null()
        } else {
            Stdio::piped()
        })
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let (sender, receiver) = mpsc::channel();
    std::thread::spawn(move || {
        if let (Some(input), Some(mut stdin)) = (input, child.stdin.take()) {
            stdin.write_all(input.as_bytes()).ok();
        }
        let mut output = Vec::new();
        if let Some(mut stdout) = child.stdout.take() {
            stdout.read_to_end(&mut output).ok();
        }
        if child.wait().is_ok_and(|status| status.success()) {
            sender.send(output).ok();
        }
    });
    String::from_utf8(receiver.recv_timeout(TIMEOUT).ok()?).ok()
}

fn copy(last: &RefCell<Option<ClipboardItem>>, item: ClipboardItem, board: Board) {
    if let Some(text) = item.text().filter(|text| !text.is_empty())
        && copy_command(board)
            .and_then(|command| run(command, Some(text.clone())))
            .is_none()
    {
        // Without a clipboard program, as over ssh, ask the terminal.
        let kind = match board {
            Board::Clipboard => 'c',
            Board::Primary => 'p',
        };
        let text = base64::engine::general_purpose::STANDARD.encode(text);
        let mut stdout = io::stdout().lock();
        write!(stdout, "\x1b]52;{kind};{text}\x07")
            .and_then(|()| stdout.flush())
            .ok();
    }
    last.replace(Some(item));
}

fn paste(last: &RefCell<Option<ClipboardItem>>, board: Board) -> Option<ClipboardItem> {
    let last = last.borrow().clone();
    let system = paste_command(board).and_then(|command| run(command, None));
    match system {
        // Terminals rarely let programs read the clipboard, so without one keep to our own copies.
        None => last,
        Some(text) if last.as_ref().and_then(ClipboardItem::text).as_ref() == Some(&text) => last,
        Some(text) => Some(ClipboardItem::new_string(text)),
    }
}

/// Methods with a default that suits a terminal are left alone.
impl Platform for TerminalPlatform {
    fn read_from_clipboard(&self) -> Option<ClipboardItem> {
        paste(&self.clipboard, Board::Clipboard)
    }
    fn write_to_clipboard(&self, item: ClipboardItem) {
        copy(&self.clipboard, item, Board::Clipboard);
    }
    #[cfg(any(target_os = "linux", target_os = "freebsd"))]
    fn read_from_primary(&self) -> Option<ClipboardItem> {
        paste(&self.primary, Board::Primary)
    }
    #[cfg(any(target_os = "linux", target_os = "freebsd"))]
    fn write_to_primary(&self, item: ClipboardItem) {
        copy(&self.primary, item, Board::Primary);
    }
    #[cfg(target_os = "macos")]
    fn read_from_find_pasteboard(&self) -> Option<ClipboardItem> {
        self.primary.borrow().clone()
    }
    #[cfg(target_os = "macos")]
    fn write_to_find_pasteboard(&self, item: ClipboardItem) {
        self.primary.replace(Some(item));
    }

    fn platform_info(&self) -> PlatformInfo {
        self.headless.platform_info()
    }
    fn foreground_executor(&self) -> ForegroundExecutor {
        self.headless.foreground_executor()
    }
    fn text_system(&self) -> Arc<dyn PlatformTextSystem> {
        self.headless.text_system()
    }
    #[cfg(not(target_os = "macos"))]
    fn run(&self, on_finish_launching: Box<dyn 'static + FnOnce()>) {
        self.headless.run(on_finish_launching)
    }
    #[cfg(not(target_os = "macos"))]
    fn quit(&self) {
        self.headless.quit()
    }
    #[cfg(not(target_os = "macos"))]
    fn on_quit(&self, callback: Box<dyn FnMut() -> bool>) {
        self.headless.on_quit(callback)
    }
    #[cfg(target_os = "macos")]
    fn run(&self, on_finish_launching: Box<dyn 'static + FnOnce()>) {
        on_finish_launching();
        super::run_loop::run();
        let quit = self.quit.take();
        if let Some(mut quit) = quit {
            quit();
        }
    }
    #[cfg(target_os = "macos")]
    fn quit(&self) {
        super::run_loop::stop();
    }
    #[cfg(target_os = "macos")]
    fn on_quit(&self, callback: Box<dyn FnMut() -> bool>) {
        self.quit.replace(Some(callback));
    }
    fn restart(&self, binary_path: Option<PathBuf>, arguments: Vec<OsString>) {
        self.headless.restart(binary_path, arguments)
    }
    fn activate(&self, ignoring_other_apps: bool) {
        self.headless.activate(ignoring_other_apps)
    }
    fn hide(&self) {
        self.headless.hide()
    }
    fn displays(&self) -> Vec<Rc<dyn PlatformDisplay>> {
        self.headless.displays()
    }
    fn primary_display(&self) -> Option<Rc<dyn PlatformDisplay>> {
        self.headless.primary_display()
    }
    fn on_displays_changed(&self, callback: Box<dyn FnMut()>) {
        self.headless.on_displays_changed(callback)
    }
    fn active_window(&self) -> Option<AnyWindowHandle> {
        self.headless.active_window()
    }
    fn open_window(
        &self,
        _: AnyWindowHandle,
        options: WindowParams,
    ) -> Result<Box<dyn PlatformWindow>> {
        Ok(Box::new(TerminalWindow::new(&options)))
    }
    fn window_appearance(&self) -> WindowAppearance {
        self.appearance
            .lock()
            .map(|appearance| *appearance)
            .unwrap_or(WindowAppearance::Dark)
    }
    fn open_url(&self, url: &str) {
        self.headless.open_url(url)
    }
    fn on_open_urls(&self, callback: Box<dyn FnMut(Vec<String>)>) {
        self.headless.on_open_urls(callback)
    }
    fn register_url_scheme(&self, url: &str) -> Task<Result<()>> {
        self.headless.register_url_scheme(url)
    }
    fn prompt_for_paths(
        &self,
        options: PathPromptOptions,
    ) -> oneshot::Receiver<Result<Option<Vec<PathBuf>>>> {
        self.headless.prompt_for_paths(options)
    }
    fn prompt_for_new_path(
        &self,
        directory: &Path,
        suggested_name: Option<&str>,
    ) -> oneshot::Receiver<Result<Option<PathBuf>>> {
        self.headless.prompt_for_new_path(directory, suggested_name)
    }
    fn reveal_path(&self, path: &Path) {
        self.headless.reveal_path(path)
    }
    fn open_with_system(&self, path: &Path) {
        self.headless.open_with_system(path)
    }
    fn on_reopen(&self, callback: Box<dyn FnMut()>) {
        self.headless.on_reopen(callback)
    }
    fn prevent_idle_sleep(&self, reason: &str) -> Task<Result<ActivityGuard>> {
        self.headless.prevent_idle_sleep(reason)
    }
    fn app_path(&self) -> Result<PathBuf> {
        self.headless.app_path()
    }
    fn path_for_auxiliary_executable(&self, name: &str) -> Result<PathBuf> {
        self.headless.path_for_auxiliary_executable(name)
    }
    fn set_cursor_style(&self, style: CursorStyle) {
        self.headless.set_cursor_style(style)
    }
    fn hide_cursor_until_mouse_moves(&self) {
        self.headless.hide_cursor_until_mouse_moves()
    }
    fn is_cursor_visible(&self) -> bool {
        self.headless.is_cursor_visible()
    }
    fn should_auto_hide_scrollbars(&self) -> bool {
        self.headless.should_auto_hide_scrollbars()
    }
    fn write_credentials(&self, url: &str, username: &str, password: &[u8]) -> Task<Result<()>> {
        self.headless.write_credentials(url, username, password)
    }
    fn read_credentials(&self, url: &str) -> Task<Result<Option<(String, Vec<u8>)>>> {
        self.headless.read_credentials(url)
    }
    fn delete_credentials(&self, url: &str) -> Task<Result<()>> {
        self.headless.delete_credentials(url)
    }
    fn keyboard_layout(&self) -> Box<dyn PlatformKeyboardLayout> {
        self.headless.keyboard_layout()
    }
    fn on_keyboard_layout_change(&self, callback: Box<dyn FnMut()>) {
        self.headless.on_keyboard_layout_change(callback)
    }
}
