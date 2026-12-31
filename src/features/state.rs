//! The files that paned keeps its own state in between runs.

use std::{
    io::{ErrorKind, Write as _},
    os::unix::fs::OpenOptionsExt as _,
    path::{Path, PathBuf},
};

use anyhow::{Context as _, Result};
use serde::{Serialize, de::DeserializeOwned};

pub fn path(name: &str) -> Option<PathBuf> {
    let state = std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| Some(std::env::home_dir()?.join(".local/state")))?;
    Some(state.join("paned").join(name))
}

pub fn load<T: Default + DeserializeOwned>(path: &Path) -> Result<T> {
    let reading = || format!("reading {}", path.display());
    match std::fs::read(path) {
        Ok(text) => serde_json::from_slice(&text).with_context(reading),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(T::default()),
        Err(error) => Err(error).with_context(reading),
    }
}

pub fn store(path: &Path, state: &impl Serialize) -> Result<()> {
    std::fs::create_dir_all(path.parent().unwrap_or(path))?;
    // Replaced in one step, so that a crash cannot leave half a file.
    let half = path.with_extension(format!("{}.tmp", std::process::id()));
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&half)?;
    file.write_all(&serde_json::to_vec_pretty(state)?)?;
    std::fs::rename(&half, path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;

    #[test]
    fn round_trips_state() {
        let dir = std::env::temp_dir().join(format!("paned-state-test-{}", std::process::id()));
        let path = dir.join("deep/state.json");
        let _ = std::fs::remove_dir_all(&dir);

        assert!(load::<BTreeSet<PathBuf>>(&path).unwrap().is_empty());
        let paths = BTreeSet::from(["/tmp/a".into(), "/tmp/b".into()]);
        store(&path, &paths).unwrap();
        assert_eq!(load::<BTreeSet<PathBuf>>(&path).unwrap(), paths);
        std::fs::write(&path, "{ invalid").unwrap();
        assert!(load::<BTreeSet<PathBuf>>(&path).is_err());

        let _ = std::fs::remove_dir_all(&dir);
    }
}
