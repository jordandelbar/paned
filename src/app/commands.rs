use std::path::{Component, Path, PathBuf};

use anyhow::Result;
use gpui::{Context, Entity, Task, TaskExt as _, Window};
use language::Buffer;
use workspace::item::{Item as _, SaveOptions};

use super::{Root, tabs::Tab};
use crate::{
    features::{comments::counted, navigation::real_path, substitute, trust},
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
        if !how.all && self.tab().is_read_only() {
            self.notice = "buffer is read-only".into();
            return;
        }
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
            .map(|tab| (tab.editor.clone(), tab.buffer.clone(), tab.path.clone()))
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
        match resolve_path(&self.search_root, raw) {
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
        let Some(path) = tab.path.clone() else {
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
        let buffers = [tab.buffer.clone()].into_iter().collect();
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

pub fn expand_tilde(raw: &str) -> PathBuf {
    if raw == "~" {
        return std::env::home_dir().unwrap_or_else(|| PathBuf::from(raw));
    }
    if let Some(rest) = raw.strip_prefix("~/")
        && let Some(home) = std::env::home_dir()
    {
        return home.join(rest);
    }
    PathBuf::from(raw)
}

pub fn resolve_path(root: &Path, raw: &str) -> Result<PathBuf> {
    let expanded = expand_tilde(raw);
    let combined = if expanded.is_absolute() {
        expanded
    } else {
        root.join(expanded)
    };
    let clean = normalize_lexical(&std::path::absolute(&combined)?);
    if let Ok(real) = clean.canonicalize() {
        return Ok(real);
    }
    // Canonicalize the deepest existing ancestor so symlinks and `..` match compiler paths
    // even when creating a file inside directories that do not exist yet.
    let mut missing = Vec::new();
    let mut current = clean.as_path();
    while !current.exists() {
        let Some(name) = current.file_name() else {
            return Ok(clean);
        };
        missing.push(name.to_os_string());
        let Some(parent) = current.parent() else {
            return Ok(clean);
        };
        current = parent;
    }
    let mut resolved = current
        .canonicalize()
        .unwrap_or_else(|_| current.to_path_buf());
    for part in missing.into_iter().rev() {
        resolved.push(part);
    }
    Ok(resolved)
}

fn normalize_lexical(path: &Path) -> PathBuf {
    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                normalized.pop();
            }
            other => normalized.push(other.as_os_str()),
        }
    }
    normalized
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_relative_and_nested_new_paths() {
        let dir = std::env::temp_dir().join(format!("paned-resolve-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("src")).unwrap();
        let real_dir = dir.canonicalize().unwrap();

        assert_eq!(
            resolve_path(&dir, "src/new.rs").unwrap(),
            real_dir.join("src/new.rs")
        );
        assert_eq!(
            resolve_path(&dir, "src/../brand/new/file.rs").unwrap(),
            real_dir.join("brand/new/file.rs")
        );

        let _ = std::fs::remove_dir_all(&dir);
    }
}
