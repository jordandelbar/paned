#!/usr/bin/env bash
set -euo pipefail
source "$(dirname "$0")/smoke-lib.sh"
export XDG_CONFIG_HOME="$work/config" XDG_DATA_HOME="$work/data" XDG_STATE_HOME="$work/state"
start() { # start <settings> <rows>
  stop; rm -rf "$work/state"
  echo "$1" >"$work/config/zed/settings.json"
  tmux_ -f /dev/null new-session -d -x 80 -y "$2" -c "$work/project" "$binary a.txt 2>'$work/err'; cat '$work/err'; echo QUIT; sleep 60"
  expect 'NORMAL |' 'starts'
}
mkdir -p "$work/config/zed" "$work/project"
git init -q "$work/project"
seq -f 'line %g' 30 >"$work/project/a.txt"; echo other >"$work/project/b.txt"
commit_all "$work/project"
sed -i 's/^line 5$/five/; s/^line 15$/fifteen/; /^line 20$/d; s/^line 25$/twentyfive/' "$work/project/a.txt"

cat >"$work/config/zed/keymap.json" <<'K'
[ // Comments are fine.
  { "context": "Editor && (vim_mode == normal || vim_mode == helix_normal)", "bindings": {
      "space f": "editor::Format", "space space": "file_finder::Toggle", "space e": "workspace::ToggleLeftDock",
      "space q": "pane::CloseActiveItem", "space h": "workspace::ActivateNextPane", "space x": "no_such::Action",
      "ctrl-t": "editor::MoveLineDown", "] d": "editor::GoToDiagnostic", "[ d": "editor::GoToPreviousDiagnostic",
      "] y": "editor::MoveLineDown" } } ]
K
start '{ "helix_mode": true, "enable_language_server": false }' 24
expect '▎   5 five' 'git diff marks load'
for row in 5 15 20 24; do keys ']' g; expect "a.txt | $row:1" "] g goes to the change on line $row"; done
for row in 20 15 5; do keys '[' g; expect "a.txt | $row:1" "[ g goes back to line $row"; done
keys g g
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
start '{ "helix_mode": true, "enable_language_server": false }' 24
expect 'Zed keymap ignored' 'a broken keymap is reported'
echo 'all good'
