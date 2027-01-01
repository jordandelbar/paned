#!/usr/bin/env bash
set -euo pipefail
source "$(dirname "$0")/smoke-lib.sh"
export XDG_CONFIG_HOME="$work/config" XDG_DATA_HOME="$work/data" XDG_STATE_HOME="$work/state"
project=$work/project
mkdir -p "$work/config/zed" "$project/src"
git() { command git -C "$project" -c user.name=t -c user.email=t@t "$@"; }
settings() { echo "{ \"$1\": true, \"enable_language_server\": false }" >"$work/config/zed/settings.json"; }
start() {
  stop
  tmux_ -f /dev/null new-session -d -x 80 -y "${2:-40}" -c "$project" "$binary $1 2>'$work/err'; cat '$work/err'; echo QUIT; sleep 60"
}
settings helix_mode
git init -q
seq -f 'auth %g' 2000 >"$project/src/auth.rs"
printf 'fn gone() {}\n' >"$project/src/gone.rs"
printf 'same\n' >"$project/src/same.rs"
git add . && git commit -qm one
printf 'late\n' >"$project/src/zlate.rs"

written() { cat "$project/$1"; }
start src/same.rs; expect 'same.rs | 1:1' 'opens to edit'; sleep 1
sed -i '5s/.*/changed five/; 1500s/.*/changed far/' "$project/src/auth.rs"; sleep 1.5
keys Space G; expect '[all changes] | src/auth.rs' 'the page again'
keys ']' g i; type_ 'here '; keys Escape; expect 'here changed five' 'typing works on the page'
expect 'src/auth.rs [+] | 5:' 'and marks the file as unsaved'; expect '| 1 unsaved file' 'and counts it'; [[ $(screen | head -1) != *auth* ]] || fail 'without a tab'; echo 'ok: without a tab'
[[ $(written src/auth.rs) != *here* ]] || fail 'not on disk yet'; echo 'ok: not on disk yet'
expect 'auth 5' 'the old line stays'
keys ':' q Enter; expect 'unsaved changes in src/auth.rs' 'quitting warns'
eventually "grep -q 'here changed five' '$work'/state/paned/*.json" 'a crash would not lose it'
keys Escape g e k; expect 'src/' 'moves to the last file'
sleep 0.4 # Zed undoes edits less than 0.3 seconds apart as one.
expect 'zlate.rs | 1:' 'which is another one'; keys I; type_ 'two '; keys Escape; expect 'two late' 'edits that too'
keys ':' w Enter; expect ' saved' 'one :w'
[[ $(written src/auth.rs) == *'here changed five'* && $(written src/zlate.rs) == 'two late' ]] || fail 'saves both files'; echo 'ok: saves both files'
without '[+]' 'nothing is left unsaved'
[[ $(written src/auth.rs | wc -l) == 2000 ]] || fail 'all of the file is there'; echo 'ok: all of the file is there'
keys u; expect 'late' 'undo works'; expect 'zlate.rs [+]' 'and is an edit again'; expect 'unsaved file' 'that is counted'
keys Enter; expect 'NORMAL | src/zlate.rs [+]' 'its own tab has the same text'
keys ':'; type_ 'bc!'; keys Enter; expect 'NORMAL | [all changes]' 'discarding it there goes back to the page'
expect 'two late' 'is seen on the page'; without 'zlate.rs [+]' 'and is not unsaved'
keys g g ']' g; keys O; type_ 'brand new line'; keys Escape; expect 'brand new line' 'adds a line'
keys ':' w q Enter; expect QUIT ':wq saves the page and quits'
[[ $(written src/auth.rs) == *$'auth 4\nbrand new line\nhere changed five'* ]] || fail 'the line is in the file'; echo 'ok: the line is in the file'
echo 'all good'
