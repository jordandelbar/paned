#!/usr/bin/env bash
# Checks language server features with the rust-analyzer on PATH.
set -euo pipefail
unset WAYLAND_DISPLAY DISPLAY # Leaves the real clipboard alone.
cd "$(dirname "$0")"
binary=$PWD/target/debug/zedlib
work=$(mktemp -d)
session=zedlib-lsp-$$
tmux_() { tmux -L "$session" "$@"; }
trap 'tmux_ kill-server 2>/dev/null || true; rm -rf "$work"' EXIT
export XDG_CONFIG_HOME="$work/.config" XDG_DATA_HOME="$work/.data"

mkdir -p "$work/src" "$XDG_CONFIG_HOME/zed"
echo '{ "helix_mode": true }' >"$XDG_CONFIG_HOME/zed/settings.json"
printf 'target\n.config\n.data\n' >"$work/.gitignore"
printf '[package]\nname = "smoke"\nversion = "0.1.0"\nedition = "2021"\n' >"$work/Cargo.toml"
cat >"$work/src/helper.rs" <<'R'
/// Doubles its input.
pub fn double_it(value: u32) -> u32 {
    value * 2
}
R
cat >"$work/src/main.rs" <<'R'
mod helper;

fn main() {
    let answer = helper::double_it(21);
    println!("{answer}");
    let wrong: u32 = "text";
}
R
git -C "$work" init -q
# Opened through `..` and a symlink, as cargo reports errors under the real path.
mkdir "$work/elsewhere"; ln -s "$work" "$work/link"; echo link >>"$work/.gitignore"

screen() { tmux_ capture-pane -p "$@"; }
keys() { for key in "$@"; do tmux_ send-keys "$key"; sleep 0.08; done; }
expect() {
  for _ in $(seq "${3:-100}"); do
    if [[ $(screen) == *"$1"* ]]; then echo "ok: $2"; return; fi
    sleep 0.1
  done
  echo "FAILED: $2 (wanted '$1')"; screen; exit 1
}
tmux_ -f /dev/null new-session -d -x 110 -y 24 -c "$work/elsewhere" "$binary ../link/src/main.rs 2>'$work/err'; cat '$work/err'; sleep 60"

expect 'HELIX_NORMAL | src/main.rs' 'opens'
expect '1 errors' 'diagnostics arrive' 600
if pgrep -P "$(tmux_ display -p '#{pane_pid}')" zedlib | xargs -I{} readlink /proc/{}/cwd | grep -qx "$work"; then
  echo 'ok: runs in the project folder'
else
  echo 'FAILED: runs in the project folder'; exit 1
fi
keys ':' 6 Enter
expect 'expected u32' 'the cursor line shows its diagnostic'
keys ':' 4 Enter / ; tmux_ send-keys -l 'double_it'; keys Enter
expect '4:34' 'the cursor is on the call'
# Hover stays empty until the server has indexed the project.
for _ in $(seq 60); do
  keys Space k
  sleep 0.4
  if [[ $(screen) == *'Doubles its input.'* ]]; then break; fi
done
expect 'Doubles its input.' 'space k shows hover docs'
keys Escape g d
expect 'src/helper.rs | 2:8' 'g d opens the definition in another file'
keys C-o
expect 'src/main.rs | 4:34' 'ctrl-o returns'
keys g r
expect 'src/helper.rs:2' 'g r lists the references'
keys Escape Space r
expect 'rename to: double_it' 'space r asks for a name'
tmux_ send-keys -l '_twice'; keys Enter
expect 'helper::double_it_twice(21)' 'the rename changes this file'
expect 'changed 2 files' 'and the other one'
keys ':' w a Enter
sleep 2
grep -q 'fn double_it_twice' "$work/src/helper.rs"
grep -q 'double_it_twice' "$work/src/main.rs"
echo 'ok: :wa saves both'
keys ':' 5 Enter o; tmux_ send-keys -l 'helper::dou'
expect 'double_it_twice(' 'completion opens while typing'
expect 'double_it_twice(u32) -> u32' 'and shows the signature'
keys Enter Escape
expect 'helper::double_it_twice(value)' 'enter accepts it'
keys u ':' 4 Enter /; tmux_ send-keys -l 'double_it'; keys Enter Space a
expect 'Inline `helper::double_it_twice`' 'space a lists code actions'
keys Enter
expect 'changed 1 file' 'enter applies one'
keys ':' 1 Enter o; tmux_ send-keys -l 'wwoeur'; keys Escape
for _ in $(seq 100); do
  if [[ $(screen -e) =~ 58\;2\;[0-9\;]+mwwoeu ]]; then break; fi
  sleep 0.1
done
if [[ ! $(screen -e) =~ 58\;2\;[0-9\;]+mwwoeu ]]; then echo 'FAILED: a point error marks its word'; screen -e; exit 1; fi
echo 'ok: an error at a single point marks its whole word'
keys u
if [[ $(screen) == *wwoeur* ]]; then echo 'FAILED: undo'; screen; exit 1; fi
keys ':' 1 Enter O; tmux_ send-keys -l 'use missing::x;'; keys Escape ':' w Enter
expect 'unresolved import `missing`' 'errors from cargo check show after saving' 300
keys ':' 'q' '!' Enter
sleep 2
for pid in $(pgrep rust-analyzer || true); do
  if [[ $(readlink "/proc/$pid/cwd") == "$work"* ]]; then echo 'FAILED: server left running'; exit 1; fi
done
echo 'ok: quitting stops the server'
echo 'all passed'
