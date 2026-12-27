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

settings '"vim_mode": true,'; start .; expect 'Find a file' 'opens a project in vim mode'; sleep 1
keys Space /; type_ 'needle'; expect ' src/a.txt ───' 'finds'; keys Escape; expect 'Find a file' 'escape returns to the welcome screen'
keys Space /; type_ 'needle'; keys Enter; expect 'src/a.txt | 10:5 | match 1 of 4' 'enter keeps the page'; without '[no file]' 'without an empty tab'
keys j j; expect 'src/a.txt | 12:5' 'j moves'; keys Enter; expect 'NORMAL | src/a.txt | 12:5' 'enter opens the file'
keys ':' q Enter; expect QUIT 'quits vim mode'
echo 'all good'
