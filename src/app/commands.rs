use std::path::PathBuf;

use gpui::{Context, Entity, Task, TaskExt as _, Window};
use language::Buffer;
use workspace::item::{Item as _, SaveOptions};

use super::{Root, tabs::Tab};
use crate::{
    features::{navigation::real_path, substitute, trust},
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
        match self.tabs.iter().find(|tab| tab.is_dirty(cx)) {
            Some(tab) => {
                self.notice = format!(
                    "unsaved changes in {} ({} discards them)",
                    tab.name(&self.search_root),
                    Keys::name(":q!", cx)
                );
                cx.notify();
            }
            None => {
                self.save_session(cx);
                cx.quit();
            }
        }
    }

    pub fn open_file(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.open_then(path, cx, |_, _, _, _| {});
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
        let real = real_path(&path);
        let existing = self
            .tabs
            .iter()
            .find(|tab| tab.path.as_deref().map(real_path).as_ref() == Some(&real))
            .map(|tab| tab.buffer.clone());
        let open = match existing {
            Some(buffer) => Task::ready(Ok(buffer)),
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
        let tabs = self
            .tabs
            .iter()
            .enumerate()
            .filter(|(index, tab)| match &self.tab().overview {
                _ if how.all => tab.path.is_some() && tab.is_dirty(cx),
                Some(overview) => tab.is_dirty(cx) && overview.has(&tab.buffer, cx),
                None => *index == self.tabs.active(),
            })
            .map(|(_, tab)| tab)
            .collect::<Vec<_>>();
        let unnamed = |tab: &Tab| tab.path.is_none() && tab.is_dirty(cx);
        let left_out = how.all && self.tabs.iter().any(unnamed);
        if tabs.iter().any(|tab| tab.path.is_none()) || tabs.is_empty() && left_out {
            self.notice = format!(
                "no file to save to ({} opens one)",
                Keys::name("space f", cx)
            );
            return;
        }
        if !how.force
            && let Some(tab) = tabs.iter().find(|tab| tab.buffer.read(cx).has_conflict())
        {
            let name = tab.name(&self.search_root);
            self.notice = format!(
                "{name} changed on disk ({} overwrites)",
                Keys::name(":w!", cx)
            );
            return;
        }
        let project = self.project.clone();
        let saves = tabs
            .into_iter()
            .map(|tab| (tab.editor.clone(), tab.buffer.clone()))
            .collect::<Vec<_>>()
            .into_iter()
            .map(|(editor, buffer)| {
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
                this.settle_hidden(cx);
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
            other => match other.parse::<u32>() {
                Ok(line) => {
                    let point = language::Point::new(line.saturating_sub(1), 0);
                    self.tab().go_to(point, window, cx);
                }
                Err(_) => self.notice = format!("not a paned command: {other}"),
            },
        }
        cx.notify();
    }
}
