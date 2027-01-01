#!/usr/bin/env bash
set -euo pipefail
source "$(dirname "$0")/smoke-lib.sh"

export XDG_CONFIG_HOME="$work/.config" XDG_DATA_HOME="$work/.data" XDG_STATE_HOME="$work/.data/state"
mkdir -p "$XDG_CONFIG_HOME/zed" "$work/src/deep"
echo .config >"$work/.gitignore"; echo .data >>"$work/.gitignore"
cat >"$XDG_CONFIG_HOME/zed/settings.json" <<'T'
{ "helix_mode": true, "enable_language_server": false }
T
echo 'fn target() {}' >"$work/src/deep/needle_file.rs"
echo 'let value_1 = "changed"; // new' >"$work/a.rs"
git -C "$work" init -q
commit_all "$work"

start() {
  stop; rm -rf "$XDG_STATE_HOME"
  tmux_ -f /dev/null new-session -d -x 80 -y 24 "$binary '$work/a.rs' 2>'$work/err'; cat '$work/err'; echo QUIT; sleep 60"
}

start
expect 'NORMAL | a.rs' 'helix mode comes from Zed settings'
keys w d
expect 'value_1 = "changed";' 'helix w d deletes the selected word'
if screen | grep -F 'let value_1 ' >/dev/null; then echo 'FAILED: helix w d'; screen; exit 1; fi
keys Space f
expect 'files' 'space f opens the picker in helix mode'
keys Escape Space f; type_ 'needle'; expect '> src/deep/needle_file.rs' 'finds needle'; keys Enter
expect 'fn target() {}' 'opens a second buffer'
keys g p
expect 'NORMAL | a.rs' 'g p goes to the previous buffer'
keys g n
expect 'NORMAL | src/deep/needle_file.rs' 'g n goes to the next one'
keys Space b
expect '> a.rs [+]' 'space b lists open buffers'
keys Enter
expect 'NORMAL | a.rs' 'enter switches to it'
keys ':' b c Enter
expect 'unsaved changes (:bc!' ':bc keeps unsaved edits'
keys ':' b c '!' Enter
expect 'NORMAL | src/deep/needle_file.rs' ':bc! closes the buffer'
if [[ $(screen) == *' a.rs'* ]]; then echo 'FAILED: buffer line still shown'; screen; exit 1; fi
echo 'ok: the buffer line hides again'
keys Space f; type_ 'a.rs'; expect '> a.rs' 'finds a.rs'; keys Enter
expect 'let value_1 = "changed";' 'reopening shows the file, not the discarded edits'
keys ':' b c Enter ':' b c Enter
expect '[no file]' 'closing the last buffer leaves an empty one'
keys ':' q Enter
expect QUIT 'quits helix session'

seq -f 'let value_%g = "text";' 1 60 >"$work/a.rs"
start
expect 'NORMAL | a.rs' 'reopens for searching'
keys /; type_ 'value_[23]\b'
expect '48;2;' 'matches show while typing' '' -e
keys Enter
expect '1 of 2' 'a regex finds two matches'
keys n
expect '2 of 2' 'n goes to the next match'
keys n
expect '1 of 2' 'n wraps around'
keys /; type_ 'value_50'
expect 'let value_50' 'typing previews the match'
keys Escape; sleep 0.3
keys n
expect '3:11 | match 2 of 2' 'escape keeps the earlier search and position'
keys N v n c X Escape
expect 'let X = "text";' 'n in select mode adds a selection'
if [[ $(screen | grep -c 'let X =') != 2 ]]; then echo 'FAILED: both matches change'; screen; exit 1; fi
echo 'ok: c changes both matches'
sleep 0.3; keys u; sleep 0.3; keys /; type_ 'value_('; keys Enter
expect 'bad pattern' 'an invalid regex is explained'
keys /; type_ 'nothing_here'; keys Enter
expect 'not found: nothing_here' 'a missing text is reported'
keys Space /; type_ 'fn \w+\(|value_7 '; keys Enter
expect '| match 1 of 2' 'space / searches the project'
expect '    1 fn target() {}' 'results show their line'
keys n Enter
expect 'NORMAL | src/deep/needle_file.rs' 'enter opens a result'
keys Space /; type_ 'qqqq'; keys Enter
expect 'not found in the project: qqqq' 'a project search can find nothing'
keys ':' 'q' '!' Enter
expect QUIT 'quits search session'
echo 'all passed'
