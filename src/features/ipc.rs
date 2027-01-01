use std::{
    fs,
    io::{BufRead as _, BufReader, Read as _, Write as _},
    os::unix::{
        fs::PermissionsExt as _,
        net::{UnixListener, UnixStream},
    },
    path::{Path, PathBuf},
    time::Duration,
};

use anyhow::{Context as _, Result, bail};
use futures::channel::mpsc;
use serde::{Deserialize, Serialize};

use crate::{
    app::Message,
    multiplexer::{self, Place},
};

use super::diff_view::DiffInput;

const MAX_REQUEST_BYTES: u64 = 32 * 1024 * 1024;
const IO_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct InstanceMeta {
    pid: u32,
    root: PathBuf,
    #[serde(default)]
    tab: Option<String>,
    #[serde(default)]
    space: Option<String>,
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Request {
    Reply {
        id: String,
        text: String,
    },
    ShowDiff {
        #[serde(default)]
        title: Option<String>,
        diff: String,
    },
}

pub struct IpcGuard {
    socket: PathBuf,
    meta: PathBuf,
}

impl Drop for IpcGuard {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.socket);
        let _ = fs::remove_file(&self.meta);
    }
}

fn runtime_dir() -> Result<PathBuf> {
    let base = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .unwrap_or_else(|| {
            let user = std::env::var("USER").unwrap_or_else(|_| "user".into());
            std::env::temp_dir().join(format!("paned-runtime-{user}"))
        });
    let dir = base.join("paned");
    fs::create_dir_all(&dir)?;
    let _ = fs::set_permissions(&dir, fs::Permissions::from_mode(0o700));
    Ok(dir)
}

fn write_meta(path: &Path, meta: &InstanceMeta) {
    let tmp = path.with_extension("json.tmp");
    if let Ok(bytes) = serde_json::to_vec(meta)
        && fs::write(&tmp, bytes).is_ok()
    {
        let _ = fs::rename(&tmp, path);
    }
}

/// Starts listening for `--send-diff` requests targeting this `paned` instance.
pub fn listen(root: PathBuf, sender: mpsc::UnboundedSender<Message>) -> Option<IpcGuard> {
    let dir = runtime_dir().ok()?;
    let pid = std::process::id();
    let socket_path = dir.join(format!("{pid}.sock"));
    let meta_path = dir.join(format!("{pid}.json"));
    let _ = fs::remove_file(&socket_path);
    let listener = UnixListener::bind(&socket_path).ok()?;
    let _ = fs::set_permissions(&socket_path, fs::Permissions::from_mode(0o600));

    let initial = InstanceMeta {
        pid,
        root: root.clone(),
        tab: None,
        space: None,
    };
    write_meta(&meta_path, &initial);

    // Resolve the tab and space off the startup critical path.
    if let Some(multiplexer) = multiplexer::current() {
        let meta_path = meta_path.clone();
        std::thread::spawn(move || {
            let Place { tab, space } = multiplexer.place().unwrap_or_default();
            if tab.is_some() || space.is_some() {
                let updated = InstanceMeta {
                    pid,
                    root,
                    tab,
                    space,
                };
                if meta_path.exists() {
                    write_meta(&meta_path, &updated);
                }
            }
        });
    }

    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            handle_client(stream, &sender);
        }
    });

    Some(IpcGuard {
        socket: socket_path,
        meta: meta_path,
    })
}

fn handle_client(mut stream: UnixStream, sender: &mpsc::UnboundedSender<Message>) {
    let _ = stream.set_read_timeout(Some(IO_TIMEOUT));
    let _ = stream.set_write_timeout(Some(IO_TIMEOUT));
    let mut raw = Vec::new();
    if (&stream)
        .take(MAX_REQUEST_BYTES)
        .read_to_end(&mut raw)
        .is_err()
    {
        return;
    }
    let Ok(request) = serde_json::from_slice::<Request>(&raw) else {
        let _ = stream.write_all(b"err: invalid request\n");
        return;
    };
    match request {
        Request::Reply { id, text } => {
            // Nothing from another process should reach the terminal as control codes.
            let text = text.replace(|c: char| c.is_control() && c != '\n', " ");
            let text = text.trim();
            let (result, accepted) = std::sync::mpsc::channel();
            let response = if text.is_empty() || text.len() > 8192 {
                "err: expected 1 to 8192 bytes of reply text"
            } else if sender
                .unbounded_send(Message::Reply {
                    id,
                    text: text.into(),
                    result,
                })
                .is_err()
            {
                "err: paned is closing"
            } else {
                match accepted.recv_timeout(IO_TIMEOUT) {
                    Ok(true) => "ok",
                    Ok(false) => "err: no such pending question",
                    Err(_) => "err: no acknowledgement from paned",
                }
            };
            let _ = writeln!(stream, "{response}");
        }
        Request::ShowDiff { title, diff } => {
            if sender
                .unbounded_send(Message::ShowDiff(DiffInput { title, raw: diff }))
                .is_ok()
            {
                let _ = stream.write_all(b"ok\n");
            } else {
                let _ = stream.write_all(b"err: paned is closing\n");
            }
        }
    }
}

/// Removes the socket if the process that listened on it was killed, as nothing else does.
fn connect(socket: &Path) -> Option<UnixStream> {
    match UnixStream::connect(socket) {
        Ok(stream) => Some(stream),
        Err(error) => {
            if error.kind() == std::io::ErrorKind::ConnectionRefused {
                let _ = fs::remove_file(socket);
                let _ = fs::remove_file(socket.with_extension("json"));
            }
            None
        }
    }
}

/// Sends a unified diff to the best matching running `paned` instance.
pub fn send_diff(title: Option<String>, diff: String, cwd: &Path) -> Result<()> {
    let dir = runtime_dir()?;
    let own = multiplexer::current()
        .and_then(|multiplexer| multiplexer.place().ok())
        .unwrap_or_default();
    let cwd = cwd.canonicalize().unwrap_or_else(|_| cwd.to_path_buf());

    let mut candidates: Vec<(u8, PathBuf)> = Vec::new();
    let entries = fs::read_dir(&dir).with_context(|| format!("reading {}", dir.display()))?;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("sock") {
            continue;
        }
        let meta_path = path.with_extension("json");
        let meta: InstanceMeta = fs::read(&meta_path)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        if meta.pid == std::process::id() {
            continue;
        }
        let score = score_candidate(&meta, own.tab.as_deref(), own.space.as_deref(), &cwd);
        candidates.push((score, path));
    }

    candidates.sort_by_key(|(score, _)| std::cmp::Reverse(*score));

    // If nothing matched tab, space, or cwd, only fall back when a single paned is running.
    let mut live_fallback: Option<UnixStream> = None;
    let mut live_fallback_count = 0usize;
    let mut target: Option<UnixStream> = None;

    for (score, sock_path) in candidates {
        let Some(stream) = connect(&sock_path) else {
            continue;
        };
        if score > 0 {
            target = Some(stream);
            break;
        }
        live_fallback_count += 1;
        if live_fallback.is_none() {
            live_fallback = Some(stream);
        }
    }

    let stream = match target {
        Some(stream) => stream,
        None if live_fallback_count == 1 => live_fallback.expect("checked count == 1"),
        None if live_fallback_count > 1 => {
            bail!(
                "multiple paned instances are running in other folders; run inside the same project, herdr space or tmux session"
            )
        }
        None => {
            bail!("no running paned found (start paned in another pane, or use `paned --diff`)")
        }
    };

    send(stream, Request::ShowDiff { title, diff })
}

/// Replies belong to one specific instance, even when several share a project.
pub fn reply(id: String, text: String) -> Result<()> {
    let pid = id
        .split_once('-')
        .and_then(|(pid, _)| pid.parse::<u32>().ok())
        .context("invalid question id")?;
    let stream = UnixStream::connect(runtime_dir()?.join(format!("{pid}.sock")))
        .context("cannot reach the paned instance that asked this question")?;
    send(stream, Request::Reply { id, text })
}

fn send(mut stream: UnixStream, request: Request) -> Result<()> {
    let _ = stream.set_read_timeout(Some(IO_TIMEOUT));
    let _ = stream.set_write_timeout(Some(IO_TIMEOUT));
    let payload = serde_json::to_vec(&request)?;
    stream.write_all(&payload)?;
    stream.shutdown(std::net::Shutdown::Write)?;

    let mut reply = String::new();
    BufReader::new(stream).read_line(&mut reply)?;
    if reply.trim() == "ok" {
        Ok(())
    } else {
        bail!("paned rejected request: {}", reply.trim())
    }
}

fn score_candidate(
    meta: &InstanceMeta,
    own_tab: Option<&str>,
    own_space: Option<&str>,
    cwd: &Path,
) -> u8 {
    if own_tab.is_some() && meta.tab.as_deref() == own_tab {
        return 4;
    }
    if own_space.is_some() && meta.space.as_deref() == own_space {
        return 3;
    }
    let meta_root = meta
        .root
        .canonicalize()
        .unwrap_or_else(|_| meta.root.clone());
    if !meta_root.as_os_str().is_empty()
        && (cwd.starts_with(&meta_root) || meta_root.starts_with(cwd))
    {
        return 2;
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_removes_sockets_of_killed_processes() {
        let dir = tempfile::tempdir().unwrap();
        let [live, dead] = ["1.sock", "2.sock"].map(|name| dir.path().join(name));
        let _listener = UnixListener::bind(&live).unwrap();
        drop(UnixListener::bind(&dead).unwrap());
        for socket in [&live, &dead] {
            fs::write(socket.with_extension("json"), "{}").unwrap();
        }
        assert!(connect(&live).is_some() && connect(&dead).is_none());
        assert!(live.exists() && live.with_extension("json").exists());
        assert!(!dead.exists() && !dead.with_extension("json").exists());
    }

    #[test]
    fn prefers_same_tab_then_space_then_cwd() {
        let same_tab = InstanceMeta {
            pid: 1,
            root: PathBuf::from("/other"),
            tab: Some("tab1".into()),
            space: Some("sp1".into()),
        };
        let same_space = InstanceMeta {
            pid: 2,
            root: PathBuf::from("/other"),
            tab: Some("tab2".into()),
            space: Some("sp1".into()),
        };
        let same_root = InstanceMeta {
            pid: 3,
            root: PathBuf::from("/repo"),
            tab: None,
            space: None,
        };
        let unrelated = InstanceMeta {
            pid: 4,
            root: PathBuf::from("/elsewhere"),
            tab: None,
            space: None,
        };
        let cwd = Path::new("/repo/sub");
        assert!(
            score_candidate(&same_tab, Some("tab1"), Some("sp1"), cwd)
                > score_candidate(&same_space, Some("tab1"), Some("sp1"), cwd)
        );
        assert!(
            score_candidate(&same_space, Some("tab1"), Some("sp1"), cwd)
                > score_candidate(&same_root, Some("tab1"), Some("sp1"), cwd)
        );
        assert!(
            score_candidate(&same_root, Some("tab1"), Some("sp1"), cwd)
                > score_candidate(&unrelated, Some("tab1"), Some("sp1"), cwd)
        );
        assert_eq!(
            score_candidate(&unrelated, Some("tab1"), Some("sp1"), cwd),
            0
        );
    }
}
