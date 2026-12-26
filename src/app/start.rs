//! Sets up Zed, and opens the project.

use std::{path::PathBuf, sync::Arc};

use anyhow::{Context as _, Result};
use client::{Client, UserStore};
use crossterm::terminal;
use futures::channel::mpsc;
use gpui::{
    App, AppContext as _, AsyncApp, Bounds, Context, Entity, Subscription, Task, Window,
    WindowBounds, WindowHandle, WindowOptions, px, size,
};
use language::{Buffer, LanguageRegistry};
use managed_resources::{
    ManagedResourceStore, ResourceCommand, ResourcePermission, ResourcePermissionRequest,
};
use project::{LocalProjectFlags, Project};
use theme::ActiveTheme as _;

use super::{
    CELL_HEIGHT, CELL_WIDTH, Message, Root, keys,
    tabs::{Tab, Tabs},
};
use crate::{
    features::{
        problems,
        session::{Saved, Session},
    },
    picker::{Kind, Picker},
    zed::{
        config,
        extensions::{self, Extensions},
    },
};

/// Returns what to tell first, such as a mistake in Zed's config.
pub fn init(cx: &mut App) -> Result<String> {
    release_channel::init(semver::Version::new(0, 1, 0), cx);
    let (helix, notice) = config::init(CELL_HEIGHT, cx)?;
    problems::init(cx);
    editor::init(cx);
    vim::init(cx);
    Ok(keys::bind(helix, cx)?.unwrap_or(notice))
}

/// `reserved` rows hold the buffer line and the status line.
pub fn window_size(columns: u16, rows: u16, reserved: u16) -> gpui::Size<gpui::Pixels> {
    let text_rows = rows.saturating_sub(reserved).max(1);
    size(
        px(f32::from(columns.max(1)) * CELL_WIDTH),
        px(f32::from(text_rows) * CELL_HEIGHT),
    )
}

/// Also returns why there are no extensions, if that is a problem.
fn new_project(cx: &mut App) -> (Entity<Project>, Option<Extensions>, Option<String>) {
    let mut notice = None;
    let client = Client::production(cx);
    let resources = cx.new(|_| {
        // Servers may run on an installed Node, but zedlib never installs or updates packages.
        ManagedResourceStore::new(Default::default(), |request, _| {
            let allowed = matches!(
                request,
                ResourcePermissionRequest::ExecuteCommand {
                    command: ResourceCommand::NodeBinaryPath(_) | ResourceCommand::NpmVersion(_),
                    ..
                }
            );
            Task::ready(if allowed {
                ResourcePermission::Allowed
            } else {
                ResourcePermission::Denied
            })
        })
    });
    let user_store = cx.new(|cx| UserStore::new(client.clone(), cx));
    let mut languages = LanguageRegistry::new(cx.background_executor().clone());
    languages.set_theme(cx.theme().clone());
    // Servers that Zed has already downloaded are reused. Nothing new is fetched, as this app
    // has no HTTP client.
    languages.set_language_server_download_dir(paths::languages_dir().clone());
    let languages = Arc::new(languages);
    let fs = fs::RealFs::new(None, cx.background_executor().clone());
    <dyn fs::Fs>::set_global(fs.clone(), cx);
    languages::init(languages.clone(), fs.clone(), resources.clone(), cx);
    let extensions = extensions::init(
        languages.clone(),
        fs.clone(),
        &client,
        resources.clone(),
        cx,
    );
    let extensions = match extensions {
        Ok(extensions) => Some(extensions),
        Err(error) => {
            notice = Some(format!("Zed extensions ignored: {error:#}"));
            None
        }
    };
    let project = Project::local(
        client,
        resources,
        user_store,
        languages,
        fs,
        // As in Zed, each project gets the environment of a shell in its folder, with direnv,
        // so that servers and compilers are the ones the project asks for.
        None,
        LocalProjectFlags {
            init_worktree_trust: false,
            watch_global_configs: false,
        },
        cx,
    );
    (project, extensions, notice)
}

fn subscriptions(
    project: &Entity<Project>,
    redraw: mpsc::UnboundedSender<Message>,
    window: &mut Window,
    cx: &mut Context<Root>,
) -> Vec<Subscription> {
    vec![
        cx.observe_pending_input(window, Root::pending_keys_changed),
        cx.observe_self(move |_, _| {
            // The receiver only goes away while quitting, with nothing left to draw.
            redraw.unbounded_send(Message::Redraw).ok();
        }),
        cx.observe(&project.read(cx).lsp_store(), |_, _, cx| cx.notify()),
        cx.subscribe(
            &project.read(cx).git_store().clone(),
            |this: &mut Root, _, _, cx| {
                if let Some(Picker {
                    kind: Kind::Changes,
                    ..
                }) = this.picker
                {
                    this.refresh_picker(cx);
                }
            },
        ),
        cx.subscribe(project, |this: &mut Root, _, event, cx| {
            if let project::Event::Toast { message, .. } = event {
                this.notice = message.clone();
                cx.notify();
            }
            if let project::Event::DiagnosticsUpdated { .. } = event {
                this.list_problems(cx);
            }
            if let project::Event::WorktreeUpdatedEntries(worktree, changes) = event {
                this.entries_changed(*worktree, changes, cx);
            }
            if matches!(
                event,
                project::Event::WorktreeUpdatedEntries(..) | project::Event::WorktreeAdded(_)
            ) {
                this.refresh_picker(cx);
            }
        }),
    ]
}

pub async fn open(
    path: PathBuf,
    notice: String,
    redraw: mpsc::UnboundedSender<Message>,
    cx: &mut AsyncApp,
) -> Result<WindowHandle<Root>> {
    let (project, extensions, problem) = cx.update(new_project);
    let mut notice = problem.unwrap_or(notice);

    // Zed finds git repositories by scanning a visible worktree, so open the repository root.
    let repository = path.ancestors().find(|dir| dir.join(".git").exists());
    let is_directory = path.is_dir();
    let search_root = match repository {
        Some(repository) => repository,
        None if is_directory => &path,
        None => path.parent().unwrap_or(&path),
    }
    .to_path_buf();
    // Zed looks up some project files, such as rust-toolchain.toml, relative to its own folder.
    std::env::set_current_dir(&search_root)
        .with_context(|| format!("opening {}", search_root.display()))?;
    if repository.is_some() || is_directory {
        project
            .update(cx, |project, cx| {
                project.find_or_create_worktree(&search_root, true, cx)
            })
            .await?;
    }
    let (buffer, path) = if is_directory {
        (cx.new(|cx| Buffer::local("", cx)), None)
    } else {
        let buffer = project
            .update(cx, |project, cx| project.open_local_buffer(&path, cx))
            .await
            .with_context(|| format!("opening {}", path.display()))?;
        (buffer, Some(path))
    };

    let saved = Saved::load(&search_root).unwrap_or_else(|error| {
        notice = format!("saved session ignored: {error:#}");
        Default::default()
    });

    let (columns, rows) = terminal::size()?;
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds {
            origin: Default::default(),
            size: window_size(columns, rows, 1),
        })),
        show: false,
        ..Default::default()
    };
    cx.open_window(options, move |window, cx| {
        cx.new(|cx| {
            let tab = Tab::new(project.clone(), buffer, path, window, cx);
            let focus_handle = gpui::Focusable::focus_handle(&tab.editor, cx);
            window.focus(&focus_handle, cx);
            let subscriptions = subscriptions(&project, redraw, window, cx);
            let mut root = Root {
                project,
                tabs: Tabs::new(tab),
                search_root,
                picker: None,
                changes: Default::default(),
                follow: None,
                mouse: Default::default(),
                comments: Vec::new(),
                jumps: Vec::new(),
                prompt: None,
                search: Default::default(),
                extensions,
                notice,
                explain: false,
                popup: Default::default(),
                hints: Default::default(),
                session: Session::new(saved, is_directory),
                window: window.window_handle(),
                _subscriptions: subscriptions,
            };
            root.restore_session(cx);
            root
        })
    })
    .await
}
