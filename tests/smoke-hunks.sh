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

start '{ "helix_mode": true, "enable_language_server": false }' 40
expect '▎   5 five' 'git diff marks load'
for row in 5 15 20 24; do keys ']' g; expect "a.txt | $row:1" "] g goes to the change on line $row"; done
for row in 20 15 5; do keys '[' g; expect "a.txt | $row:1" "[ g goes back to line $row"; done

keys g g Escape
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
echo 'all good'
