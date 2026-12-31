#!/usr/bin/env bash
# Every name of the edit command, and patterns that a replace takes from the search before it.
set -euo pipefail
source "$(dirname "$0")/smoke-lib.sh"
export XDG_CONFIG_HOME="$work/config" XDG_DATA_HOME="$work/data" XDG_STATE_HOME="$work/state"
project=$work/project
mkdir -p "$work/config/zed" "$project/src"
echo '{ "helix_mode": true, "enable_language_server": false }' >"$work/config/zed/settings.json"
command_() { keys ':'; type_ "$1"; keys Enter; }
git init -q "$project"
printf 'word WORD Word word\n' >"$project/case.txt"; echo one >"$project/src/one.txt"; echo two >"$project/src/two.txt"
for file in $(seq 300); do echo "slow $file" >"$project/src/slow$file.md"; done
commit_all "$project"
tmux_ -f /dev/null new-session -d -x 90 -y 24 -c "$project" "$binary case.txt 2>'$work/err'; cat '$work/err'; echo QUIT; sleep 60"
expect 'NORMAL | case.txt' 'opens'; sleep 1

for name in e edit o open; do
  command_ "$name src/one.txt"; expect 'NORMAL | src/one.txt' ":$name opens a file"
  command_ "$name! src/two.txt"; expect 'NORMAL | src/two.txt' ":$name! too"
  keys i; type_ 'x'; keys Escape; expect 'two.txt [+]' 'edits it'
  command_ "$name"; expect 'unsaved changes' ":$name keeps unsaved changes"
  command_ "$name!"; expect 'reloaded' ":$name! drops them"; expect '1 two' 'and has the text from disk'
  for form in "$name" "$name!"; do
    keys ':'; type_ "$form src/on"; keys Tab; expect ":$form src/one.txt" "tab completes after :$form"; keys Escape
  done
done
command_ 'edits src/one.txt'; expect 'not a paned command: edits src/one.txt' 'other words are not taken for one'

replaced() { # replaced <search> <command> <line it leaves> <what it shows>
  keys /; type_ "$1"; keys Enter; command_ "$2"; expect "1 $3" "$4"; keys u; expect '1 word WORD Word word' 'undone'
}
command_ 'e case.txt'; expect 'NORMAL | case.txt' 'back to the first file'
replaced word '%s//x/g' 'x x x x' 'a search in small letters replaces any case'
replaced word '%s//x/gI' 'x WORD Word x' 'I replaces that case only'
replaced Word '%s//x/g' 'word WORD x word' 'a capital in the search replaces that case only'
replaced Word '%s//x/gi' 'x x x x' 'i replaces any case'
replaced nothing '%s/Word/x/gi' 'x x x x' 'also with a pattern of its own'

keys Space /; type_ 'slow'; sleep 0.1; keys Escape; expect 'NORMAL | case.txt' 'esc stops a project search on the way'
sleep 1; without 'search results' 'which leaves no page behind'; expect '| 0 matches' 'and brings the earlier search back'
keys Space /; type_ 'slow'; keys Enter; expect 'match 1 of 300' 'and the next one finds everything'
command_ q; expect QUIT 'quits'
echo 'all good'
