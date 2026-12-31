use std::path::{Path, PathBuf};

use gpui::{Context, Entity, Task, TaskExt as _, Window};
use language::Buffer;
use workspace::item::{Item as _, SaveOptions};

use super::{Root, tabs::Tab};
use crate::{
    features::{
        comments::counted,
        files::{FileIdentity, resolve_typed},
        substitute, trust,
    },
    zed::mode::Keys,
};

#[derive(Default)]
pub struct Save {
    pub all: bool,
    pub force: bool,
    pub quit: bool,
}

impl Root {
    pub fn quit(&mut self, cx: &mut Context<Self>) {
        if let Some(tab) = self.tabs.iter().find(|tab| tab.is_dirty(cx)) {
            self.notice = format!(
                "unsaved changes in {} ({} discards them)",
                tab.name(&self.search_root),
                Keys::name(":q!", cx)
            );
            cx.notify();
            return;
        }
        let diff_comments = self.unsent_diff_comments();
        if diff_comments > 0 {
            self.notice = format!(
                "unsent {} on diff ({} discards them)",
                counted(diff_comments),
                Keys::name(":q!", cx)
            );
            cx.notify();
            return;
        }
        self.save_session(cx);
        cx.quit();
    }

    pub fn open_file(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.open_then(path, cx, |_, _, _, _| {});
    }

    pub fn open_at(&mut self, path: PathBuf, point: language::Point, cx: &mut Context<Self>) {
        self.open_then(path, cx, move |this, _, window, cx| {
            this.tab().go_to(point, window, cx);
        });
    }

    pub fn review_file(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.open_then(path, cx, Self::review);
    }

    fn open_then(
        &mut self,
        path: PathBuf,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, Entity<Buffer>, &mut Window, &mut Context<Self>) + 'static,
    ) {
        // Reuse an already-open tab for the same file (e.g. a loose file whose folder worktree
        // was opened later by `space f` or `space /`, or a symlink to it) instead of creating a
        // duplicate buffer.
        let open = match self
            .tabs
            .with_file(&FileIdentity::of(&path))
            .and_then(Tab::buffer)
        {
            Some(buffer) => Task::ready(Ok(buffer.clone())),
            None => trust::open_local_buffer(&self.project, path.clone(), cx),
        };
        self.after(open, cx, move |this, opened, window, cx| {
            match opened {
                Ok(buffer) => {
                    this.remember_position(cx);
                    this.show(buffer.clone(), Some(path), window, cx);
                    then(this, buffer, window, cx);
                }
                Err(error) => this.notice = format!("cannot open {}: {error:#}", path.display()),
            }
            cx.notify();
        })
        .detach();
    }

    pub fn save(&mut self, how: Save, window: &mut Window, cx: &mut Context<Self>) {
        cx.notify();
        if !how.all && self.tab().is_read_only() {
            self.notice = "buffer is read-only".into();
            return;
        }
        let current = self.tab();
        let files = self
            .tabs
            .iter()
            .filter(|tab| match current.page() {
                _ if how.all => tab.path().is_some() && tab.is_dirty(cx),
                Some(page) => {
                    let on_page = |buffer| page.has(buffer, cx);
                    tab.is_dirty(cx) && tab.buffer().is_some_and(on_page)
                }
                None => tab.id() == current.id(),
            })
            .filter_map(|tab| Some((tab, tab.file()?)))
            .collect::<Vec<_>>();
        let unnamed = |tab: &Tab| tab.path().is_none() && tab.is_dirty(cx);
        let left_out = how.all && self.tabs.iter().any(unnamed);
        if files.iter().any(|(_, file)| file.path.is_none()) || files.is_empty() && left_out {
            self.notice = format!(
                "no file to save to ({} opens one)",
                Keys::name("space f", cx)
            );
            return;
        }
        if !how.force
            && let Some((tab, _)) = files
                .iter()
                .find(|(_, file)| file.buffer.read(cx).has_conflict())
        {
            let name = tab.name(&self.search_root);
            self.notice = format!(
                "{name} changed on disk ({} overwrites)",
                Keys::name(":w!", cx)
            );
            return;
        }
        let project = self.project.clone();
        let saves = files
            .into_iter()
            .map(|(tab, file)| (tab.editor.clone(), file.buffer.clone(), file.path.clone()))
            .collect::<Vec<_>>();
        for (_, _, path) in &saves {
            if let Some(parent) = path.as_deref().and_then(Path::parent)
                && !parent.as_os_str().is_empty()
                && !parent.exists()
                && let Err(error) = std::fs::create_dir_all(parent)
            {
                self.notice = format!("save failed: {error:#}");
                return;
            }
        }
        let saves = saves
            .into_iter()
            .map(|(editor, buffer, _)| {
                let save = editor.update(cx, |editor, cx| {
                    editor.save(SaveOptions::default(), project.clone(), window, cx)
                });
                (save, buffer)
            })
            .collect::<Vec<_>>();
        cx.spawn(async move |this, cx| {
            let mut notice = String::from(if left_out {
                "saved all but [no file]"
            } else {
                "saved"
            });
            let mut failed = false;
            for (save, buffer) in saves {
                if let Err(error) = save.await {
                    // A broken formatter must not keep the file from being written.
                    let plain = project.update(cx, |project, cx| project.save_buffer(buffer, cx));
                    match plain.await {
                        Ok(()) => notice = format!("saved unformatted: {error:#}"),
                        Err(error) => {
                            failed = true;
                            notice = format!("save failed: {error:#}");
                        }
                    }
                }
            }
            this.update(cx, |this, cx| {
                this.notice = notice;
                this.tabs.settle_hidden(cx);
                if how.quit && !failed {
                    this.quit(cx);
                }
                cx.notify();
            })
        })
        .detach_and_log_err(cx);
    }

    pub fn run_command(&mut self, command: &str, window: &mut Window, cx: &mut Context<Self>) {
        cx.notify();
        if let Some(substitute) = substitute::parse(command) {
            if let Err(error) = substitute.and_then(|command| self.substitute(command, cx)) {
                self.notice = format!("{error:#}");
            }
            return;
        }
        match command.trim() {
            "" => {}
            "w" => self.save(Save::default(), window, cx),
            "w!" => self.save(
                Save {
                    force: true,
                    ..Save::default()
                },
                window,
                cx,
            ),
            "wa" => self.save(
                Save {
                    all: true,
                    ..Save::default()
                },
                window,
                cx,
            ),
            "wq" | "x" => self.save(
                Save {
                    quit: true,
                    ..Save::default()
                },
                window,
                cx,
            ),
            "wqa" | "xa" => self.save(
                Save {
                    all: true,
                    quit: true,
                    ..Save::default()
                },
                window,
                cx,
            ),
            "bc" => self.close_buffer(window, cx),
            "bc!" => self.discard_buffer(window, cx),
            "q" | "qa" => self.quit(cx),
            "q!" | "qa!" => self.quit_and_discard(cx),
            "trust" => self.trust_project(cx),
            "untrust" => self.untrust_project(cx),
            other => {
                let (head, arg) = match other.split_once(char::is_whitespace) {
                    Some((head, rest)) => (head, Some(rest.trim())),
                    None => (other, None),
                };
                match (head, arg) {
                    ("e" | "edit" | "o" | "open", Some(path)) if !path.is_empty() => {
                        self.edit_path(path, cx);
                    }
                    ("e!" | "edit!" | "o!" | "open!", Some(path)) if !path.is_empty() => {
                        self.edit_path(path, cx);
                    }
                    ("e" | "edit" | "o" | "open", None | Some("")) => self.reload_buffer(false, cx),
                    ("e!" | "edit!" | "o!" | "open!", None | Some("")) => {
                        self.reload_buffer(true, cx);
                    }
                    _ => match other.parse::<u32>() {
                        Ok(line) => {
                            let point = language::Point::new(line.saturating_sub(1), 0);
                            self.tab().go_to(point, window, cx);
                        }
                        Err(_) => self.notice = format!("not a paned command: {other}"),
                    },
                }
            }
        }
        cx.notify();
    }

    fn edit_path(&mut self, raw: &str, cx: &mut Context<Self>) {
        match resolve_typed(&self.search_root, raw) {
            Ok(path) if path.is_dir() => {
                let shown = path.strip_prefix(&self.search_root).unwrap_or(&path);
                self.notice = format!("{} is a directory", shown.display());
            }
            Ok(path) => self.open_file(path, cx),
            Err(error) => self.notice = format!("cannot open {raw}: {error:#}"),
        }
    }

    fn reload_buffer(&mut self, force: bool, cx: &mut Context<Self>) {
        let tab = self.tab();
        let Some((path, buffer)) = tab.path().zip(tab.buffer()) else {
            self.notice = "no file to reload".into();
            return;
        };
        if !force && tab.is_dirty(cx) {
            self.notice = format!("unsaved changes ({} discards them)", Keys::name(":e!", cx));
            return;
        }
        if !path.exists() {
            self.notice = format!("{} does not exist on disk", tab.name(&self.search_root));
            return;
        }
        let buffers = [buffer.clone()].into_iter().collect();
        let reload = self
            .project
            .update(cx, |project, cx| project.reload_buffers(buffers, false, cx));
        self.after(reload, cx, |this, result, _, cx| {
            this.notice = match result {
                Ok(_) => "reloaded".into(),
                Err(error) => format!("reload failed: {error:#}"),
            };
            cx.notify();
        })
        .detach();
    }
}
