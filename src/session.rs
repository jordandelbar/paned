//! Remembers a project's open files, cursors and unsent comments between runs.

use std::{
    fs,
    io::Write as _,
    os::unix::fs::OpenOptionsExt as _,
    path::{Path, PathBuf},
};

use anyhow::{Context as _, Result};
use gpui::{App, Context, TaskExt as _};
use language::{Bias, Point};
use serde::{Deserialize, Serialize};

use crate::{Root, render};

#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Session {
    files: Vec<File>,
    active: Option<PathBuf>,
    pub comments: Vec<SavedComment>,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
struct File {
    path: PathBuf,
    row: u32,
    column: u32,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct SavedComment {
    pub path: PathBuf,
    pub first_row: u32,
    pub last_row: u32,
    /// The first line's text, to find it again if the file has changed.
    pub line: String,
    pub text: String,
}

/// `$XDG_STATE_HOME/zedlib/%home%me%project.json`
fn file_for(folder: &Path) -> Option<PathBuf> {
    let state = std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| Some(std::env::home_dir()?.join(".local/state")))?;
    let name = folder.to_str()?.replace('/', "%");
    Some(state.join("zedlib").join(name + ".json"))
}

impl Session {
    pub fn load(folder: &Path) -> Result<Self> {
        let Some(path) = file_for(folder) else {
            return Ok(Self::default());
        };
        match fs::read(&path) {
            Ok(text) => {
                serde_json::from_slice(&text).with_context(|| format!("reading {}", path.display()))
            }
            Err(_) => Ok(Self::default()),
        }
    }

    fn store(&self, folder: &Path) -> Result<()> {
        let path = file_for(folder).context("no folder to save the session in")?;
        fs::create_dir_all(path.parent().unwrap_or(&path))?;
        // Replaced in one step, so that a crash cannot leave half a file.
        let half = path.with_extension(format!("{}.tmp", std::process::id()));
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&half)?;
        file.write_all(&serde_json::to_vec_pretty(self)?)?;
        fs::rename(&half, &path)?;
        Ok(())
    }
}

impl Root {
    fn current_session(&self, cx: &App) -> Session {
        // Opening a single file, as git does for a commit message, leaves the other files saved.
        let mut files = if self.whole_session {
            Vec::new()
        } else {
            self.session.files.clone()
        };
        for tab in &self.tabs {
            let Some(path) = &tab.path else { continue };
            let inside = path.strip_prefix(&self.search_root).ok();
            if inside.is_none_or(|path| path.starts_with(".git")) {
                continue;
            }
            let point = render::buffer_head(tab.editor.read(cx), cx);
            let file = File {
                path: path.clone(),
                row: point.row,
                column: point.column,
            };
            match files.iter_mut().find(|saved| saved.path == file.path) {
                Some(saved) => *saved = file,
                None => files.push(file),
            }
        }
        let active = self.tab().path.clone();
        let active = active.filter(|path| files.iter().any(|file| file.path == *path));
        Session {
            active: active.or_else(|| self.session.active.clone()),
            files,
            comments: self.saved_comments(cx),
        }
    }

    // ponytail: two zedlibs in one project share a session, and the last one to save wins.
    pub fn save_session(&mut self, cx: &App) {
        // Until everything is back, the saved session has more than this one.
        if self.restoring {
            return;
        }
        let session = self.current_session(cx);
        if session != self.session {
            if let Err(error) = session.store(&self.search_root) {
                self.notice = format!("session not saved: {error:#}");
            }
            self.session = session;
        }
    }

    /// Closing the terminal gives no chance to save, so files and comments are saved right away.
    pub fn autosave_session(&mut self, cx: &App) {
        let session = self.current_session(cx);
        let paths = |session: &Session| {
            let files = session.files.iter();
            files.map(|file| file.path.clone()).collect::<Vec<_>>()
        };
        if session.comments != self.session.comments || paths(&session) != paths(&self.session) {
            self.save_session(cx);
        }
    }

    pub fn restore_session(&mut self, cx: &mut Context<Self>) {
        let session = self.session.clone();
        self.restoring = true;
        let open = |path: &PathBuf, cx: &mut Context<Self>| {
            let path = path.clone();
            // Opening a missing file would create it on the next save.
            let buffer = path.is_file().then(|| {
                self.project
                    .update(cx, |project, cx| project.open_local_buffer(&path, cx))
            });
            async move { buffer?.await.ok() }
        };
        let mut files = Vec::new();
        for file in session.files.iter().filter(|_| self.whole_session) {
            files.push(open(&file.path, cx));
        }
        let mut commented = Vec::new();
        for comment in &session.comments {
            commented.push(open(&comment.path, cx));
        }
        let window = self.window;
        cx.spawn(async move |this, cx| {
            let files = futures::future::join_all(files).await;
            let commented = futures::future::join_all(commented).await;
            window.update(cx, |_, window, cx| {
                this.update(cx, |this, cx| {
                    let started_on = this.tab().path.clone();
                    for (file, buffer) in session.files.iter().zip(files) {
                        if let Some(buffer) = buffer {
                            this.show(buffer, Some(file.path.clone()), window, cx);
                        }
                    }
                    for tab in &this.tabs {
                        let mut saved = session.files.iter();
                        let Some(saved) = saved.find(|file| tab.path.as_ref() == Some(&file.path))
                        else {
                            continue;
                        };
                        let point = Point::new(saved.row, saved.column);
                        let point = tab.buffer.read(cx).clip_point(point, Bias::Left);
                        tab.editor.update(cx, |editor, cx| {
                            // Someone may have been faster.
                            if render::buffer_head(editor, cx) == Point::zero() {
                                editor.go_to_singleton_buffer_point(point, window, cx);
                            }
                        });
                    }
                    let shown = started_on.or(session.active.clone());
                    let shown = this.tabs.iter().position(|tab| tab.path == shown);
                    this.active = shown.unwrap_or(this.active);
                    this.focus_active(window, cx);
                    for (comment, buffer) in session.comments.iter().zip(commented) {
                        match buffer {
                            Some(buffer) => this.restore_comment(comment, buffer, cx),
                            None => {
                                let path = comment.path.display();
                                this.notice = format!("comment dropped, {path} is gone");
                            }
                        }
                    }
                    this.restoring = false;
                })
            })?
        })
        .detach_and_log_err(cx);
    }
}
