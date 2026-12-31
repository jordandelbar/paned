use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    time::Duration,
};

use anyhow::{Context as _, Result};
use fs::MTime;
use gpui::{App, Context, Entity, Task, Window};
use language::{Bias, Buffer, Point};
use serde::{Deserialize, Serialize};

use super::{
    files::{FileIdentity, FilePath},
    state, trust,
};
use crate::app::{Root, tabs::Tabs};

/// The most typing that a crash or a closed terminal can lose.
// Writes the whole text of each unsaved file; save only the edits if huge files lag.
const DELAY: Duration = Duration::from_millis(500);

#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Saved {
    files: Vec<File>,
    active: Option<FilePath>,
    pub comments: Vec<SavedComment>,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
struct File {
    path: FilePath,
    row: u32,
    column: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    unsaved: Option<Unsaved>,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
struct Unsaved {
    text: String,
    /// When the file they were made to was written, in seconds and nanoseconds. A later version of
    /// the file is a conflict.
    written: Option<(u64, u32)>,
}

impl Unsaved {
    fn of(buffer: &Buffer) -> Option<Self> {
        buffer.is_dirty().then(|| Self {
            text: buffer.text(),
            written: buffer
                .saved_mtime()
                .and_then(|time| time.to_seconds_and_nanos_for_persistence()),
        })
    }
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct SavedComment {
    pub path: PathBuf,
    pub first_row: u32,
    pub last_row: u32,
    /// The first line's text, to find it again if the file has changed.
    pub line: String,
    #[serde(default)]
    pub removed: Option<String>,
    pub text: String,
}

/// Every folder has a file of its own. A `%` stands for a slash, unless the name starts with `=`.
fn file_for(folder: &Path) -> Option<PathBuf> {
    let folder = folder.to_str()?;
    let name = if folder.contains('%') {
        format!("={}", folder.replace('%', "%25").replace('/', "%2F"))
    } else {
        folder.replace('/', "%")
    };
    state::path(&(name + ".json"))
}

impl Saved {
    pub fn load(folder: &Path) -> Result<Self> {
        file_for(folder).map_or_else(|| Ok(Self::default()), |path| state::load(&path))
    }

    fn store(&self, folder: &Path) -> Result<()> {
        let path = file_for(folder).context("no folder to save the session in")?;
        state::store(&path, self)
    }
}

/// How much of the last session comes back, and is saved again.
#[derive(Clone, Copy, PartialEq)]
pub enum Scope {
    Project,
    /// Opening a single file, as git does for a commit message, leaves the other files saved.
    SingleFile,
    /// Looking at a patch neither reads nor writes the project's session.
    Nothing,
}

#[derive(PartialEq)]
enum Phase {
    /// Until everything is back, the saved session has more than this one.
    Restoring,
    Open,
    /// Quitting without the unsaved edits.
    Discarding,
}

pub struct Session {
    /// What the file on disk has.
    saved: Saved,
    /// What was last written, or failed to be.
    attempted: Saved,
    scope: Scope,
    phase: Phase,
    /// Edits from last time, to files that are not open yet.
    unsaved: HashMap<FileIdentity, Unsaved>,
    timer: Option<Task<()>>,
}

impl Session {
    pub fn new(saved: Saved, scope: Scope) -> Self {
        let files = saved.files.iter();
        let unsaved =
            files.filter_map(|file| Some((file.path.identity().clone(), file.unsaved.clone()?)));
        Self {
            unsaved: unsaved.collect(),
            attempted: saved.clone(),
            saved,
            scope,
            phase: Phase::Open,
            timer: None,
        }
    }

    pub fn is_restoring(&self) -> bool {
        self.phase == Phase::Restoring
    }

    fn snapshot(&self, tabs: &Tabs, root: &Path, comments: Vec<SavedComment>, cx: &App) -> Saved {
        let mut files = self.saved.files.clone();
        for file in &mut files {
            file.unsaved = self.unsaved.get(file.path.identity()).cloned();
        }
        files.retain(|file| self.scope != Scope::Project || file.unsaved.is_some());
        for tab in tabs.iter() {
            let Some((path, buffer)) = tab.path().zip(tab.buffer()) else {
                continue;
            };
            let unsaved = Unsaved::of(buffer.read(cx));
            let unsaved = unsaved.filter(|_| self.phase != Phase::Discarding);
            let remember = match path.strip_prefix(root) {
                Ok(path) => !path.starts_with(".git"),
                Err(_) => unsaved.is_some(),
            };
            if !remember {
                files.retain(|file| !file.path.is_same_file(path));
                continue;
            }
            let point = tab.cursor(cx);
            let file = File {
                path: path.clone(),
                row: point.row,
                column: point.column,
                unsaved,
            };
            match files
                .iter_mut()
                .find(|saved| saved.path.is_same_file(&file.path))
            {
                Some(saved) => *saved = file,
                None => files.push(file),
            }
        }
        let active = tabs.current().path().cloned();
        let active = active.filter(|path| files.iter().any(|file| file.path.is_same_file(path)));
        Saved {
            active: active.or_else(|| self.saved.active.clone()),
            files,
            comments,
        }
    }

    /// Does nothing if the file already has this. What could not be written is tried again.
    fn store(&mut self, session: Saved, root: &Path) -> Result<()> {
        if self.scope == Scope::Nothing || self.is_restoring() || session == self.saved {
            return Ok(());
        }
        self.attempted = session.clone();
        session.store(root)?;
        self.saved = session;
        Ok(())
    }

    /// Cursors can wait, files and comments cannot.
    fn is_urgent(&self, session: &Saved) -> bool {
        let paths = |session: &Saved| {
            let files = session.files.iter();
            files.map(|file| file.path.clone()).collect::<Vec<_>>()
        };
        session.comments != self.attempted.comments || paths(session) != paths(&self.attempted)
    }
}

impl Root {
    fn current_session(&self, cx: &App) -> Saved {
        let comments = self.comments.saved(cx);
        self.session
            .snapshot(&self.tabs, &self.search_root, comments, cx)
    }

    // Two paneds in one project share a session, and the last one to save wins.
    pub fn save_session(&mut self, cx: &App) {
        let session = self.current_session(cx);
        if let Err(error) = self.session.store(session, &self.search_root) {
            self.notice = format!("session not saved: {error:#}");
        }
    }

    pub fn quit_and_discard(&mut self, cx: &mut Context<Self>) {
        if !self.session.is_restoring() {
            self.session.phase = Phase::Discarding;
        }
        self.save_session(cx);
        cx.quit();
    }

    pub fn unsaved_changed(&mut self, cx: &mut Context<Self>) {
        if self.session.timer.is_none() {
            let delay = cx.background_executor().timer(DELAY);
            self.session.timer = Some(self.after(delay, cx, |this, (), _, cx| {
                this.session.timer = None;
                this.save_session(cx);
            }));
        }
    }

    pub fn restore_unsaved(
        &mut self,
        buffer: &Entity<Buffer>,
        path: &Path,
        cx: &mut Context<Self>,
    ) {
        let Some(unsaved) = self.session.unsaved.remove(&FileIdentity::of(path)) else {
            return;
        };
        if buffer.read(cx).text() == unsaved.text {
            return;
        }
        buffer.update(cx, |buffer, cx| {
            let written = unsaved.written;
            let written =
                written.map(|(seconds, nanos)| MTime::from_seconds_and_nanos(seconds, nanos));
            buffer.did_reload(buffer.version(), buffer.line_ending(), written, cx);
            buffer.set_text(unsaved.text, cx);
        });
        let shown = path.strip_prefix(&self.search_root).unwrap_or(path);
        let conflict = if buffer.read(cx).has_conflict() {
            ", which changed on disk since"
        } else {
            ""
        };
        self.notice = format!(
            "unsaved edits are back in {}{conflict} (undo removes them)",
            shown.display()
        );
    }

    /// Closing the terminal gives no chance to save, so files and comments are saved right away.
    pub fn autosave_session(&mut self, cx: &App) {
        if self.session.is_urgent(&self.current_session(cx)) {
            self.save_session(cx);
        }
    }

    pub fn restore_session(&mut self, cx: &mut Context<Self>) {
        let session = self.session.saved.clone();
        self.session.phase = Phase::Restoring;
        let open = |path: &Path, may_be_gone: bool, cx: &mut Context<Self>| {
            let path = path.to_path_buf();
            // Opening a missing file would create it on the next save.
            let buffer = (path.is_file() || may_be_gone)
                .then(|| trust::open_local_buffer(&self.project, path, cx));
            async move { buffer?.await.ok() }
        };
        let mut files = Vec::new();
        for file in session
            .files
            .iter()
            .filter(|_| self.session.scope == Scope::Project)
        {
            files.push(open(&file.path, file.unsaved.is_some(), cx));
        }
        let mut commented = Vec::new();
        for comment in &session.comments {
            commented.push(open(&comment.path, comment.removed.is_some(), cx));
        }
        let buffers = async move {
            let files = futures::future::join_all(files).await;
            (files, futures::future::join_all(commented).await)
        };
        self.after(buffers, cx, move |this, (files, commented), window, cx| {
            this.restore_files(&session, files, window, cx);
            for (comment, buffer) in session.comments.iter().zip(commented) {
                match buffer {
                    Some(buffer) => this.comments.restore(comment, buffer, cx),
                    None => {
                        let path = comment.path.display();
                        this.notice = format!("comment dropped, {path} is gone");
                    }
                }
            }
            this.session.phase = Phase::Open;
        })
        .detach();
    }

    fn restore_files(
        &mut self,
        saved: &Saved,
        buffers: Vec<Option<Entity<Buffer>>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let started_on = self.tab().path().cloned();
        if let Some(path) = &started_on
            && let Some((buffer, cursor)) = self.cursor(cx)
        {
            self.restore_unsaved(&buffer, path, cx);
            // Replacing the text pushes the cursor to its end.
            if self.tab().cursor(cx) != cursor {
                self.tab().go_to(cursor, window, cx);
            }
        }
        for (file, buffer) in saved.files.iter().zip(buffers) {
            // Someone may have been faster, also through a symlink.
            if let Some(buffer) = buffer
                && self.tabs.with_file(file.path.identity()).is_none()
            {
                self.show(buffer, Some(file.path.to_path_buf()), window, cx);
            }
        }
        for tab in self.tabs.iter() {
            let mut files = saved.files.iter();
            let Some(file) = files.find(|file| {
                let path = tab.path();
                path.is_some_and(|path| path.is_same_file(&file.path))
            }) else {
                continue;
            };
            let point = Point::new(file.row, file.column);
            let point = tab.buffer().map_or(point, |buffer| {
                buffer.read(cx).clip_point(point, Bias::Left)
            });
            if tab.cursor(cx) == Point::zero() {
                tab.go_to(point, window, cx);
            }
        }
        let shown = started_on.or(saved.active.clone());
        if let Some(tab) = shown.and_then(|path| self.tabs.with_file(path.identity())) {
            self.tabs.activate(tab.id());
        }
        self.focus_active(window, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_folder_has_its_own_file() {
        let folders = ["/a/b", "/a%b", "/a%2Fb", "/a/%b", "/a%/b", "/2Fa", "/%2Fa"];
        let files = folders.map(|folder| file_for(Path::new(folder)).unwrap());
        for (index, file) in files.iter().enumerate() {
            assert!(!files[..index].contains(file), "{}", folders[index]);
        }
        assert!(files[0].ends_with("paned/%a%b.json"));
    }
}
