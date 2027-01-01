use std::{path::PathBuf, sync::Arc, time::Duration};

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
use project::{
    LocalProjectFlags, Project,
    git_store::{GitStoreEvent, RepositoryEvent},
    trusted_worktrees::TrustedWorktrees,
};
use theme::ActiveTheme as _;

use super::{
    CELL_HEIGHT, CELL_WIDTH, Message, Root, keys,
    tabs::{Tab, Tabs},
};
use crate::{
    features::{
        diff_view::DiffInput,
        problems,
        session::{Saved, Scope, Session},
        trust,
    },
    picker::{Kind, Picker},
    zed::{
        config,
        extensions::{self, Extensions},
    },
};

const CONFIG_INTERVAL: Duration = Duration::from_secs(1);

pub fn init(cx: &mut App) -> Result<String> {
    release_channel::init(semver::Version::new(0, 1, 0), cx);
    config::init(cx);
    let (settings, unread) = match config::settings() {
        Ok(settings) => (settings, None),
        Err(error) => (
            serde_json::json!({}),
            Some(format!("Zed settings ignored: {error:#}")),
        ),
    };
    let (mode, notice) = config::apply(settings, CELL_HEIGHT, cx);
    let mut notice = unread.unwrap_or(notice);
    problems::init(cx);
    editor::init(cx);
    vim::init(cx);
    let keymap = config::keymap(cx).unwrap_or_else(|error| {
        notice = format!("Zed keymap ignored: {error:#}");
        Vec::new()
    });
    keys::bind(mode, keymap, cx)?;
    Ok(notice)
}

impl Root {
    // Reads two small files each second, as they are often links that get replaced, which
    // file watchers miss. Changes to theme files are only seen together with one of those.
    fn watch_config(&self, cx: &mut Context<Self>) {
        let mut applied = config::Files::read();
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(CONFIG_INTERVAL).await;
                let files = config::Files::read();
                if files == applied {
                    continue;
                }
                applied = files;
                let updated = this.update(cx, |this, cx| {
                    this.notice = match this.apply_config(cx) {
                        Ok(notice) if notice.is_empty() => "Zed's new settings are in use".into(),
                        Ok(notice) => notice,
                        Err(error) => format!("Zed's new settings are not in use: {error:#}"),
                    };
                    cx.notify();
                });
                if updated.is_err() {
                    return;
                }
            }
        })
        .detach();
    }

    /// Changes nothing if a file has a mistake, as someone may be in the middle of editing it.
    fn apply_config(&mut self, cx: &mut Context<Self>) -> Result<String> {
        let settings = config::settings().context("settings.json")?;
        let keymap = config::keymap(cx).context("keymap.json")?;
        let (mode, notice) = config::apply(settings, CELL_HEIGHT, cx);
        trust::sync_setting(cx);
        keys::bind(mode, keymap, cx)?;
        let languages = self.project.read(cx).languages().clone();
        languages.set_theme(cx.theme().clone());
        Ok(notice)
    }

    /// Re-applies the theme when a slow terminal replies to the appearance query after startup.
    pub fn appearance_changed(&mut self, cx: &mut Context<Self>) {
        theme::SystemAppearance::init(cx);
        let _ = self.apply_config(cx);
        cx.notify();
    }
}

pub fn window_size(columns: u16, rows: u16, reserved: u16) -> gpui::Size<gpui::Pixels> {
    let text_rows = rows.saturating_sub(reserved).max(1);
    size(
        px(f32::from(columns.max(1)) * CELL_WIDTH),
        px(f32::from(text_rows) * CELL_HEIGHT),
    )
}

fn new_project(cx: &mut App) -> (Entity<Project>, Option<Extensions>, Option<String>) {
    let mut notice = None;
    let client = Client::production(cx);
    let resources = cx.new(|_| {
        // Servers may run on an installed Node, but paned never installs or updates packages.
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
            init_worktree_trust: true,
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
    let mut subs = vec![
        cx.observe_pending_input(window, Root::pending_keys_changed),
        cx.observe_self(move |_, _| {
            // The receiver only goes away while quitting, with nothing left to draw.
            redraw.unbounded_send(Message::Redraw).ok();
        }),
        cx.observe(&project.read(cx).lsp_store(), |_, _, cx| cx.notify()),
        cx.subscribe(
            &project.read(cx).git_store().clone(),
            |this: &mut Root, _, event, cx| {
                if matches!(
                    event,
                    GitStoreEvent::RepositoryUpdated(
                        _,
                        RepositoryEvent::StatusesChanged | RepositoryEvent::HeadChanged,
                        _
                    )
                ) {
                    this.refresh_overview(cx);
                }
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
    ];
    if let Some(trusted) = TrustedWorktrees::try_get_global(cx) {
        subs.push(cx.subscribe(&trusted, |_, _, _, cx| cx.notify()));
    }
    subs
}

pub async fn open(
    path: PathBuf,
    trust: bool,
    initial_diff: Option<DiffInput>,
    notice: String,
    redraw: mpsc::UnboundedSender<Message>,
    cx: &mut AsyncApp,
) -> Result<WindowHandle<Root>> {
    let mut notice = cx.update(|cx| trust::init(&path, cx)).unwrap_or(notice);
    let (project, extensions, problem) = cx.update(new_project);
    if let Some(problem) = problem {
        notice = problem;
    }

    // Prefer `.git` so a nested `.zed` folder inside a repository does not shrink the root.
    let project_root = path
        .ancestors()
        .find(|dir| dir.join(".git").exists())
        .or_else(|| path.ancestors().find(|dir| dir.join(".zed").exists()));
    let is_directory = path.is_dir();
    let has_project_root = project_root.is_some() || is_directory;
    let search_root = match project_root {
        Some(root) => root,
        None if is_directory => &path,
        None => path.parent().unwrap_or(&path),
    }
    .to_path_buf();
    // Zed looks up some project files, such as rust-toolchain.toml, relative to its own folder.
    std::env::set_current_dir(&search_root)
        .with_context(|| format!("opening {}", search_root.display()))?;
    if trust {
        let target = if has_project_root {
            &search_root
        } else {
            &path
        };
        cx.update(|cx| trust::trust_for_session(target, &project, cx));
    }
    if has_project_root {
        project
            .update(cx, |project, cx| {
                project.find_or_create_worktree(&search_root, true, cx)
            })
            .await?;
    } else {
        // Open loose files as a visible single-file worktree so Zed enforces trust checks
        // (invisible worktrees skip trust checks and would start language servers immediately).
        project
            .update(cx, |project, cx| {
                project.find_or_create_worktree(&path, true, cx)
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

    let session = if initial_diff.is_some() {
        Session::new(Saved::default(), Scope::Nothing)
    } else {
        let saved = Saved::load(&search_root).unwrap_or_else(|error| {
            notice = format!("saved session ignored: {error:#}");
            Default::default()
        });
        let scope = if is_directory {
            Scope::Project
        } else {
            Scope::SingleFile
        };
        Session::new(saved, scope)
    };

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
                has_project_root,
                picker: None,
                changes: Default::default(),
                diff_generation: 0,
                follow: None,
                mouse: Default::default(),
                comments: Default::default(),
                jumps: Vec::new(),
                prompt: None,
                search: Default::default(),
                extensions,
                notice,
                viewer: None,
                explain: false,
                popup: Default::default(),
                hints: Default::default(),
                session,
                window: window.window_handle(),
                _subscriptions: subscriptions,
            };
            if let Some(diff) = initial_diff {
                root.show_diff(diff, cx);
            } else {
                root.restore_session(cx);
            }
            root.watch_config(cx);
            root
        })
    })
    .await
}
