#!/usr/bin/env bash
# Drives the real binary in tmux against a throwaway git repository.
set -euo pipefail
unset WAYLAND_DISPLAY DISPLAY # Leaves the real clipboard alone.
cd "$(dirname "$0")"
binary=$PWD/target/debug/zedlib
work=$(mktemp -d)
session=zedlib-smoke-$$
tmux_() { tmux -L "$session" "$@"; }
trap 'tmux_ kill-server 2>/dev/null || true; rm -rf "$work"' EXIT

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
  "theme": { "mode": "system", "light": "One Light", "dark": "Smoke", }, }
T
echo 'fn target() {}' >"$work/src/deep/needle_file.rs"
git -C "$work" init -q
seq -f 'let value_%g = "text";' 1 60 >"$work/a.rs"
git -C "$work" add .
git -C "$work" -c user.name=t -c user.email=t@t -c commit.gpgsign=false commit -qm init

screen() { tmux_ capture-pane -p "$@"; }
keys() { for key in "$@"; do tmux_ send-keys "$key"; sleep 0.05; done; }
expect() {
  for _ in $(seq 100); do
    # Compared in the shell: `grep -q` can close the pipe early, which pipefail reports as failure.
    if [[ $(screen ${3:-}) == *"$1"* ]]; then echo "ok: $2"; return; fi
    sleep 0.1
  done
  echo "FAILED: $2 (wanted '$1')"; screen; exit 1
}
start() {
  tmux_ kill-server 2>/dev/null || true; rm -rf "$XDG_STATE_HOME"
  tmux_ -f /dev/null new-session -d -x 80 -y 24 "$binary '$work/a.rs' 2>'$work/err'; cat '$work/err'; sleep 60"
}

start
expect 'NORMAL | a.rs' 'opens in vim normal mode'
expect '48;2;1;2;3m' 'the theme background comes from Zed settings' -e
expect '38;2;10;11;12m' 'so do its syntax colours' -e
keys w c i w; tmux_ send-keys -l renamed; keys Escape
expect 'let renamed = "text";' 'ciw replaces a word'
expect '▎   1 let renamed' 'the edit is marked as an unstaged change'
keys u
expect 'let value_1 = "text";' 'u undoes it'
expect '    1 let value_1' 'the mark disappears'
keys j d d
expect '▔   2 let value_3' 'dd marks a deletion'
keys u G
expect 'value_60' 'G scrolls to the end'
keys g g c i '"'; tmux_ send-keys -l changed; keys Escape d o
expect 'let value_1 = "text";' 'do expands the hunk inline'
keys d O
expect '┆   1 let value_1 = "changed"' 'dO stages the hunk'
git -C "$work" diff --cached | grep -qF '+let value_1 = "changed";'
echo 'ok: git sees the staged hunk'
keys d O
expect '▎   1 let value_1 = "changed"' 'dO unstages it again'
keys / ; tmux_ send-keys -l 'value_42'; keys Enter
expect '42:5 | match 1 of 1' '/ searches instead of editing'
keys V ':' Escape Escape g g
# The first row is now the expanded hunk's deleted line, which is read-only.
keys j x ':' q Enter
expect 'unsaved changes' ':q refuses to drop edits'
keys Escape Space f
expect 'files' 'space f opens the picker'
tmux_ send-keys -l 'ndlfile'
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
keys Space f; tmux_ send-keys -l 'a.rs'; sleep 0.3; keys Enter
expect 'a.rs [+]' 'switching back keeps the unsaved edit'
keys u G o; tmux_ send-keys -l '// last'; keys Escape ':' w q Enter
sleep 1
grep -qF '// last' "$work/a.rs"
echo 'ok: :wq saves'

start
expect 'NORMAL | a.rs' 'reopens'
keys ':' q Enter
sleep 1
rm "$work/a.rs"
start
expect 'NORMAL | a.rs' 'opens a missing file'
keys i; tmux_ send-keys -l 'let value_1 = "changed"; // new'; keys Escape ':' w q Enter
sleep 1
grep -qF 'value_1' "$work/a.rs"
echo 'ok: creates a new file'

start_directory() {
  tmux_ kill-server 2>/dev/null || true; rm -rf "$XDG_STATE_HOME"
  tmux_ -f /dev/null new-session -d -x 80 -y 24 -c "$work/src" "$binary 2>'$work/err'; cat '$work/err'; sleep 60"
}
start_directory
expect 'Find a file' 'no arguments opens the repository'
keys Space f; expect 'needle_file.rs' 'and space f lists its files'
tmux_ send-keys -l 'needle'; tmux_ send-keys Enter
expect 'fn target() {}' 'enter right after typing opens the right file'
keys ':' q Enter

sed -i 's/"theme"/"helix_mode": true, "theme"/' "$XDG_CONFIG_HOME/zed/settings.json"
start
expect 'NORMAL | a.rs' 'helix mode comes from Zed settings'
keys w d
expect 'value_1 = "changed";' 'helix w d deletes the selected word'
if screen | grep -qF 'let value_1 '; then echo 'FAILED: helix w d'; screen; exit 1; fi
keys Space f
expect 'files' 'space f opens the picker in helix mode'
keys Escape Space f; tmux_ send-keys -l 'needle'; sleep 0.4; keys Enter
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
keys Space f; tmux_ send-keys -l 'a.rs'; sleep 0.4; keys Enter
expect 'let value_1 = "changed";' 'reopening shows the file, not the discarded edits'
keys ':' b c Enter ':' b c Enter
expect '[no file]' 'closing the last buffer leaves an empty one'
keys ':' q Enter
sleep 1
if tmux_ capture-pane -p | grep -q 'HELIX'; then echo 'FAILED: :q'; exit 1; fi
# Search, in helix mode.
seq -f 'let value_%g = "text";' 1 60 >"$work/a.rs"
start
expect 'NORMAL | a.rs' 'reopens for searching'
keys /; tmux_ send-keys -l 'value_[23]\b'
expect '48;2;' 'matches show while typing' -e
keys Enter
expect '1 of 2' 'a regex finds two matches'
keys n
expect '2 of 2' 'n goes to the next match'
keys n
expect '1 of 2' 'n wraps around'
keys /; tmux_ send-keys -l 'value_50'; sleep 0.3
expect 'let value_50' 'typing previews the match'
keys Escape; sleep 0.6
keys n
expect '3:11 | match 2 of 2' 'escape keeps the earlier search and position'
keys N v n c X Escape
expect 'let X = "text";' 'n in select mode adds a selection'
if [[ $(screen | grep -c 'let X =') != 2 ]]; then echo 'FAILED: both matches change'; screen; exit 1; fi
echo 'ok: c changes both matches'
sleep 0.6; keys u; sleep 0.6; keys /; tmux_ send-keys -l 'value_('; keys Enter
expect 'bad pattern' 'an invalid regex is explained'
keys /; tmux_ send-keys -l 'nothing_here'; keys Enter
expect 'not found: nothing_here' 'a missing text is reported'
keys Space /; tmux_ send-keys -l 'fn \w+\(|value_7 '; keys Enter
expect '2 results' 'space / searches the project'
expect 'src/deep/needle_file.rs:1  fn target() {}' 'results show their line'
tmux_ resize-window -x 40 -y 24
expect '  src/deep/needle_file.rs:1  fn' 'narrow panes keep the path of a result'
tmux_ resize-window -x 80 -y 24
tmux_ send-keys -l 'needle'; sleep 0.3; keys Enter
expect 'NORMAL | src/deep/needle_file.rs' 'enter opens a result'
keys Space /; tmux_ send-keys -l 'qqqq'; keys Enter
expect 'not found in the project: qqqq' 'a project search can find nothing'
keys ':' 'q' '!' Enter

# Reviewing changes, in helix mode.
git -C "$work" checkout -q -- .
echo err >>"$work/.git/info/exclude"
mkdir -p "$work/more"; echo 'fn added() {}' >"$work/more/fresh.rs"
rm "$work/src/deep/needle_file.rs"
sed -i 's/value_1 =/first =/; s/value_40 =/fortieth =/; /value_50 /d' "$work/a.rs"
tmux_ kill-server 2>/dev/null || true; rm -rf "$XDG_STATE_HOME"
tmux_ -f /dev/null new-session -d -x 80 -y 24 -c "$work" "$binary . 2>'$work/err'; cat '$work/err'; sleep 60"
expect 'Find a file' 'opens the project'
keys Space g
expect '3 changed files' 'space g lists the changed files'
expect 'a.rs  modified +2 -3' 'with what changed in them'
row=$(screen -e | grep 'a.rs' | head -1)
[[ $row =~ 38\;2\;([0-9;]+)m\+2 ]] && added=${BASH_REMATCH[1]}
[[ $row =~ 38\;2\;([0-9;]+)m-3 && ${BASH_REMATCH[1]} != "${added:?+2 has no color}" ]] || { echo 'FAILED: colors'; echo "$row" | cat -v; exit 1; }
echo 'ok: with added and removed counts in their own colors'
expect 'src/deep/needle_file.rs  deleted' 'including deleted files'
expect 'more/fresh.rs  untracked' 'and untracked ones'
echo 'fn late() {}' >"$work/more/late.rs"
expect '4 changed files' 'the list follows changes on disk'
tmux_ send-keys -l 'a.rs'; sleep 0.3; keys Enter
expect ' let value_1 = "text";' 'opening one shows its old lines'
expect 'a.rs | 1:1' 'and starts at the first change'
keys ']' g
expect 'let value_40 = "text";' 'every change is expanded'
keys Space D
expect 'a.rs | 40:1' 'space D keeps the cursor in place'
sleep 0.4
if [[ $(screen) == *'value_40 ='* ]]; then echo 'FAILED: space D hides every change'; screen; exit 1; fi
echo 'ok: space D hides every change'
keys Space D
expect 'let value_40 = "text";' 'space D shows them again'
keys Space g; tmux_ send-keys -l 'needle'; sleep 0.3; keys Enter
expect 'fn target() {}' 'a deleted file shows its old text'
keys Space g; tmux_ send-keys -l 'fresh'; sleep 0.3; keys Enter
expect 'fn added() {}' 'an untracked file opens'
keys ':' q Enter; sleep 1
if [[ -e $work/src/deep/needle_file.rs ]]; then echo 'FAILED: looking at a deleted file restored it'; exit 1; fi
echo 'ok: looking at a deleted file does not restore it'

# Search, in vim mode.
sed -i 's/"helix_mode": true, //' "$XDG_CONFIG_HOME/zed/settings.json"
printf 'foo bar\nfoobar foo\nend foo\n' >"$work/a.rs"
start
expect ' NORMAL | a.rs' 'back in vim mode'
keys '*'
expect '2 of 3' 'star finds whole words only'
keys '#'
expect '1 of 3' 'hash goes backwards'
keys v /; tmux_ send-keys -l 'end'; keys Enter d
expect '1 nd foo' 'a visual selection extends to the match'
keys ':' 'q' '!' Enter

# Indent guides.
sed -i 's/"editor.background"/"editor.indent_guide": "#141516", "editor.indent_guide_active": "#171819", &/' \
  "$XDG_CONFIG_HOME/zed/themes/t.json"
printf 'fn a() {\n    if b {\n        c();\n\n        d("    e");\n    }\n}\n' >"$work/a.rs"
start
expect '▏   if b {' 'an indented line has a guide'
expect '▏   ▏   c();' 'a nested line has two'
expect $'  4 ▏   ▏\n' 'guides continue through a blank line'
expect 'd("    e");' 'spaces inside the text have none'
keys j j
expect '38;2;20;21;22m▏' 'guides use the theme color' -e
expect '38;2;23;24;25m▏' 'the block with the cursor uses the active color' -e
keys '>' '>'
expect '▏   ▏   ▏   c();' 'indenting adds a guide'
keys ':' 'q' '!' Enter
sed -i 's/{ \/\/ comments/{ "indent_guides": { "enabled": false }, \/\/ comments/' "$XDG_CONFIG_HOME/zed/settings.json"
start
expect '     if b {' 'the Zed setting turns guides off'
if [[ $(screen) == *▏* ]]; then echo 'FAILED: no guides are left'; screen; exit 1; fi
echo 'ok: no guides are left'
keys ':' 'q' '!' Enter
echo 'all passed'
