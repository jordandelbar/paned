#!/usr/bin/env bash
# Key hints, and the user's own Zed keymap.
set -euo pipefail
unset WAYLAND_DISPLAY DISPLAY HC_TERMINAL_ID
cd "$(dirname "$0")"
binary=$PWD/target/debug/zedlib
work=$(mktemp -d)
session=zedlib-keys-$$
tmux_() { tmux -L "$session" "$@"; }
trap 'tmux_ kill-server 2>/dev/null || true; rm -rf "$work"' EXIT
export XDG_CONFIG_HOME="$work/config" XDG_DATA_HOME="$work/data" XDG_STATE_HOME="$work/state"
screen() { tmux_ capture-pane -p "$@"; }
keys() { for key in "$@"; do tmux_ send-keys "$key"; sleep 0.08; done; }
fail() { echo "FAILED: $1"; screen; cat "$work/err"; exit 1; }
expect() {
  for _ in $(seq 80); do [[ $(screen) == *"$1"* ]] && { echo "ok: $2"; return; }; sleep 0.1; done
  fail "$2 (no '$1')"
}
without() { sleep 0.3; [[ $(screen) != *"$1"* ]] || fail "$2"; echo "ok: $2"; }
start() { # start <settings> <rows>
  tmux_ kill-server 2>/dev/null || true; rm -rf "$work/state"
  echo "$1" >"$work/config/zed/settings.json"
  tmux_ -f /dev/null new-session -d -x 80 -y "$2" -c "$work/project" "$binary a.txt 2>'$work/err'; cat '$work/err'; echo QUIT; sleep 60"
  expect 'NORMAL |' 'starts'
}
mkdir -p "$work/config/zed" "$work/project"
git init -q "$work/project"
seq -f 'line %g' 30 >"$work/project/a.txt"; echo other >"$work/project/b.txt"
git -C "$work/project" add .; git -C "$work/project" -c user.name=t -c user.email=t@t -c commit.gpgsign=false commit -qm i
sed -i 's/^line 5$/five/; s/^line 15$/fifteen/; /^line 20$/d; s/^line 25$/twentyfive/' "$work/project/a.txt"
hunks() {
  sleep 1
  for row in 5 15 20 24; do keys ']' g; expect "a.txt | $row:1" "] g goes to the change on line $row"; done
  for row in 20 15 5; do keys '[' g; expect "a.txt | $row:1" "[ g goes back to line $row"; done
}

start '{ "helix_mode": true }' 24
keys Space; without '╭' 'nothing shows right away'
expect '╭' 'after a pause, the next keys show'
expect 'f  find a file' 'with what they do'
expect 'S  symbols in the project' 'also shifted ones'
without 'split' 'but none for panes'
expect 'a.txt | 1:1' 'and the cursor stays'
keys f; expect '2 files' 'a listed key works'
keys Escape; without '╭' 'and the hints are gone'
keys Space f; expect '2 files' 'quick typing works as before'; keys Escape
keys g; expect 'go to definition' 'g has hints too'
expect 'find all references' 'letters come first where not all fit'
keys Escape; without '╭' 'esc closes them'
hunks
keys ']'; expect 'next change' '] has hints'; keys g; expect 'a.txt | 15:1' 'that work'
keys '['; expect 'previous change' '[ too'; keys Escape; without '╭' 'and close'
keys f; sleep 1; without '╭' 'none where any key will do'; keys Escape
keys i Space; sleep 1; without '╭' 'none while typing'; keys Escape u
tmux_ resize-window -x 40 -y 9; sleep 0.3; keys Space
expect '…' 'a small pane shows what fits'

start '{ "vim_mode": true }' 24
keys Space; expect 'find a file' 'vim has hints'
sleep 1.5; expect 'find a file' 'that stay'
keys b; expect 'results' 'and work'; keys Escape

start '{ "helix_mode": true }' 40; sleep 1
keys ']' g; expect '  line 5' 'a change shows its old line'
keys ']' g; expect '  line 15' 'so does the next'; without '  line 5' 'and the last one closes'
keys g o; without '  line 15' 'g o closes it'
keys g o; expect '  line 15' 'or opens it to stay'
keys ']' g; expect '  line 20' 'deleted lines show too'
expect '  line 15' 'what someone opened stays'
keys '[' g; without '  line 20' 'going back closes too'
keys Escape; expect '  line 15' 'esc leaves what someone opened'
keys g o g g; keys ']' g; expect '  line 5' 'again from the top'
keys Escape; without '  line 5' 'esc closes it'
keys ']' g; expect '  line 15' 'on to the next'
keys Space D; expect '  line 25' 'space D still opens all of them'; expect '  line 5' 'every one'
keys ']' g; expect '  line 5' 'which stay open'; expect '  line 15' 'when moving'
keys Space D; without '  line 5' 'and closes them'
without '[+]' 'nothing was edited'

cat >"$work/config/zed/keymap.json" <<'K'
[ // Comments are fine.
  { "context": "Editor && (vim_mode == normal || vim_mode == helix_normal)", "bindings": {
      "space f": "editor::Format", "space space": "file_finder::Toggle", "space e": "workspace::ToggleLeftDock",
      "space q": "pane::CloseActiveItem", "space h": "workspace::ActivateNextPane", "space x": "no_such::Action",
      "ctrl-t": "editor::MoveLineDown", "] d": "editor::GoToDiagnostic", "[ d": "editor::GoToPreviousDiagnostic",
      "] y": "editor::MoveLineDown" } } ]
K
start '{ "helix_mode": true }' 24
hunks; keys g g
keys ']' y; expect '1 line 2' 'an own key after ] works'
keys u g g; expect '1 line 1' 'and leaves nothing waiting'
keys C-t; expect '1 line 2' 'a key from the Zed keymap works'; keys u
keys Space Space; expect '2 files' 'also after space'; keys Escape
keys Space f; expect '2 files' 'space f stays the file finder'; keys Escape
keys Space e; expect 'errors and warnings' 'space e stays the error list'; keys Escape
keys Space; expect 'close the file' 'hints include the Zed keymap'
without 'dock' 'but nothing that does not exist here'
keys q; expect 'Find a file' 'space q closes the file'
echo '[ { broken' >"$work/config/zed/keymap.json"
start '{ "helix_mode": true }' 24
expect 'Zed keymap ignored' 'a broken keymap is reported'
echo 'all good'
