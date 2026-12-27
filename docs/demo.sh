#!/usr/bin/env bash
# Records docs/demo.gif: nix shell nixpkgs#{asciinema_3,asciinema-agg,gifsicle} -c docs/demo.sh
set -euo pipefail
cd "$(dirname "$0")"
binary=${BINARY:-$PWD/../target/release/paned}
work=$(mktemp -d)
unset WAYLAND_DISPLAY DISPLAY HC_TERMINAL_ID TMUX
export SHELL=/bin/sh XDG_CONFIG_HOME="$work/config" XDG_DATA_HOME="$work/data" XDG_STATE_HOME="$work/state"
tmux_() { tmux -L "paned-demo-$$" "$@"; }
trap 'tmux_ kill-server 2>/dev/null || true; rm -rf "$work"' EXIT
project=$work/fetcher
mkdir -p "$XDG_CONFIG_HOME/zed" "$project/src"
echo '{ "helix_mode": true, "theme": "One Dark", "enable_language_server": false }' >"$XDG_CONFIG_HOME/zed/settings.json"

cat >"$project/src/main.rs" <<'F'
mod client;
mod retry;

use client::Client;
use retry::Retry;

fn main() {
    let retry = Retry::new(3);
    let client = Client::new("https://example.com", retry);

    match client.get("/status") {
        Ok(body) => println!("{body}"),
        Err(error) => eprintln!("failed: {error}"),
    }
}
F
cat >"$project/src/retry.rs" <<'F'
use std::time::Duration;

/// Decides if and when a failed request is sent again.
pub struct Retry {
    attempts: u32,
}

impl Retry {
    pub fn new(attempts: u32) -> Self {
        Self { attempts }
    }

    pub fn wait(&self, attempt: u32) -> Option<Duration> {
        if attempt >= self.attempts {
            return None;
        }
        Some(Duration::from_secs(1))
    }
}
F
cat >"$project/src/client.rs" <<'F'
use std::{io, thread};

use crate::retry::Retry;

pub struct Client {
    host: String,
    retry: Retry,
}

impl Client {
    pub fn new(host: &str, retry: Retry) -> Self {
        let host = host.to_string();
        Self { host, retry }
    }

    pub fn get(&self, path: &str) -> io::Result<String> {
        let mut attempt = 0;
        loop {
            match self.send(path) {
                Ok(body) => return Ok(body),
                Err(error) => match self.retry.wait(attempt) {
                    Some(delay) => thread::sleep(delay),
                    None => return Err(error),
                },
            }
            attempt += 1;
        }
    }

    fn send(&self, path: &str) -> io::Result<String> {
        Ok(format!("GET {}{path}", self.host))
    }
}
F
git() { command git -C "$project" -c user.name=demo -c user.email=demo@example.com -c commit.gpgsign=false "$@"; }
git init -q; git add .; git commit -qm start

# tmux would read %s as a time.
say() { tmux_ set -g status-left " ${1//%/%%}"; sleep "${2:-0.8}"; }
keys() { for key in "$@"; do tmux_ send-keys "$key"; sleep 0.35; done; }
type_() { local i; for ((i = 0; i < ${#1}; i++)); do tmux_ send-keys -l "${1:i:1}"; sleep "${2:-0.09}"; done; }
agent() { # agent <file> <sed script>, written in one go as agents do
  sed "$2" "$project/src/$1" >"$work/new"; cat "$work/new" >"$project/src/$1"
}

cat >"$work/tmux.conf" <<'F'
set -g default-terminal tmux-256color
set -as terminal-features ",*:RGB:usstyle"
set -g status-position top
set -g status-style "bg=#61afef,fg=#1e2127,bold"
set -g status-left-length 100
set -g status-left " paned"
set -g status-right ""
set -g window-status-format ""
set -g window-status-current-format ""
set -g escape-time 0
F
tmux_ -f "$work/tmux.conf" new-session -d -x 92 -y 27 -c "$project" "$binary src/main.rs"
sleep 3
TERM=xterm-256color COLORTERM=truecolor asciinema rec --quiet --headless --overwrite --window-size 92x27 \
  --command "tmux -L paned-demo-$$ attach" "$work/demo.cast" &
sleep 1

say 'paned: Zed'\''s editor in a terminal, next to your agent' 2
say 'space F   follow what the agent changes' 0.8; keys Space F; sleep 1
agent retry.rs 's|Some(Duration::from_secs(1))|let delay = Duration::from_millis(200);\n        Some(delay * 2u32.pow(attempt))|'; sleep 2.5
agent client.rs 's|Some(delay) => thread::sleep(delay),|Some(delay) => {\n                        eprintln!("retry in {delay:?}");\n                        thread::sleep(delay);\n                    }|'; sleep 2.5
keys Escape
say 'space G   all changes on one page' 0.8; keys Space G; sleep 1.8
say '] g   next change' 0.4; keys ']' g; sleep 0.8; keys ']' g; sleep 1.2
say 'space m   comment on it for the agent' 0.8; keys Space m; type_ 'cap this at 10 seconds' 0.06; sleep 0.6; keys Enter; sleep 2
say 'space /   search the project while you type' 0.8; keys Space /; type_ 'delay' 0.4; sleep 1.2; keys Enter; sleep 1
say ':%s//pause/g   replace it in every file' 0.8; type_ ':%s//pause/g' 0.12; sleep 0.8; keys Enter; sleep 2.2
say ':w   save them all' 0.6; type_ ':w' 0.2; keys Enter; sleep 2.5
tmux_ detach-client; wait

agg --quiet --font-family 'JetBrains Mono' --font-size 15 --fps-cap 15 --idle-time-limit 3 "$work/demo.cast" "$work/demo.gif"
gifsicle -O3 --lossy=40 --colors 128 "$work/demo.gif" -o demo.gif
ls -l demo.gif
