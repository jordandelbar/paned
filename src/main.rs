mod app;
mod multiplexer;
mod picker;
mod render;

mod features {
    pub mod changes;
    pub mod comments;
    pub mod diff_view;
    pub mod edits;
    pub mod files;
    pub mod follow;
    pub mod hints;
    pub mod ipc;
    pub mod navigation;
    pub mod only;
    pub mod overview;
    pub mod preview;
    pub mod problems;
    pub mod project_search;
    pub mod search;
    pub mod session;
    pub mod state;
    pub mod substitute;
    pub mod trust;
}

mod zed {
    pub mod appearance;
    pub mod clipboard;
    pub mod config;
    pub mod extensions;
    pub mod mode;
    #[cfg(target_os = "macos")]
    pub mod run_loop;
    pub mod window;
}

use std::{
    ffi::OsString,
    fs::File,
    io::{self, IsTerminal as _, Read as _, Write as _},
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
    sync::{
        Arc, Mutex,
        mpsc::{Sender, SyncSender, channel, sync_channel},
    },
    time::Duration,
};

use anyhow::{Context as _, Result, bail};
use crossterm::{
    cursor::{SetCursorStyle, Show},
    event::{self, DisableBracketedPaste, EnableBracketedPaste},
    execute,
    style::Print,
    terminal,
};
use editor::scroll::Autoscroll;
use futures::{
    StreamExt as _,
    channel::{mpsc, oneshot},
};
use gpui::AsyncApp;
use signal_hook::{
    consts::{SIGINT, SIGQUIT},
    flag,
    low_level::unregister,
};

use app::{Message, mouse, start};
use features::{diff_view::DiffInput, files, ipc};
use zed::clipboard;

const USAGE: &str = "usage: paned [--trust] [file | directory]
       paned reply <id> <answer>
       paned --diff [--title <title>] [patch-file]
       paned --send-diff [--title <title>] [patch-file]

  Settings, theme, key bindings and vim, helix or no such mode come from Zed's own config, also when it
  changes while paned runs, but the keys below stay as they are. Pause after space, g, ] or [ to
  see what can come next.

  Projects start restricted (no project settings, language servers or git) until trusted with :trust,
  --trust for one run, or Zed's session.trust_all_worktrees setting.

  --diff opens a unified diff from stdin or a file in a read-only multi-file view (with syntax
  highlighting and word-level diffs; enter or g space opens the live file on disk).
  --send-diff sends a unified diff to an already-running paned in the same herdr tab or space, tmux
  window or session, or project.

  Without a file, the files, cursors and unsent comments from last time in this project come back.
  Unsaved edits do too if the terminal was closed, and undo takes them out again.

  space f, ctrl-p             find a file (normal mode, anywhere)
  space b, g n, g p           pick a buffer, next, previous (shift-l and shift-h too)
  :bc :bc!                    close the buffer, discarding changes
  :w :wa :q :q! :wq :<line>   save, save all, quit, go to line
  :trust :untrust             trust or untrust this project (enables project settings, LSP and git)
  :e <path> :o <path>         open or create a file (tab completes paths; :e! reloads)
  g d, g r, ctrl-o            definition, all references on one page, back
  space k, space r, space a   docs, rename, code actions (helix mode)
  space d                     the full error or warning on this line, or else the next one
  ] d, [ d                    next and previous error or warning, in full
  space s, space S            list the functions, types and so on in the file, or in the project
  space e                     list the project's errors and warnings
  space v                     read the markdown file in mddog, or in the program that
                              paned.markdown_viewer in Zed's settings names
  space i                     show or hide inlay hints in this file (vim and helix mode only)
  / ? n N                     search with a regex, smart case (esc clears the highlights)
  *                           search for the word (vim) or the selection (helix)
  space /                     search the whole project while you type (also g / in vim): enter goes to
                              the page with the results, n N and g space work there, esc goes back
  :s/old/new/g                replace on the selected lines (:%s in the file, :2,5s on lines 2 to 5),
                              or with :%s on a page with changes or results, everywhere on it
  :%s//new/g                  replace what the last search found
  ctrl-d, ctrl-u              scroll a box with docs or errors that does not fit
  ctrl-s                      save (vim insert mode keeps Zed's own binding)
  space q                     ask about the selection or follow up (empty removes an unsent one)
  tab                         while asking: with a copy of the agent's chat, which knows why but
                              costs more, then another discussion here, or another agent
  space Q, :resolve           resolve the discussions here (still readable)
  space A                     archive them, so that no box opens here, or show them again
  :forget :forget!            delete the discussions here for good, also open ones
  space t                     all discussions on one page (:archived for the archived ones)
  ] q, [ q                    next and previous discussion in this file or on this page
  space m                     comment on the selected lines for the agent (empty removes it)
  tab                         while commenting on a discussion: leave it out, or take it along
  space M                     send the comments to the agent in this herdr tab or space, or in
                              this tmux window or session (tmux 3.7 or later), where a draft in
                              the agent's prompt gets sent along
  mouse                       click, drag, double-click, wheel; also in pickers and the buffer line

  Changes since the last commit             helix        vim
  list the changed files                    space g      space g
  all changes on one page, g space opens    space G      space G
  the same since main or any commit         space L      space L
  on those pages, go to one of the files    space g      space g
  on those pages, only some of the files    :only src/ *.rs !*.lock (:only for all of them)
  follow changes on disk, any key stops     space F      space F
  clear the highlight on followed text,
  or hide the change shown by ] g           esc          esc
  show or hide every change in the file     space D      space D
  show or hide the change at the cursor     g o          d o
  next / previous change, shown in full     ] g / [ g    ] c / [ c
  stage or unstage it (saves the file)      g O          d O
  put the original text back                g R          d p

  Without vim_mode or helix_mode in Zed's settings, typing is just typing. What is space and a
  letter above is then alt and that letter (alt-m to comment, alt-M to send), except for these:

  alt-i, f8, alt-p            docs, the next error in full, search the project
  alt-r, alt-a, f12           rename, code actions, definition (ctrl-o goes back)
  ctrl-s, ctrl-w, ctrl-q      save, close the file, quit
  ctrl-f, f3, f4              search in the file, next, previous
  ctrl-h                      replace, as old/new/g
  ctrl-g                      a line number, or any command from above such as q! or wa
  alt-., alt-,                next and previous change
  alt-y, alt-Y                stage or unstage it (saves the file)
  alt-enter                   open the file from the page with all changes or search results";

const PAUSE_INTERVAL: Duration = Duration::from_millis(100);

struct TerminalGuard;

impl TerminalGuard {
    fn enter() -> io::Result<Self> {
        terminal::enable_raw_mode()?;
        let guard = Self;
        set_up_screen()?;
        Ok(guard)
    }
}

fn set_up_screen() -> io::Result<()> {
    execute!(
        io::stdout(),
        terminal::EnterAlternateScreen,
        terminal::SetTitle("Paned"),
        EnableBracketedPaste,
        Print(mouse::ENABLE)
    )
}

fn restore_terminal() {
    let restored = execute!(
        io::stdout(),
        Print(mouse::DISABLE),
        DisableBracketedPaste,
        SetCursorStyle::DefaultUserShape,
        Show,
        terminal::LeaveAlternateScreen
    )
    .and_then(|()| terminal::disable_raw_mode());
    if let Err(error) = restored {
        eprintln!("could not restore the terminal: {error}");
    }
}

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        restore_terminal();
    }
}

/// Asks the thread that reads the terminal to stop. It says so on the channel that it gets, and goes
/// on once the other end is gone.
type Pauses = Sender<SyncSender<()>>;

/// Lends the terminal to another program until that quits, while the rest of paned goes on.
async fn lend_terminal(mut command: Command, pauses: &Pauses) -> Result<io::Result<Output>> {
    let (reader, paused) = sync_channel(0);
    pauses.send(reader).ok();
    paused.recv().ok();
    // What it says when it fails would be gone with the next frame.
    command.stdout(Stdio::inherit()).stderr(Stdio::piped());
    command.stdin(if io::stdin().is_terminal() {
        Stdio::inherit()
    } else {
        // It was a patch.
        File::open("/dev/tty")?.into()
    });
    // Outside raw mode ctrl-c is for every program in the terminal, and would end paned too. The
    // other program does not inherit this.
    let ignored = [SIGINT, SIGQUIT].map(|signal| flag::register(signal, Default::default()));
    restore_terminal();
    let (sender, quit) = oneshot::channel();
    std::thread::spawn(move || sender.send(command.output()));
    let output = quit.await;
    terminal::enable_raw_mode()?;
    set_up_screen()?;
    for signal in ignored.into_iter().flatten() {
        unregister(signal);
    }
    Ok(output?)
}

struct Launch {
    path: PathBuf,
    trust: bool,
    initial_diff: Option<DiffInput>,
}

async fn run(
    launch: Launch,
    notice: String,
    appearance: Arc<Mutex<gpui::WindowAppearance>>,
    redraw: mpsc::UnboundedSender<Message>,
    mut messages: mpsc::UnboundedReceiver<Message>,
    pauses: Pauses,
    cx: &mut AsyncApp,
) -> Result<()> {
    let window = start::open(
        launch.path,
        launch.trust,
        launch.initial_diff,
        notice,
        redraw.clone(),
        cx,
    )
    .await?;
    let search_root = window.read_with(cx, |root, _| root.search_root.clone())?;
    let _ipc = ipc::listen(search_root, redraw);
    loop {
        if let Some(command) = window.update(cx, |root, _, _| root.viewer.take())? {
            let program = command.get_program().display().to_string();
            let problem = match lend_terminal(command, &pauses).await? {
                Ok(output) if output.status.success() => None,
                Ok(output) => {
                    let said = String::from_utf8_lossy(&output.stderr);
                    let said = said.lines().find(|line| !line.trim().is_empty());
                    let said = said.map(String::from);
                    Some(said.unwrap_or_else(|| format!("{program}: {}", output.status)))
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound => Some(format!(
                    "{program} is not installed (paned.markdown_viewer in Zed's settings can name another)"
                )),
                Err(error) => Some(format!("{program}: {error}")),
            };
            if let Some(problem) = problem {
                window.update(cx, |root, _, _| root.notice = problem)?;
            }
        }
        let (columns, rows) = terminal::size()?;
        window.update(cx, |root, window, cx| {
            // Zed's editor does not know about the line numbers, and would wrap text too late.
            let editor = root.tab().editor.clone();
            let gutter = editor.update(cx, |editor, cx| {
                render::gutter(&editor.display_snapshot(cx))
            });
            let reserved = root.status_rows(columns, rows) + root.bar_rows();
            let columns = columns.saturating_sub(gutter as u16);
            let size = start::window_size(columns, rows, reserved);
            if window.viewport_size() != size {
                if root.prompt.is_some() {
                    // A prompt that grows must not cover the lines that it is about.
                    editor.update(cx, |editor, cx| {
                        editor.request_autoscroll(Autoscroll::newest(), cx);
                    });
                }
                window.resize(size);
                window.bounds_changed(cx);
            }
            window.defer(cx, |window, cx| window.draw(cx).clear(cx));
        })?;
        window.update(cx, |root, window, cx| {
            root.preview_symbol(window, cx);
            root.find_deleted_lines(cx);
            let frame = render::frame(root, window, cx)?;
            let mut stdout = io::stdout().lock();
            stdout.write_all(&frame)?;
            stdout.flush()
        })??;

        let mut next = messages.next().await;
        // Handle everything already queued before drawing again, so key repeat cannot lag.
        while let Some(message) = next {
            match message {
                Message::Terminal(event) => window.update(cx, |root, window, cx| {
                    root.handle_event(event, window, cx);
                })?,
                Message::Appearance(detected) => {
                    if let Ok(mut current) = appearance.lock() {
                        *current = detected;
                    }
                    window.update(cx, |root, _, cx| root.appearance_changed(cx))?;
                }
                Message::Reply { id, text, result } => {
                    let accepted =
                        window.update(cx, |root, _, cx| root.receive_reply(&id, text, cx))?;
                    let _ = result.send(accepted);
                }
                Message::ShowDiff(diff) => {
                    window.update(cx, |root, _, cx| root.show_diff(diff, cx))?;
                }
                Message::TerminalClosed => {
                    window.update(cx, |root, _, cx| root.save_session(cx))?;
                    bail!("terminal closed")
                }
                Message::Redraw => {}
            }
            next = messages.try_recv().ok();
        }
        window.update(cx, |root, _, cx| {
            root.autosave_session(cx);
        })?;
    }
}

fn read_diff_source(file: Option<&OsString>) -> Result<String> {
    match file {
        Some(path) if path != "-" => std::fs::read_to_string(path)
            .with_context(|| format!("reading {}", Path::new(path).display())),
        _ => {
            let mut raw = String::new();
            io::stdin()
                .read_to_string(&mut raw)
                .context("reading diff from stdin")?;
            Ok(raw)
        }
    }
}

fn main() -> Result<()> {
    let mut file: Option<OsString> = None;
    let mut trust = false;
    let mut diff_mode = false;
    let mut send_diff = false;
    let mut title: Option<String> = None;
    let mut args = std::env::args_os().skip(1);
    while let Some(argument) = args.next() {
        match argument.to_str() {
            Some("-h" | "--help") => {
                println!("{USAGE}");
                return Ok(());
            }
            // Zed's shell environment loader runs this executable in the project's shell.
            Some("--printenv") => {
                util::shell_env::print_env();
                return Ok(());
            }
            Some("reply") if file.is_none() && !diff_mode && !send_diff && args.len() > 0 => {
                let id = args
                    .next()
                    .and_then(|s| s.into_string().ok())
                    .context("missing reply id")?;
                let answer = args
                    .next()
                    .and_then(|s| s.into_string().ok())
                    .context("expected one quoted answer")?;
                if args.next().is_some() {
                    bail!("usage: paned reply <id> <answer>");
                }
                return ipc::reply(id, answer);
            }
            Some("--trust") => trust = true,
            Some("--diff") => diff_mode = true,
            Some("--send-diff") => send_diff = true,
            Some("--title") => {
                let value = args
                    .next()
                    .and_then(|value| value.into_string().ok())
                    .context("--title requires a UTF-8 argument")?;
                title = Some(value);
            }
            _ if file.is_none() => file = Some(argument),
            _ => bail!("{USAGE}"),
        }
    }
    if diff_mode && send_diff {
        bail!("--diff and --send-diff cannot be used together");
    }
    if send_diff {
        let raw = read_diff_source(file.as_ref())?;
        let cwd = std::env::current_dir()?;
        return ipc::send_diff(title, raw, &cwd);
    }
    let initial_diff = if diff_mode {
        let raw = read_diff_source(file.take().as_ref())?;
        Some(DiffInput { title, raw })
    } else {
        None
    };
    let path = files::resolve(Path::new(&file.unwrap_or_else(|| ".".into())))?;

    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        restore_terminal();
        default_hook(info);
    }));

    let guard = TerminalGuard::enter()?;
    let detected = zed::appearance::detect();
    let appearance = Arc::new(Mutex::new(detected.appearance));
    let (sender, receiver) = mpsc::unbounded();
    let (pauses, pause_requests) = channel::<SyncSender<()>>();
    std::thread::spawn({
        let sender = sender.clone();
        let pending_reply = detected.pending_reply;
        move || {
            let mut filter = zed::appearance::LateReplyFilter::new(pending_reply);
            loop {
                if let Ok(paused) = pause_requests.try_recv() {
                    paused.send(()).ok();
                    // Nobody takes this one, so it waits until the terminal is back.
                    paused.send(()).ok();
                }
                if filter.is_buffering() {
                    match event::poll(Duration::from_millis(50)) {
                        Ok(false) => {
                            for buffered in filter.flush() {
                                if sender.unbounded_send(Message::Terminal(buffered)).is_err() {
                                    return;
                                }
                            }
                            continue;
                        }
                        Err(_) => break,
                        Ok(true) => {}
                    }
                }
                // Without a limit, a pause would have to wait for a key.
                match event::poll(PAUSE_INTERVAL) {
                    Ok(false) => continue,
                    Err(_) => break,
                    Ok(true) => {}
                }
                let Ok(event) = event::read() else {
                    break;
                };
                let filtered = filter.push(event);
                if let Some(late) = filtered.appearance
                    && sender.unbounded_send(Message::Appearance(late)).is_err()
                {
                    return;
                }
                for event in filtered.events {
                    if sender.unbounded_send(Message::Terminal(event)).is_err() {
                        return;
                    }
                }
            }
            sender.unbounded_send(Message::TerminalClosed).ok();
        }
    });

    let failure = Arc::new(std::sync::Mutex::new(None));
    let platform =
        clipboard::TerminalPlatform::new(gpui_platform::current_platform(true), appearance.clone());
    gpui::Application::with_platform(std::rc::Rc::new(platform))
        .with_assets(assets::Assets)
        .run({
            let failure = failure.clone();
            move |cx| {
                let initialized = start::init(cx);
                cx.spawn(async move |cx| {
                    let result = match initialized {
                        Ok(notice) => {
                            run(
                                Launch {
                                    path,
                                    trust,
                                    initial_diff,
                                },
                                notice,
                                appearance,
                                sender,
                                receiver,
                                pauses,
                                cx,
                            )
                            .await
                        }
                        Err(error) => Err(error),
                    };
                    if let Err(error) = result
                        && let Ok(mut failure) = failure.lock()
                    {
                        *failure = Some(error);
                    }
                    cx.update(|cx| cx.quit());
                })
                .detach();
            }
        });
    drop(guard);
    let failure = failure.lock().ok().and_then(|mut failure| failure.take());
    failure.map_or(Ok(()), Err)
}
