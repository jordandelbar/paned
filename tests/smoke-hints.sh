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

start '{ "helix_mode": true, "enable_language_server": false }' 24
# The keys show after 0.7 seconds, so a look that took longer says nothing.
for _ in $(seq 20); do
  before=${EPOCHREALTIME/[.,]/}; type_ ' '; sleep 0.2; early=$(screen)
  (( ${EPOCHREALTIME/[.,]/} - before > 650000 )) || break
  early='too late ╭'; keys Escape; sleep 0.5
done
[[ $early != *'╭'* ]] || fail 'nothing shows right away'; echo 'ok: nothing shows right away'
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
keys ']'; expect 'next change' '] has hints'; keys g; expect 'a.txt | 5:1' 'that work'
keys '['; expect 'previous change' '[ too'; keys Escape; without '╭' 'and close'
keys f; sleep 1; without '╭' 'none where any key will do'; keys Escape
keys i Space; sleep 1; without '╭' 'none while typing'; keys Escape u
tmux_ resize-window -x 40 -y 9; sleep 0.2; keys Space
expect '…' 'a small pane shows what fits'

start '{ "vim_mode": true, "enable_language_server": false }' 24
keys Space; expect 'find a file' 'vim has hints'
sleep 1.2; expect 'find a file' 'that stay'
keys b; expect 'results' 'and work'; keys Escape
echo 'all good'
