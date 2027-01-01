#!/usr/bin/env bash
# Records book/src/<name>.gif, or docs/demo.gif, in a herdr of its own, on a virtual screen:
#   nix shell nixpkgs#{xvfb,openbox,xdotool,gifsicle} -c book/record.sh search|see|ask|comment|demo|round
# `round` takes the screenshots book/src/round-<step>.png instead.
# Needs herdr-app, hc, ffmpeg and a software Vulkan driver. All but `search` talk to a real agent.
set -euo pipefail
scene=$1
here=$(cd "$(dirname "$0")" && pwd)
binary=${BINARY:-$here/../target/release/paned}
app=${HERDR_APP:-$(readlink "/proc/$(pgrep -xo herdr-app)/exe")}
driver=${VULKAN_DRIVER:-/usr/share/vulkan/icd.d/lvp_icd.x86_64.json}
font=${FONT:-/usr/share/fonts/jetbrains-mono-fonts/JetBrainsMono-Bold.otf}
size=1100x640
[[ $scene != search ]] && size=1240x700
zoom=1
[[ $scene == round ]] && size=2480x1240 zoom=2
screen=:$((90 + RANDOM % 900))
work=$(mktemp -d)
# Claude Code asks to trust a folder that it does not know.
project=/tmp/fetcher
mkdir "$project"
home=$work/home
config=$work/config
mkdir -p "$home/bin" "$project/src" "$config"/{zed/themes,herdr-app} "$work"/{data,state}
mkdir -m 700 "$work/run"
pids=()

isolated() {
  (cd "$project" && env -i "PATH=$home/bin:$PATH" TERM=xterm-256color LANG=C.UTF-8 SHELL=/bin/bash USER=demo \
    "HOME=$home" "XDG_RUNTIME_DIR=$work/run" "XDG_CONFIG_HOME=$config" "XDG_DATA_HOME=$work/data" \
    "XDG_STATE_HOME=$work/state" "DISPLAY=$screen" "VK_ICD_FILENAMES=$driver" "VK_DRIVER_FILES=$driver" \
    DBUS_SESSION_BUS_ADDRESS=unix:path=/nonexistent HERDR_TELEMETRY=0 HERDR_APP_NO_UPDATE=1 "$@")
}
window() { isolated "$app" "do" "$@"; }
finish() {
  isolated hc server stop >/dev/null 2>&1 || true
  for pid in "${pids[@]}"; do kill "$pid" 2>/dev/null || true; done
  wait
  rm -rf "$work" "$project"
}
trap finish EXIT

cp -rL ~/.config/herdr-app/{layouts,themes,icons,my-icons,mods,programs.json,keys.json,update-notes.json} "$config/herdr-app/"
chmod -R u+w "$config"
jq '{layout, "workspace.panels": ["files"], "frame.welcomed": "finished"}' ~/.config/herdr-app/shared.json >"$config/herdr-app/shared.json"
jq --argjson zoom "$zoom" '.appearance = "dark" | .zoom = $zoom' ~/.config/herdr-app/settings.json >"$config/herdr-app/settings.json"
cp ~/.config/zed/themes/graphite.json "$config/zed/themes/"
cat >"$config/zed/settings.json" <<'F'
{
  "helix_mode": true,
  "theme": "Graphite",
  "enable_language_server": false,
  "session": { "trust_all_worktrees": true },
  "experimental.theme_overrides": { "syntax": { "keyword": { "font_style": "italic" } } }
}
F
ln -s "$binary" "$home/bin/paned"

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

say() { echo "$(date +%s.%N) $1" >>"$work/captions"; sleep "${2:-0.8}"; }
# Takes the time until the next caption out of the video.
skip() { date +%s.%N >>"$work/skips"; }
press() { DISPLAY=$screen xdotool "$@"; }
keys() { for key in "$@"; do press key "$key"; sleep 0.35; done; }
type_() { press type --delay "${2:-50}" -- "$1"; }
shows() { # shows <text> [seconds]
  for ((i = 0; i < ${2:-60} * 5; i++)); do
    grep -qF -- "$1" <<<"$(isolated hc read "$paned")" && return
    sleep 0.2
  done
  echo "never showed: $1" >&2; isolated hc read "$paned" >&2; return 1
}
gone() { while grep -qF -- "$1" <<<"$(isolated hc read "$paned")"; do sleep 0.2; done; }
terminal() { jq -r .terminal; }

Xvfb "$screen" -screen 0 "${size}x24" -nolisten tcp >"$work/xvfb.log" 2>&1 & pids+=($!)
sleep 1
cat >"$work/openbox.xml" <<'F'
<?xml version="1.0"?><openbox_config xmlns="http://openbox.org/3.4/rc"><applications><application class="*"><decor>no</decor><maximized>yes</maximized><focus>yes</focus></application></applications></openbox_config>
F
DISPLAY=$screen openbox --config-file "$work/openbox.xml" >"$work/openbox.log" 2>&1 & pids+=($!)
isolated "$app" >"$work/app.log" 2>&1 & pids+=($!)
for _ in {1..50}; do isolated "$app" ls >/dev/null 2>&1 && break; sleep 0.2; done
sleep 2
press mousemove "${size%x*}" "${size#*x}"

film() {
  ffmpeg -v error -y -f x11grab -draw_mouse 0 -framerate 15 -video_size "$size" -i "$screen" \
    -c:v libx264 -qp 0 -preset ultrafast "$work/take.mkv" & camera=$!; pids+=("$camera")
  sleep 0.7
}

scene_search() {
  paned=$(window space.new --name fetcher --folder "$project" --argv '["paned","src/main.rs"]' | terminal)
  shows 'mod client'; sleep 1; film
  say 'space /   search the project while you type'; keys space slash; type_ attempt 250; sleep 1.2; keys Return; sleep 1.2
  say ':%s//round/g   replace it in every file'; type_ ':%s//round/g' 100; sleep 0.8; keys Return; sleep 2
  say ':w   save them all' 0.6; type_ ':w' 200; keys Return; sleep 2.2
}

# The agents use the login of the real home, and nothing else from it.
real() { printf '#!/bin/sh\nunset XDG_CONFIG_HOME XDG_DATA_HOME XDG_STATE_HOME\nexport HOME=%q\n%s\n' "$HOME" "$2" >"$home/bin/$1"; chmod +x "$home/bin/$1"; }

beside() { # beside <agent> <file>: the agent on the left and paned on the right
  agent=$(window space.new --name fetcher --folder "$project" --argv "[\"$1\"]" | terminal)
  sleep 5
  paned=$(window pane.split --direction right --argv "[\"paned\",\"$2\"]" | terminal)
  shows '| 1:1'
  window pane.resize --direction left --px 70 >/dev/null
}

scene_see() {
  real pi "exec $(command -v pi) --no-session --no-skills --no-context-files --no-prompt-templates --no-mcp --tools read,edit --thinking low --theme $work/pi.json --use-theme graphite"
  # Graphite's colors.
  jq '.name = "graphite"
    | .vars = {text: "#d2d4d9", muted: "#98999b", violet: "#96b2d7", blue: "#96b2d7", green: "#a6bd91", red: "#dc8c95", yellow: "#d8be87", blueBg: "#394454"}
    | .colors += {border: "#98999b", borderAccent: "#96b2d7", borderMuted: "#696a6d", dim: "#818793", thinkingText: "#818793",
        toolPendingBg: "#202226", toolSuccessBg: "#202226", toolErrorBg: "#382a2e", syntaxKeyword: "#b5a2ce", syntaxFunction: "#96b2d7",
        syntaxVariable: "text", syntaxString: "green", syntaxNumber: "#e5c07b", syntaxType: "yellow", thinkingLow: "#696a6d"}' \
    "$(find "$(dirname "$(readlink -f "$(command -v pi)")")/.." -path '*theme/dark.json' | head -1)" >"$work/pi.json"
  beside pi src/main.rs
  isolated hc send "$agent" 'Read src/main.rs, src/client.rs and src/retry.rs. Answer only: ready.' >/dev/null
  sleep 2; hc_wait; film
  say 'space F   follow what the agent changes' 0.6; keys space F; sleep 0.6
  isolated hc send "$agent" 'Wait 100 ms before the first retry and double it each time, in retry.rs. Once that edit is done, print each retry in client.rs. Keep it simple and lines under 60 characters. Only edit, and answer in one short line.' >/dev/null
  sleep 2; hc_wait; sleep 1.2
  say 'space G   all the changes on one page' 0.5; keys Escape space G; sleep 2.5
  say '] g   the next change' 0.4; type_ ']g' 200; sleep 1.2; type_ ']g' 200; sleep 2
}

claude_beside() {
  real claude "case \$1 in --print) exec $(command -v claude) --model sonnet --effort low \"\$@\";; esac
exec $(command -v claude) --safe-mode --permission-mode acceptEdits --model sonnet --effort low --tools Read,Edit --settings '{\"spinnerTipsEnabled\":false}'"
  beside claude "${1:-src/retry.rs}"
}
# Long enough to scroll its start screen away, which shows the plan of the account.
introduce() {
  isolated hc send "$agent" 'Read src/main.rs, src/client.rs and src/retry.rs. Then list every function in them with one line on what it does, with an empty line between them, and end with: ready. In later edits, keep lines under 60 characters, and answer in one short line.' >/dev/null
}
ask() { keys space q; type_ 'what if the server is down a minute? one sentence'; sleep 0.8; keys Return; }

scene_ask() {
  claude_beside
  isolated hc send "$agent" 'Print each retry in src/client.rs. Only edit, and answer in one short line.' >/dev/null
  sleep 2; hc_wait; type_ 16j 50; film
  say 'x   select a line' 0.8; keys x; sleep 1
  say 'space q   ask about it' 0.5; ask; sleep 1.5
  skip; gone 'is thinking'
  say 'the answer comes from a new chat, and nothing gets edited' 6
  say 'space Q   resolve it' 0.6; keys space Q; sleep 2.5
}
scene_comment() {
  claude_beside
  introduce
  type_ 16j 50; keys x; ask; sleep 2; gone 'is thinking'; hc_wait; sleep 1; film
  say 'space m   comment on a discussion, which goes along' 1; keys space m; sleep 0.6
  type_ 'double the wait each time, up to 10 s'; sleep 0.8; keys Return; sleep 1.5
  say 'space m   or on any other line' 0.4; type_ '12kx' 80; sleep 0.4; keys space m
  type_ 'document what 0 means here'; sleep 0.8; keys Return; sleep 1.5
  say 'space M   send them all to the agent' 1; keys space M; sleep 0.5
  say 'space F   and watch the fixes' 0; keys space F; hc_wait; sleep 3
}

scene_demo() {
  claude_beside
  introduce
  sleep 2; hc_wait; film
  say 'space F   follow what the agent changes' 0.4; keys space F
  isolated hc send "$agent" 'Wait only 100 ms between retries, in src/retry.rs. Change one line.' >/dev/null
  sleep 2; hc_wait; sleep 1.2
  say 'space q   ask about it, without disturbing the agent' 0.3; keys Escape x; ask; sleep 1.2
  skip; gone 'is thinking'
  say 'the answer appears below the code' 4
  say 'space m   say what should change' 0.3; keys space m; type_ 'double the wait each time, up to 10 s'; sleep 0.8; keys Return; sleep 1
  say 'space M   send it to the agent, with the discussion' 0.3; keys space M; sleep 1.8
  say 'space G   all the changes on one page, as the fix arrives' 0.3; keys space G; hc_wait; sleep 3.5
}
scene_round() {
  # In the same folder, as another one would not be trusted.
  rm "$project"/src/*
  printf '//! The pieces that fall down.\n' >"$project/src/piece.rs"
  printf 'mod piece;\n\nfn main() {\n    println!("tetris");\n}\n' >"$project/src/main.rs"
  git add .; git commit -qm tetris
  claude_beside src/piece.rs
  # An agent does not make the same mistake each time, so this one is asked to.
  isolated hc send "$agent" 'Read src/main.rs and src/piece.rs. In this project the board and a piece are both a plain Vec<Vec<u8>> with 0 and 1, borrowed as &Vec<Vec<u8>>, without types of their own or an alias, until I say otherwise. Name the function of a piece after its letter, such as t(), and print rows with {:?}. Write short code without comments, with lines under 56 characters, and answer in one short line. List ten short facts about tetris, with an empty line between them, and end with: ready.' >/dev/null
  sleep 2; hc_wait
  keys space F
  isolated hc send "$agent" 'Add the T piece to src/piece.rs, and a function that tells if a piece fits on the board at x and y. Then print the T in src/main.rs.' >/dev/null
  shows 'fn fits'; sleep 0.5; picture 1 both
  hc_wait; keys Escape space G; sleep 1.5; picture 2
  type_ '/board: '; keys Return Escape x x space q; type_ "isn't this primitive obsession? one sentence"; keys Return
  sleep 1; gone 'is thinking'; sleep 5; picture 3
  keys space m; type_ 'yes, do that, but call it Shape'; sleep 0.5; picture 4
  keys Return; sleep 0.5; type_ '/fn t\('; keys Return Escape x space m; type_ 'call it t_piece'; keys Return; sleep 1; picture 5
  keys space M; sleep 2; hc_wait; keys Escape space G; sleep 0.5; type_ '/struct Shape'; keys Return Escape; sleep 1; picture 6 both
}
picture() { # picture <step> [both]: paned's pane, or the agent's too
  local crop=1136:1070:1330:100
  [[ ${2:-} == both ]] && crop=2004:1070:464:100
  ffmpeg -v error -y -f x11grab -draw_mouse 0 -video_size "$size" -i "$screen" -frames:v 1 \
    -filter_complex "trim=end_frame=1,crop=$crop,split[a][b];[a]palettegen[p];[b][p]paletteuse=dither=none" "$here/src/round-$1.png"
}
hc_wait() { isolated timeout 60 hc wait "$agent" >/dev/null; }

"scene_$scene"
[[ $scene == round ]] && exit
say end 0
kill -INT "$camera"; wait "$camera" || true

python3 - "$work" "$font" <<'F'
import subprocess, sys
work, font = sys.argv[1:]
lines = [line.rstrip("\n").split(" ", 1) for line in open(f"{work}/captions")]
times = [float(time) for time, _ in lines]
probe = ["ffprobe", "-v", "error", "-show_entries", "format=duration", "-of", "csv=p=0", f"{work}/take.mkv"]
start = times[-1] - float(subprocess.check_output(probe))
filters = "pad=iw:ih+34:0:34:color=0x101114"
for i, (_, text) in enumerate(lines[:-1]):
    open(f"{work}/caption{i}", "w").write(text)
    begin = 0 if i == 0 else times[i] - start
    end = times[i + 1] - start if i < len(lines) - 2 else 1e6
    filters += (f",drawtext=expansion=none:fontfile='{font}':textfile={work}/caption{i}:fontsize=18"
                f":fontcolor=0x96b2d7:x=16:y=8:enable='gte(t,{begin:.2f})*lt(t,{end:.2f})'")
try:
    skips = [float(line) for line in open(f"{work}/skips")]
except FileNotFoundError:
    skips = []
for skip in skips:
    until = min(time for time in times if time > skip) - start
    filters += f",select='not(between(t,{skip - start:.2f},{until:.2f}))'"
filters += ",setpts=N/15/TB,fps=10,split[a][b];[a]palettegen=max_colors=128:stats_mode=diff[p];[b][p]paletteuse=dither=none:diff_mode=rectangle"
subprocess.check_call(["ffmpeg", "-v", "error", "-y", "-i", f"{work}/take.mkv", "-filter_complex", "[0]" + filters, f"{work}/raw.gif"])
F
target=$here/src/$scene.gif
[[ $scene == demo ]] && target=$here/../docs/demo.gif
gifsicle -O3 --lossy=30 "$work/raw.gif" -o "$target"
ls -l "$target"
