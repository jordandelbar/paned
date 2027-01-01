#!/usr/bin/env bash
# One file has many paths: through symlinks, and through `..` after one.
set -euo pipefail
source "$(dirname "$0")/smoke-lib.sh"
# Polling only sees one edit per second to a file, so a quick second one is lost.
unset ZED_FILE_WATCHER_MODE
export XDG_CONFIG_HOME="$work/config" XDG_DATA_HOME="$work/data" XDG_STATE_HOME="$work/state"
project=$work/project
mkdir -p "$work/config/zed" "$project/nested/src"
echo '{ "helix_mode": true, "enable_language_server": false }' >"$work/config/zed/settings.json"
command_() { keys ':'; type_ "$1"; keys Enter; }
start() {
  stop
  tmux_ -f /dev/null new-session -d -x 90 -y 24 -c "$project" "$binary $1 2>'$work/err'; cat '$work/err'; echo QUIT; sleep 60"
}
git init -q "$project"
printf 'one\ntwo\n' >"$project/real.txt"; ln -s real.txt "$project/link.txt"
ln -s nested/src "$project/dir"
echo 'the wrong one' >"$project/example.txt"; echo 'the right one' >"$project/nested/example.txt"
commit_all "$project"
kept() { eventually "grep -q '$1' '$work'/state/paned/*.json" "$2"; }

start ''; expect 'Find a file' 'starts'
keys Space f; type_ 'link.txt'; expect '> link.txt' 'the picker lists a symlink'; keys Enter
expect 'NORMAL | link.txt | 1:1' 'and opens it under its own name'
keys i; type_ 'draft '; keys Escape; kept 'draft one' 'an edit is kept'
start real.txt; expect '1 draft one' 'and comes back under the real name'
expect 'unsaved edits are back in real.txt' 'which the message has'
command_ 'e link.txt'; expect 'draft one' 'the symlink opens that text too'
[[ $(screen | head -1) != *link.txt* ]] || fail 'in the same tab'; echo 'ok: in the same tab'
command_ 'q!'; expect QUIT 'quits'
start ''; expect 'NORMAL | real.txt' 'the last session comes back'; without 'link.txt' 'with the file in one tab'
command_ q; expect QUIT 'quits'

start dir/../example.txt; expect 'the right one' 'the command line follows a symlink before ..'
command_ 'bc'; expect 'Find a file' 'closed'
command_ 'e dir/../example.txt'; expect 'the right one' 'and :e goes to the same file'
command_ 'e dir/../new/deep.txt'; expect 'nested/new/deep.txt' 'also for a new file'
command_ q; expect QUIT 'quits'

rm -rf "$work/state"; start ''; expect 'Find a file' 'starts'; sleep 1
keys Space f; type_ 'link.txt'; expect '> link.txt' 'lists the symlink'; keys Enter; expect 'NORMAL | link.txt' 'opens it'
keys Space F; expect 'FOLLOWING' 'follows'; sleep 0.5
sed -i 's/two/agent was here/' "$project/real.txt"
expect 'agent was here' 'an edit to the real file shows'
expect 'FOLLOWING | link.txt | 2:1' 'in the tab of the symlink'
[[ $(screen | head -1) != *real.txt* ]] || fail 'without a second tab'; echo 'ok: without a second tab'
keys Escape o; type_ 'mine'; keys Escape Space F; expect 'FOLLOWING' 'follows with an unsaved edit'; sleep 0.5
sed -i 's/one/theirs/' "$project/real.txt"
expect 'link.txt has unsaved edits here, and changed on disk' 'which is never replaced'; expect 'mine' 'and stays on screen'
command_ 'q!'; expect QUIT 'quits'
echo 'all good'
