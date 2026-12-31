use std::{
    io,
    ops::Deref,
    path::{Component, Path, PathBuf},
};

use serde::{Deserialize, Serialize};

const MAX_LINKS: u8 = 40;

/// Which file a path leads to. One file can have several paths, through symlinks.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct FileIdentity(PathBuf);

impl FileIdentity {
    pub fn of(path: &Path) -> Self {
        Self(resolve(path).unwrap_or_else(|_| path.into()))
    }

    pub fn is_at(&self, path: &Path) -> bool {
        self.0 == path
    }

    pub fn is_inside(&self, folder: &Path) -> bool {
        self.0.starts_with(folder)
    }
}

/// The path that a file was opened with, which is the one to show, and which file that was.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(from = "StoredPath", into = "StoredPath")]
pub struct FilePath {
    path: PathBuf,
    identity: FileIdentity,
}

impl FilePath {
    pub fn identity(&self) -> &FileIdentity {
        &self.identity
    }

    pub fn is_symlink(&self) -> bool {
        !self.identity.is_at(&self.path)
    }

    pub fn without_target(self) -> Self {
        Self {
            identity: FileIdentity(self.path.clone()),
            path: self.path,
        }
    }

    pub fn set_real(&mut self, path: &Path) {
        self.identity = FileIdentity::of(path);
    }

    pub fn is_same_file(&self, other: &Self) -> bool {
        self.identity == other.identity
    }

    pub fn leads_elsewhere(&self) -> bool {
        FileIdentity::of(&self.path) != self.identity
    }
}

#[derive(Serialize, Deserialize)]
pub struct StoredPath {
    path: PathBuf,
    pub real: Option<PathBuf>,
}

impl From<StoredPath> for FilePath {
    fn from(StoredPath { path, real }: StoredPath) -> Self {
        let file = Self::from(path);
        match real.map(FileIdentity) {
            Some(identity) if identity != file.identity => Self {
                path: identity.0.clone(),
                identity,
            },
            _ => file,
        }
    }
}

impl From<FilePath> for StoredPath {
    fn from(file: FilePath) -> Self {
        Self {
            path: file.path,
            real: Some(file.identity.0),
        }
    }
}

impl From<PathBuf> for FilePath {
    fn from(path: PathBuf) -> Self {
        let identity = FileIdentity::of(&path);
        Self { path, identity }
    }
}

impl From<FilePath> for PathBuf {
    fn from(file: FilePath) -> Self {
        file.path
    }
}

impl Deref for FilePath {
    type Target = Path;

    fn deref(&self) -> &Path {
        &self.path
    }
}

/// The real path of a file, which may not exist yet. As the system does it, `..` after a symlink is
/// the parent of the folder that the symlink leads to. Compilers report errors under this path.
pub fn resolve(path: &Path) -> io::Result<PathBuf> {
    resolve_links(path, MAX_LINKS)
}

fn resolve_links(path: &Path, left: u8) -> io::Result<PathBuf> {
    let path = std::path::absolute(path)?;
    if let Ok(real) = path.canonicalize() {
        return Ok(real);
    }
    let mut real = PathBuf::new();
    for part in path.components() {
        if part == Component::ParentDir {
            real.pop();
            continue;
        }
        real.push(part);
        if let Ok(found) = real.canonicalize() {
            real = found;
        } else if left > 0
            && let Ok(target) = real.read_link()
        {
            real.pop();
            real = resolve_links(&real.join(target), left - 1)?;
        }
    }
    Ok(real)
}

/// Resolves a path that someone typed, which is relative to the project.
pub fn resolve_typed(root: &Path, raw: &str) -> io::Result<PathBuf> {
    resolve(&root.join(expand_tilde(raw)))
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_symlinks_parents_and_new_files() {
        let dir = std::env::temp_dir().join(format!("paned-resolve-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("nested/src")).unwrap();
        std::fs::write(dir.join("nested/real.rs"), "").unwrap();
        std::os::unix::fs::symlink("nested/src", dir.join("link")).unwrap();
        std::os::unix::fs::symlink("nested/real.rs", dir.join("link.rs")).unwrap();
        std::os::unix::fs::symlink("nested/later.rs", dir.join("dangling")).unwrap();
        std::os::unix::fs::symlink("missing/../loop", dir.join("loop")).unwrap();
        let real = dir.canonicalize().unwrap();
        assert!(resolve(&dir.join("loop")).is_ok());

        for (typed, expected) in [
            ("nested/new.rs", "nested/new.rs"),
            ("nested/../brand/new/file.rs", "brand/new/file.rs"),
            ("missing/../new.rs", "new.rs"),
            ("link/../real.rs", "nested/real.rs"),
            ("link/../new.rs", "nested/new.rs"),
            ("dangling", "nested/later.rs"),
            ("link/deep/new.rs", "nested/src/deep/new.rs"),
        ] {
            assert_eq!(resolve_typed(&dir, typed).unwrap(), real.join(expected));
        }
        let link = FilePath::from(dir.join("link.rs"));
        assert!(link.is_same_file(&FilePath::from(dir.join("nested/real.rs"))));
        assert!(link.ends_with("link.rs"));

        let stored = serde_json::to_string(&link).unwrap();
        let load = |text: &str| serde_json::from_str::<FilePath>(text).unwrap();
        assert_eq!(load(&stored), link);
        std::fs::write(dir.join("other.rs"), "").unwrap();
        std::fs::remove_file(dir.join("link.rs")).unwrap();
        std::os::unix::fs::symlink("other.rs", dir.join("link.rs")).unwrap();
        let moved = load(&stored);
        assert!(moved.is_same_file(&link) && !moved.leads_elsewhere());
        assert!(moved.ends_with("nested/real.rs"));
        std::fs::remove_file(dir.join("nested/real.rs")).unwrap();
        std::os::unix::fs::symlink("../other.rs", dir.join("nested/real.rs")).unwrap();
        let replaced = load(&stored);
        assert!(replaced.is_same_file(&link) && replaced.leads_elsewhere());
        let old = serde_json::json!({ "path": dir.join("other.rs") }).to_string();
        assert!(!load(&old).leads_elsewhere());

        let _ = std::fs::remove_dir_all(&dir);
    }
}
