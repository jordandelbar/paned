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

fresh() { stop; rm -rf "$work/state"; printf 'one\ntwo\n' >"$project/real.txt"; echo other >"$project/other.txt"; ln -sfn real.txt "$project/link.txt"; }
open_link() { start ''; expect 'Find a file' 'starts'; keys Space f; type_ 'link.txt'; expect '> link.txt' 'lists the symlink'; keys Enter; expect 'NORMAL | link.txt' 'opens it'; }
fresh; commit_all "$project"; echo three >>"$project/real.txt"
open_link; keys i; type_ 'draft '; keys Escape; kept 'draft one' 'an edit through a symlink is kept'
keys Space G; expect '[all changes]' 'all changes open'; expect 'draft one' 'with that edit'
keys Enter; expect 'NORMAL | link.txt' 'and lead to the tab that has it'; sleep 1
start ''; expect 'draft one' 'the edit survives closing the terminal'
command_ 'q!'; expect QUIT 'quits'

fresh; open_link; keys i; type_ 'draft '; keys Escape; kept 'draft one' 'an edit is kept'; stop
ln -sfn other.txt "$project/link.txt"
start other.txt; expect '1 other' 'a file that the symlink leads to since does not get it'
command_ w; expect ' saved' 'saves'; command_ q; expect QUIT 'quits'
[[ $(cat "$project/other.txt") == other ]] || fail 'and keeps its text'; echo 'ok: and keeps its text'
start ''; expect 'unsaved edits are back in real.txt' 'the edit comes back in the file it was made to'
command_ 'e real.txt'; expect '1 draft one' 'and is still there'
command_ 'q!'; expect QUIT 'quits'

fresh; start real.txt; expect '1 one' 'opens a file'; keys i; type_ 'draft '; keys Escape; kept 'draft one' 'an edit is kept'; stop
ln -sfn other.txt "$project/real.txt"
start other.txt; expect '1 other' 'a symlink in its place does not pass it on'; command_ q; expect QUIT 'quits'
start ''; expect 'real.txt may lead to another file now' 'which is said'; command_ q; expect QUIT 'quits'
kept 'draft one' 'and the edit is kept'
rm "$project/real.txt"; printf 'one\ntwo\n' >"$project/real.txt"
start ''; expect 'unsaved edits are back in real.txt' 'until the file is back'; command_ 'q!'; expect QUIT 'quits'

fresh; open_link; keys Space m; type_ 'look here'; keys Enter; expect 'one  💬 look here' 'comments through a symlink'
command_ bc; expect 'Find a file' 'closes it'
command_ 'e real.txt'; expect 'one  💬 look here' 'the comment shows on the real file'
keys Space m; type_ ' too'; keys Enter; expect '💬 look here too' 'and can be changed there'
command_ q; expect QUIT 'quits'

fresh; ln -s real.txt "$project/a-link.txt"
start ''; expect 'Find a file' 'starts'; sleep 1
keys Space G; expect 'no changed lines' 'a new symlink has no changes to show'
echo three >>"$project/real.txt"
keys Space /; type_ 'three'; expect 'search results' 'a search finds the file'; keys Enter; sleep 0.5
keys i; type_ 'draft '; keys Escape; kept 'draft three' 'an edit in the results is kept'
keys Space G; expect '[all changes]' 'all changes open'; expect 'draft three' 'with that edit'
keys Enter; sleep 1; start ''; expect 'draft three' 'which survives closing the terminal'
command_ 'q!'; expect QUIT 'quits'
echo 'all good'
