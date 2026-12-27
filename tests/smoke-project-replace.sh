#!/usr/bin/env bash
set -euo pipefail
source "$(dirname "$0")/smoke-lib.sh"
export XDG_CONFIG_HOME="$work/config" XDG_DATA_HOME="$work/data" XDG_STATE_HOME="$work/state"
project=$work/project
mkdir -p "$work/config/zed" "$project/src"
settings() { echo "{ $1 \"enable_language_server\": false }" >"$work/config/zed/settings.json"; }
start() {
  stop
  tmux_ -f /dev/null new-session -d -x 80 -y 30 -c "$project" "$binary $1 2>'$work/err'; cat '$work/err'; echo QUIT; sleep 60"
}
git init -q "$project"
seq -f 'line %g' 40 >"$project/src/a.txt"; sed -i '10s/.*/let needle = 1;/; 30s/.*/a needle and a needle/' "$project/src/a.txt"
printf 'one\nneed\nneedle too\n' >"$project/src/b.txt"
seq -f 'many %g' 1500 >"$project/src/many.txt"
printf 'same\nsecond\n' >"$project/src/same.txt"
commit_all "$project"

state() { md5sum "$project"/src/*.txt; }
before=$(state)
settings '"helix_mode": true,'; start src/same.txt; expect 'same.txt | 1:1' 'opens'; sleep 1
keys Space /; type_ 'needle'; keys Enter; expect 'match 1 of 4' 'finds'
keys ':'; type_ '%s//thread/g'; keys Enter; expect '4 replaced on 3 lines in 2 files' 'replaces what was found in every file'
expect 'let thread = 1;' 'in the first'; expect 'a thread and a thread' 'more than once on a line'; expect 'thread too' 'and in the next'
[[ $(state) == "$before" ]] || fail 'nothing is saved yet'; echo 'ok: nothing is saved yet'
keys u; expect 'let needle = 1;' 'one undo takes it back'; expect 'needle too' 'in every file'
keys ':' w Enter; expect 'saved' 'saves'; [[ $(state) == "$before" ]] || fail 'which leaves the files as they were'; echo 'ok: which leaves the files as they were'
keys ':'; type_ '%s/needle/pin/'; keys Enter; expect '3 replaced on 3 lines in 2 files' 'without g only the first on each line'
expect 'a pin and a needle' 'so the second stays'; expect ' a.txt [+]  b.txt [+]' 'each file has a tab'; keys ':' w Enter; expect 'saved' 'saves again'
without ' b.txt ' 'which closes the tabs nobody looked at'
keys u; expect 'a needle and a needle' 'undo still works'; expect ' b.txt [+]' 'and is an edit again'; keys U; expect 'a pin and a needle' 'redone'
[[ $(sed -n 30p "$project/src/a.txt") == 'a pin and a needle' && $(sed -n 3p "$project/src/b.txt") == 'pin too' ]] || fail 'both files are written'; echo 'ok: both files are written'
[[ $(grep -c . "$project/src/a.txt") == 40 ]] || fail 'the hidden lines are still there'; echo 'ok: the hidden lines are still there'
keys g g ':'; type_ 's/line/LINE/'; keys Enter; expect '1 replaced on 1 line in 1 file' ':s only replaces on the selected line'
keys ':' w Enter; expect 'saved' 'saves'
keys ':'; type_ '%s/pin/bolt/'; keys Enter; expect ' a.txt [+]  b.txt [+]' 'more edits'
keys L; expect 'NORMAL | src/a.txt [+]' 'looks at one of the files'; keys H; expect 'NORMAL | [search results]' 'and returns'
keys ':' w Enter; expect 'saved' 'saves'; without ' b.txt ' 'the other tab closes'; expect '[search results]  a.txt' 'the one looked at stays'
keys Space /; type_ 'many'; expect 'of 1002+' 'stops early while typing'; keys Enter; expect 'match 1 of 1500' 'enter finds the rest'
seq -f 'crowd %g' 10500 >"$project/src/crowd.txt"; sleep 1
keys Space /; type_ 'crowd'; keys Enter; expect 'of 10002+' 'finds too many'; keys ':'; type_ '%s//few/'; keys Enter
expect 'search again for the rest' 'says that some are left'
keys ':' q '!' Enter; expect QUIT 'quits'
grep -q few "$project/src/crowd.txt" && fail 'and drops it'; echo 'ok: and drops it'

for file in $(seq 150); do echo "needle $file" >"$project/src/more$file.txt"; done
rm -rf "$work/state"; start src/same.txt; expect 'same.txt | 1:1' 'opens a project with many files'; sleep 1
keys Space /; type_ 'needle'; keys Enter; expect 'of 151' 'finds in all'
keys ':'; type_ '%s//pin/g'; keys Enter; expect 'in 151 files' 'replaces in all' 50; keys ':' w Enter; expect 'saved' 'and saves all' 100
without ' more1.txt ' 'without leaving their tabs'
[[ $(cat "$project"/src/*.txt | grep -c needle) == 0 ]] || fail 'none is left'; echo 'ok: none is left'
echo 'all good'
