#!/usr/bin/env bash
# Changes to Zed's settings and keymap while zedlib runs.
set -euo pipefail
source "$(dirname "$0")/smoke-lib.sh"
export XDG_CONFIG_HOME="$work/config" XDG_DATA_HOME="$work/data" XDG_STATE_HOME="$work/state"
config=$work/config/zed
mkdir -p "$config" "$work/project"; git init -q "$work/project"
printf 'fn main() {}\nstruct Two;\nstruct Three;\n' >"$work/project/main.rs"
settings() { echo "$1" >"$config/settings.json"; }
color_of() { screen -e | grep -oE "38;2;[0-9;]+m$1" | head -1; }
used="Zed's new settings are in use"

settings '{ "helix_mode": true, "theme": "One Dark", "enable_language_server": false }'
tmux_ -f /dev/null new-session -d -x 80 -y 24 -c "$work/project" "$binary main.rs 2>'$work/err'; cat '$work/err'; echo QUIT; sleep 60"
expect 'NORMAL | main.rs' 'opens'
for _ in $(seq 50); do dark=$(color_of fn); [[ -n $dark ]] && break; sleep 0.1; done
[[ -n $dark ]] || fail 'in color'; echo 'ok: in color'
keys i; type_ 'xy '; keys Escape; expect '1 xy fn main' 'edits'

settings '{ "helix_mode": true, "theme": "One Light", "enable_language_server": false }'
expect "$used" 'a new theme is noticed'
expect '1 xy fn main' 'the edits stay'
for _ in $(seq 30); do light=$(color_of fn); [[ $light != "$dark" ]] && break; sleep 0.1; done
[[ -n $light && $light != "$dark" ]] || fail 'the code has new colors'; echo 'ok: the code has new colors'
keys Escape; expect 'main.rs [+] | 1:' 'the message goes away'

settings '{ "vim_mode": true, "theme": "One Light", "enable_language_server": false }'
expect "$used" 'a new mode is noticed'
keys g g d d; expect '1 struct Two' 'vim keys work'; keys u; expect '1 xy fn main' 'and undo'
settings '{ "helix_mode": true, "theme": "One Light", "enable_language_server": false }'
expect "$used" 'and back again'
keys g g x d; expect '1 struct Two' 'helix keys work'; keys u; expect '1 xy fn main' 'and undo'
keys Space f; expect '1 files' 'so does space f'; keys Escape

echo '[ { "context": "Editor", "bindings": { "ctrl-t": "editor::MoveLineDown" } } ]' >"$config/keymap.json"
expect "$used" 'a new keymap is noticed'
keys g g C-t; expect '1 struct Two' 'its keys work'; keys u; expect '1 xy fn main' 'and undo'

echo '[ { broken' >"$config/keymap.json"
expect "Zed's new settings are not in use: keymap.json" 'a mistake is reported'
keys g g C-t; expect '1 struct Two' 'and the last keymap stays'; keys u
settings '{ "theme": '
expect "Zed's new settings are not in use: settings.json" 'in the settings too'
keys g g C-t; expect '1 struct Two' 'which also stay'; keys u
[[ $(color_of fn) == "$light" ]] || fail 'with their colors'; echo 'ok: with their colors'

# Config managers replace links, and may give every file the same date.
echo '[]' >"$work/keys-1"; echo '[ { "context": "Editor", "bindings": { "ctrl-y": "editor::MoveLineDown" } } ]' >"$work/keys-2"
echo '{ "helix_mode": true, "enable_language_server": false }' >"$work/settings"
touch -d @1 "$work"/keys-? "$work/settings"
ln -sf "$work/settings" "$config/settings.json"; ln -sf "$work/keys-1" "$config/keymap.json"
expect "$used" 'links are followed'
keys g g C-t; without '1 struct Two' 'a removed key stops working'
ln -sfn "$work/keys-2" "$config/keymap.json"
expect "$used" 'a replaced link is noticed'
keys g g C-y; expect '1 struct Two' 'and used'
keys ':'; type_ 'q!'; keys Enter; expect QUIT 'quits'
echo 'all good'
