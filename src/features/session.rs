use std::{
    collections::{BTreeSet, HashMap},
    path::{Path, PathBuf},
    time::Duration,
};

use anyhow::{Context as _, Result};
use fs::MTime;
use gpui::{App, Context, Entity, Task, Window};
use language::{Bias, Buffer, Point};
use serde::{Deserialize, Serialize};

use super::{
    comments::{Comments, SavedThread},
    files::{FileIdentity, FilePath, StoredPath},
    state, trust,
};
use crate::app::{
    Root,
    tabs::{Tab, Tabs},
};

/// The most typing that a crash or a closed terminal can lose.
// Writes the whole text of each unsaved file; save only the edits if huge files lag.
const DELAY: Duration = Duration::from_millis(500);

#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Saved {
    files: Vec<File>,
    active: Option<PathBuf>,
    pub comments: Vec<SavedComment>,
    discussions: Vec<SavedThread>,
    others: Option<Others>,
}

#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Others {
    files: Vec<File>,
    comments: Vec<SavedComment>,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(from = "StoredFile")]
struct File {
    #[serde(flatten)]
    path: FilePath,
    row: u32,
    column: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    unsaved: Option<Unsaved>,
}

#[derive(Deserialize)]
struct StoredFile {
    #[serde(flatten)]
    path: StoredPath,
    row: u32,
    column: u32,
    unsaved: Option<Unsaved>,
}

impl From<StoredFile> for File {
    fn from(file: StoredFile) -> Self {
        let is_old = file.path.real.is_none();
        let mut path = FilePath::from(file.path);
        if is_old && file.unsaved.is_some() {
            path = path.without_target();
        }
        Self {
            path,
            row: file.row,
            column: file.column,
            unsaved: file.unsaved,
        }
    }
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
    /// The first of those in the old text, as others can be the same.
    #[serde(default)]
    pub removed_row: Option<u32>,
    #[serde(default)]
    pub discussion: Option<String>,
    /// To resolve it once the comment is sent.
    #[serde(default)]
    pub discussion_ids: Vec<String>,
    pub text: String,
}

impl File {
    fn remember_in(self, files: &mut Vec<Self>) {
        match files
            .iter_mut()
            .find(|saved| saved.path.is_same_file(&self.path))
        {
            Some(saved) if saved.unsaved.is_some() && self.unsaved.is_none() => {}
            Some(saved) => *saved = self,
            None => files.push(self),
        }
    }
}

/// Every folder has a file of its own. A `%` stands for a slash, unless the name starts with `=`.
fn file_for(folder: &Path) -> Option<PathBuf> {
    let folder = folder.to_str()?;
    let name = if folder.contains('%') {
        format!("={}", folder.replace('%', "%25").replace('/', "%2F"))
    } else {
        old_name(folder)
    };
    state::path(&(name + ".json"))
}

/// Folders with a `%` shared this with the one that has a slash there, until they got their own.
fn old_name(folder: &str) -> String {
    folder.replace('/', "%")
}

fn owner<'a>(path: &'a Path, folder: &Path) -> Option<&'a Path> {
    let name = folder.to_str().map(old_name);
    let mut folders = path.ancestors();
    folders.find(|folder| folder.to_str().map(old_name) == name)
}

impl Saved {
    pub fn load(folder: &Path) -> Result<Self> {
        let Some(path) = file_for(folder) else {
            return Ok(Self::default());
        };
        let mut session: Self = state::load(&path)?;
        let Some(name) = folder.to_str() else {
            return Ok(session);
        };
        if !name.contains('%') {
            let before = session.clone();
            session.give_away(folder);
            if path.exists() && session != before {
                state::store(&path, &session).ok();
            }
            return Ok(session);
        }
        let old_folder = PathBuf::from(name.replace('%', "/"));
        if let Some(old_path) = file_for(&old_folder)
            && let Ok(mut old) = state::load::<Self>(&old_path)
            && session.take_from(old.set_aside(&old_folder, !path.exists()), folder)
        {
            // In this order, a failure leaves the edits in both files, not in neither.
            state::store(&path, &session)
                .and_then(|()| state::store(&old_path, &old))
                .ok();
        }
        Ok(session)
    }

    fn set_aside(&mut self, folder: &Path, with_outside: bool) -> &mut Others {
        self.others.get_or_insert_with(|| {
            let is_other = |path: &Path| match owner(path, folder) {
                Some(owner) => owner != folder,
                None => with_outside,
            };
            let files = self.files.extract_if(.., |file| is_other(&file.path));
            let comments = &mut self.comments;
            let comments = comments.extract_if(.., |comment| is_other(&comment.path));
            Others {
                files: files.collect(),
                comments: comments.collect(),
            }
        })
    }

    fn give_away(&mut self, folder: &Path) {
        let others = self.set_aside(folder, false);
        let files = others.files.iter().map(|file| &*file.path);
        let paths = files.chain(others.comments.iter().map(|comment| &*comment.path));
        let owners = paths.filter_map(|path| Some(owner(path, folder)?.to_path_buf()));
        for owner in owners.collect::<BTreeSet<_>>() {
            let Some(path) = file_for(&owner) else {
                continue;
            };
            let mut left = others.clone();
            if let Ok(mut own) = state::load::<Self>(&path)
                && own.take_from(&mut left, &owner)
                && state::store(&path, &own).is_ok()
            {
                *others = left;
            }
        }
    }

    fn take_from(&mut self, others: &mut Others, folder: &Path) -> bool {
        let is_ours = |path: &Path| owner(path, folder).is_none_or(|owner| owner == folder);
        // What was typed since stays, and so does the older version.
        let has_newer = |file: &File| {
            let mut known = self.files.iter();
            known.any(|known| known.unsaved.is_some() && known.path.is_same_file(&file.path))
        };
        let files = others
            .files
            .extract_if(.., |file| is_ours(&file.path) && !has_newer(file));
        let files = files.collect::<Vec<_>>();
        let comments = others
            .comments
            .extract_if(.., |comment| is_ours(&comment.path));
        let mut comments = comments.collect::<Vec<_>>();
        let found = !files.is_empty() || !comments.is_empty();
        for file in files {
            file.remember_in(&mut self.files);
        }
        comments.retain(|comment| !self.comments.contains(comment));
        self.comments.extend(comments);
        found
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

    /// Whether edits to this file wait until it is opened.
    pub fn has_unsaved(&self, path: &Path) -> bool {
        let replaced = FilePath::from(path.to_path_buf()).without_target();
        self.unsaved.contains_key(&FileIdentity::of(path))
            || self.unsaved.contains_key(replaced.identity())
    }

    /// Whether anything here is still there next time.
    pub fn is_saved(&self) -> bool {
        self.scope != Scope::Nothing
    }

    fn snapshot(&self, tabs: &Tabs, root: &Path, comments: &Comments, cx: &App) -> Saved {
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
            file.remember_in(&mut files);
        }
        let active = tabs.current().path().cloned();
        let active = active.filter(|path| files.iter().any(|file| file.path.is_same_file(path)));
        Saved {
            active: active
                .map(PathBuf::from)
                .or_else(|| self.saved.active.clone()),
            files,
            comments: comments.saved(cx),
            discussions: comments.saved_discussions(cx),
            others: self.saved.others.clone(),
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

    /// Cursors can wait, files, comments and discussions cannot.
    fn is_urgent(&self, session: &Saved) -> bool {
        let paths = |session: &Saved| {
            let files = session.files.iter();
            files.map(|file| file.path.clone()).collect::<Vec<_>>()
        };
        let (now, before) = (&session.discussions, &self.attempted.discussions);
        let mut turns = now.iter().zip(before);
        session.comments != self.attempted.comments
            || now.len() != before.len()
            || !turns.all(|(now, before)| now.is_same_turn(before))
            || paths(session) != paths(&self.attempted)
    }
}

impl Root {
    fn current_session(&self, cx: &App) -> Saved {
        self.session
            .snapshot(&self.tabs, &self.search_root, &self.comments, cx)
    }

    // Two paneds in one project share a session, and the last one to save wins.
    /// Returns false if that failed and comments or discussions are now only in memory.
    pub fn save_session(&mut self, cx: &App) -> bool {
        let session = self.current_session(cx);
        let saved = &self.session.saved;
        let same = session.comments == saved.comments && session.discussions == saved.discussions;
        let stored = self.session.store(session, &self.search_root);
        if let Err(error) = &stored {
            self.notice = format!("session not saved: {error:#}");
        }
        stored.is_ok() || same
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
        let mut unsaved = self.session.unsaved.remove(&FileIdentity::of(path));
        if unsaved.is_none() && !buffer.read(cx).is_dirty() {
            let replaced = FilePath::from(path.to_path_buf()).without_target();
            unsaved = self.session.unsaved.remove(replaced.identity());
            if let Some(unsaved) = &mut unsaved {
                unsaved.written = None;
            }
        }
        let Some(unsaved) = unsaved else {
            return;
        };
        if buffer.read(cx).text() == unsaved.text {
            self.comments.place_again(buffer, cx);
            return;
        }
        buffer.update(cx, |buffer, cx| {
            let written = unsaved.written;
            let written =
                written.map(|(seconds, nanos)| MTime::from_seconds_and_nanos(seconds, nanos));
            buffer.did_reload(buffer.version(), buffer.line_ending(), written, cx);
            buffer.set_text(unsaved.text, cx);
        });
        self.comments.place_again(buffer, cx);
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

    /// Closing the terminal gives no chance to save, so what cannot wait is saved right away.
    pub fn autosave_session(&mut self, cx: &App) {
        if self.session.is_urgent(&self.current_session(cx)) {
            self.save_session(cx);
        }
    }

    pub fn restore_session(&mut self, cx: &mut Context<Self>) {
        let session = self.session.saved.clone();
        self.session.phase = Phase::Restoring;
        let open = |path: Option<&Path>, may_be_gone: bool, cx: &mut Context<Self>| {
            // Opening a missing file would create it on the next save.
            let path = path.filter(|path| path.is_file() || may_be_gone);
            let buffer = path.map(|path| trust::open_local_buffer(&self.project, path.into(), cx));
            async move { buffer?.await.ok() }
        };
        let mut files = Vec::new();
        for file in session
            .files
            .iter()
            .filter(|_| self.session.scope == Scope::Project)
        {
            let path = (!file.path.leads_elsewhere()).then_some(&*file.path);
            files.push(open(path, file.unsaved.is_some(), cx));
        }
        let mut commented = Vec::new();
        let asked = session.discussions.iter().map(|thread| &thread.question);
        for comment in session.comments.iter().chain(asked) {
            let may_be_gone = comment.removed.is_some() || self.session.has_unsaved(&comment.path);
            commented.push(open(Some(&comment.path), may_be_gone, cx));
        }
        let buffers = async move {
            let files = futures::future::join_all(files).await;
            (files, futures::future::join_all(commented).await)
        };
        self.after(buffers, cx, move |this, (files, commented), window, cx| {
            this.restore_files(&session, files, window, cx);
            let asked = session.discussions.iter().map(|thread| &thread.question);
            let paths = session.comments.iter().chain(asked);
            let buffers = paths.zip(commented).map(|(comment, buffer)| {
                let open = this.tabs.with_file(&FileIdentity::of(&comment.path));
                let open = open.and_then(Tab::buffer).cloned();
                open.or(buffer)
            });
            let mut buffers = buffers.collect::<Vec<_>>().into_iter();
            for (comment, buffer) in session.comments.iter().zip(buffers.by_ref()) {
                match buffer {
                    Some(buffer) => {
                        let waits = this.session.has_unsaved(&comment.path);
                        this.comments.restore(comment, buffer, waits, cx);
                    }
                    None => {
                        let path = comment.path.display();
                        this.notice = format!("comment dropped, {path} is gone");
                    }
                }
            }
            this.restore_discussions(session.discussions.into_iter().zip(buffers), cx);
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
        let shown = started_on.or(saved.active.clone().map(FilePath::from));
        if let Some(tab) = shown.and_then(|path| self.tabs.with_file(path.identity())) {
            self.tabs.activate(tab.id());
        }
        self.focus_active(window, cx);
        let mut files = saved.files.iter();
        if self.session.scope == Scope::Project
            && let Some(file) = files.find(|file| {
                let is_open = self.tabs.with_file(file.path.identity()).is_some();
                file.unsaved.is_some() && (file.path.leads_elsewhere() || !is_open)
            })
        {
            let path = &file.path;
            let shown = path.strip_prefix(&self.search_root).unwrap_or(path);
            let problem = if path.leads_elsewhere() {
                "may lead to another file now, open it for its unsaved edits"
            } else {
                "could not be opened, its unsaved edits are kept"
            };
            self.notice = format!("{} {problem}", shown.display());
        }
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

    fn file(path: &str, unsaved: Option<&str>) -> File {
        File {
            path: PathBuf::from(path).into(),
            row: 0,
            column: 0,
            unsaved: unsaved.map(|text| Unsaved {
                text: text.into(),
                written: None,
            }),
        }
    }

    fn texts(files: &[File]) -> Vec<(&str, Option<&str>)> {
        let texts = files.iter().map(|file| {
            let text = file.unsaved.as_ref().map(|unsaved| unsaved.text.as_str());
            (file.path.to_str().unwrap(), text)
        });
        texts.collect()
    }

    #[test]
    fn unsaved_edits_are_not_replaced_by_none() {
        let mut session = Saved::default();
        for text in [None, Some("old"), Some("new"), None] {
            file("/none/a", text).remember_in(&mut session.files);
        }
        assert_eq!(texts(&session.files), [("/none/a", Some("new"))]);
    }

    #[test]
    fn takes_only_its_own_from_a_shared_session() {
        let shared = || Saved {
            files: vec![
                file("/none/a%b/x", Some("ours")),
                file("/none/a/b/x", Some("theirs")),
                file("/none/x", Some("outside")),
            ],
            ..Default::default()
        };
        let (folder, old_folder) = (Path::new("/none/a%b"), Path::new("/none/a/b"));
        let ours = ("/none/a%b/x", Some("ours"));
        let theirs = ("/none/a/b/x", Some("theirs"));
        let outside = ("/none/x", Some("outside"));

        let (mut new, mut old) = (Saved::default(), shared());
        assert!(new.take_from(old.set_aside(old_folder, true), folder));
        assert_eq!(texts(&new.files), [ours, outside]);
        assert_eq!(texts(&old.files), [theirs]);
        assert!(!new.take_from(old.set_aside(old_folder, false), folder));

        let mut new = Saved {
            files: vec![file("/none/a%b/x", Some("newer"))],
            ..Default::default()
        };
        let mut old = shared();
        assert!(!new.take_from(old.set_aside(old_folder, false), folder));
        assert_eq!(texts(&new.files), [("/none/a%b/x", Some("newer"))]);
        assert_eq!(texts(&old.files), [theirs, outside]);
        assert_eq!(texts(&old.others.unwrap().files), [ours]);
    }
}
