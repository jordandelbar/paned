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

settings '"helix_mode": true,'; start src/same.txt; expect 'same.txt | 1:1' 'opens'; sleep 1
keys j Space /; expect 'search project:' 'asks what to search'
type_ 'need'; expect ' src/a.txt ───' 'results show while typing'; expect ' src/b.txt ───' 'from every file'
expect '   10 let needle = 1;' 'with their line numbers'; expect 'line 12' 'and the lines around them'
without 'line 20' 'but not all lines'; expect 'match 1 of 5' 'and how many there are'
type_ 'le t'; expect 'match 1 of 1' 'the next keys narrow them'; without 'src/a.txt ───' 'and files without a match go'
keys BSpace BSpace; expect ' src/a.txt ───' 'and come back'
type_ '('; expect 'needle(' 'a half typed pattern'; without 'bad pattern' 'is no error yet'; expect ' src/a.txt ───' 'and keeps the page'
keys BSpace; type_ 'zzz'; expect '0 matches' 'says when there are none'
keys Escape; expect 'NORMAL | src/same.txt | 2:1' 'escape goes back to where the cursor was'; without '[search results]' 'and closes the page'
keys Space /; type_ 'needle'; keys C-u; expect 'second' 'nothing typed shows the file again'
type_ 'needle'; keys Enter; expect '[search results] | src/a.txt | 10:10 | match 1 of 4' 'enter goes to the first match'
keys n; expect 'src/a.txt | 30:8 | match 2 of 4' 'n goes to the next'; keys n n; expect 'src/b.txt | 3:6 | match 4 of 4' 'also in the next file'
keys n; expect 'match 1 of 4' 'and wraps'; keys N; expect 'match 4 of 4' 'N goes back'
keys Space m; type_ 'why'; keys Enter; expect '💬 why' 'comments work here'
keys c; type_ 'thread'; keys Escape; expect 'src/b.txt [+]' 'so does editing'; expect 'thread too' 'which changes the text'
expect '| 3 matches' 'and the matches'
keys ':' w Enter; expect ' saved' ':w saves'; [[ $(sed -n 3p "$project/src/b.txt") == 'thread too' ]] || fail 'on disk'; echo 'ok: on disk'
keys /; type_ 'line 8'; expect '/line 8' '/ searches on the page'; keys Enter; expect 'src/a.txt | 8:6 | match 1 of 1' 'and finds'
keys '*'; keys g Space; expect 'NORMAL | src/a.txt | 8:6' 'g space opens the file on that line'
keys C-o; expect '[search results] | src/a.txt | 8:6' 'ctrl-o returns to the page'
keys Space /; type_ 'second'; keys Enter; expect '[search results] | src/same.txt | 2:6 | match 1 of 1' 'another search'
[[ $(screen | head -1 | grep -o 'search results' | wc -l) == 1 ]] || fail 'takes the place of the last one'; echo 'ok: takes the place of the last one'
keys Space /; type_ 'qqqq'; keys Enter; expect 'not found in the project: qqqq' 'finding nothing'; expect 'second' 'keeps the last page'
keys Space /; type_ '(('; keys Enter; expect 'bad pattern' 'explains a bad pattern'
keys Space /; type_ 'many'; keys Enter; expect 'match 1 of 1500' 'enter finds more than it shows while typing'
keys ':' b c Enter; without '[search results]' 'closes'
keys ':' q Enter; expect QUIT 'quits'
echo 'all good'
