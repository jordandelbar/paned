#!/usr/bin/env bash
set -euo pipefail
source "$(dirname "$0")/smoke-lib.sh"

# Never read the developer's own Zed settings.
export XDG_CONFIG_HOME="$work/.config" XDG_DATA_HOME="$work/.data" XDG_STATE_HOME="$work/.data/state"
mkdir -p "$XDG_CONFIG_HOME/zed/themes" "$work/src/deep"
echo .config >"$work/.gitignore"; echo .data >>"$work/.gitignore"
cat >"$XDG_CONFIG_HOME/zed/themes/t.json" <<'T'
{ "name": "Smoke", "author": "t", "themes": [{ "name": "Smoke", "appearance": "dark",
  "style": { "editor.background": "#010203", "text": "#ddeeff",
             "syntax": { "keyword": { "color": "#0a0b0c" } } } }] }
T
cat >"$XDG_CONFIG_HOME/zed/settings.json" <<'T'
{ // comments and trailing commas are allowed
  "vim_mode": true, "enable_language_server": false,
  "theme": { "mode": "system", "light": "One Light", "dark": "Smoke", }, }
T
echo 'fn target() {}' >"$work/src/deep/needle_file.rs"
git -C "$work" init -q
seq -f 'let value_%g = "text";' 1 60 >"$work/a.rs"
commit_all "$work"

start() {
  stop; rm -rf "$XDG_STATE_HOME"
  tmux_ -f /dev/null new-session -d -x 80 -y 24 "$binary '$work/a.rs' 2>'$work/err'; cat '$work/err'; echo QUIT; sleep 60"
}

start
expect 'NORMAL | a.rs' 'opens in vim normal mode'
expect '48;2;1;2;3m' 'the theme background comes from Zed settings' '' -e
expect '38;2;10;11;12m' 'so do its syntax colours' '' -e
keys w c i w; type_ renamed; keys Escape
expect 'let renamed = "text";' 'ciw replaces a word'
expect '▎   1 let renamed' 'the edit is marked as an unstaged change'
keys u
expect 'let value_1 = "text";' 'u undoes it'
expect '    1 let value_1' 'the mark disappears'
keys j d d
expect '▔   2 let value_3' 'dd marks a deletion'
keys u G
expect 'value_60' 'G scrolls to the end'
keys g g c i '"'; type_ changed; keys Escape d o
expect 'let value_1 = "text";' 'do expands the hunk inline'
keys d O
expect '┆   1 let value_1 = "changed"' 'dO stages the hunk'
# The screen shows it before git has written it.
eventually '[[ $(git -C "$work" diff --cached) == *"+let value_1 = \"changed\";"* ]]' 'git sees the staged hunk'
keys d O
expect '▎   1 let value_1 = "changed"' 'dO unstages it again'
keys / ; type_ 'value_42'; keys Enter
expect '42:5 | match 1 of 1' '/ searches instead of editing'
keys V ':' Escape Escape g g
# The first row is now the expanded hunk's deleted line, which is read-only.
keys j x ':' q Enter
expect 'unsaved changes' ':q refuses to drop edits'
keys Escape Space f
expect 'files' 'space f opens the picker'
type_ 'ndlfile'
expect '> src/deep/needle_file.rs' 'fuzzy search finds a nested file'
keys Enter
expect 'fn target() {}' 'enter opens it'
expect ' a.rs [+]  needle_file.rs' 'the buffer line lists both files'
keys H
expect 'NORMAL | a.rs' 'shift-h goes to the previous buffer'
keys L
expect 'NORMAL | src/deep/needle_file.rs' 'shift-l goes to the next one'
keys ':' q Enter
expect 'unsaved changes in a.rs' ':q still protects the other file'
keys Space f; type_ 'a.rs'; expect '> a.rs' 'finds a.rs'; keys Enter
expect 'a.rs [+]' 'switching back keeps the unsaved edit'
keys u G o; type_ '// last'; keys Escape ':' w q Enter
expect QUIT 'quits after :wq'
grep -qF '// last' "$work/a.rs"
echo 'ok: :wq saves'

start
expect 'NORMAL | a.rs' 'reopens'
keys ':' q Enter
expect QUIT 'quits cleanly'
rm "$work/a.rs"
start
expect 'NORMAL | a.rs' 'opens a missing file'
keys i; type_ 'let value_1 = "changed"; // new'; keys Escape ':' w q Enter
expect QUIT 'quits after creating file'
grep -qF 'value_1' "$work/a.rs"
echo 'ok: creates a new file'

start_directory() {
  stop; rm -rf "$XDG_STATE_HOME"
  tmux_ -f /dev/null new-session -d -x 80 -y 24 -c "$work/src" "$binary 2>'$work/err'; cat '$work/err'; echo QUIT; sleep 60"
}
start_directory
expect 'Find a file' 'no arguments opens the repository'
keys Space f; expect 'needle_file.rs' 'and space f lists its files'
type_ 'needle'; tmux_ send-keys Enter
expect 'fn target() {}' 'enter right after typing opens the right file'
keys ':' q Enter
expect QUIT 'quits directory session'
echo 'all passed'
