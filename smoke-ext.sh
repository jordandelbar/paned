#!/usr/bin/env bash
# Checks extension languages with a copy of the TOML extension that Zed has installed.
set -euo pipefail
unset WAYLAND_DISPLAY DISPLAY # Leaves the real clipboard alone.
cd "$(dirname "$0")"
binary=$PWD/target/debug/zedlib
source=${XDG_DATA_HOME:-$HOME/.local/share}/zed/extensions
if [[ ! -d $source/installed/toml ]] || ! command -v taplo >/dev/null; then
  echo 'skipped: needs the TOML extension in Zed, and taplo on PATH'; exit 0
fi
work=$(mktemp -d)
session=zedlib-ext-$$
tmux_() { tmux -L "$session" "$@"; }
trap 'tmux_ kill-server 2>/dev/null || true; rm -rf "$work"' EXIT
export XDG_CONFIG_HOME="$work/.config" XDG_DATA_HOME="$work/.data" XDG_STATE_HOME="$work/.data/state"
extensions=$XDG_DATA_HOME/zed/extensions
mkdir -p "$extensions/installed" "$XDG_CONFIG_HOME/zed"
cp -r "$source/installed/toml" "$extensions/installed/"
cp "$source/index.json" "$extensions/"
echo '{ "helix_mode": true }' >"$XDG_CONFIG_HOME/zed/settings.json"
printf '[package]\nname = "x"\nbad = = 3\n' >"$work/a.toml"
git -C "$work" init -q

screen() { tmux_ capture-pane -p "$@"; }
expect() {
  for _ in $(seq 300); do
    if [[ $(screen ${3:-}) == *"$1"* ]]; then echo "ok: $2"; return; fi
    sleep 0.1
  done
  echo "FAILED: $2 (wanted '$1')"; screen; exit 1
}
start() {
  tmux_ kill-server 2>/dev/null || true
  tmux_ -f /dev/null new-session -d -x 80 -y 12 -c "$work" "$binary a.toml 2>'$work/err'; cat '$work/err'; sleep 60"
}
start
expect 'NORMAL | a.toml' 'opens'
expect '✘' 'taplo reports the syntax error'
if [[ $(screen -e | grep -o '38;2;[0-9;]*m' | sort -u | wc -l) -lt 6 ]]; then echo 'FAILED: no highlighting'; screen -e; exit 1; fi
echo 'ok: TOML is highlighted'
echo '{' >"$extensions/index.json"
start
expect 'Zed extensions ignored' 'a broken extension index is reported, and the file still opens'
echo 'all passed'
