#!/usr/bin/env bash
# One unsaved file that several pages show, and saving when only some files can be written.
set -euo pipefail
source "$(dirname "$0")/smoke-lib.sh"
export XDG_CONFIG_HOME="$work/config" XDG_DATA_HOME="$work/data" XDG_STATE_HOME="$work/state"
project=$work/project
mkdir -p "$work/config/zed" "$project/locked"
trap 'tmux_ kill-server 2>/dev/null || true; chmod -R u+w "$work"; rm -rf "$work"' EXIT
echo '{ "helix_mode": true, "enable_language_server": false }' >"$work/config/zed/settings.json"
command_() { keys ':'; type_ "$1"; keys Enter; }
start() {
  stop; rm -rf "$work/state"
  tmux_ -f /dev/null new-session -d -x 90 -y 30 -c "$project" "$binary $1 2>'$work/err'; cat '$work/err'; echo QUIT; sleep 60"
}
git init -q "$project"
seq -f 'line %g' 20 >"$project/a.txt"; echo same >"$project/same.txt"; echo shut >"$project/locked/b.txt"
commit_all "$project"
sed -i '5s/.*/needle five/' "$project/a.txt"

start same.txt; expect 'NORMAL | same.txt' 'opens'; sleep 1
keys Space G; expect '[all changes] | a.txt' 'one page shows the file'
keys ']' g i; type_ 'edited '; keys Escape; expect 'edited needle five' 'which is edited there'
keys Space /; type_ 'needle'; keys Enter; expect '[search results] | a.txt [+]' 'another page shows it too'
expect 'edited needle five' 'with the edit'; expect '| 1 unsaved file' 'which is one unsaved file'
command_ bc; expect '[all changes] | a.txt [+]' 'closing one page leaves the other'
expect '| 1 unsaved file' 'which still keeps the file hidden'; [[ $(screen | head -1) != *' a.txt'* ]] || fail 'without a tab'; echo 'ok: without a tab'
command_ bc; expect ' a.txt [+]' 'closing the last page gives the unsaved file a tab'
command_ q; expect 'unsaved changes in a.txt' 'and quitting still warns'
command_ wa; expect ' saved' 'saves it'; [[ $(sed -n 5p "$project/a.txt") == 'edited needle five' ]] || fail 'to the file'; echo 'ok: to the file'
command_ q; expect QUIT 'quits'

start locked/b.txt; expect 'locked/b.txt | 1:1' 'opens a file'; keys i; type_ 'lost? '; keys Escape
command_ 'e a.txt'; expect 'a.txt | 1:1' 'and another'; keys i; type_ 'kept '; keys Escape
chmod 400 "$project/locked/b.txt"; chmod 500 "$project/locked"
command_ wqa; expect 'save failed' ':wqa says that a file could not be written'
[[ $(head -1 "$project/a.txt") == 'kept line 1' ]] || fail 'the other one is saved'; echo 'ok: the other one is saved'
keys Escape; without QUIT 'without quitting'; keys H; expect 'locked/b.txt [+]' 'so that nothing is lost'
chmod -R u+w "$project/locked"
command_ wqa; expect QUIT 'quits once everything can be saved'
[[ $(cat "$project/locked/b.txt") == 'lost? shut' ]] || fail 'with the edit in the file'; echo 'ok: with the edit in the file'
echo 'all good'
