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

start src/same.rs; expect 'same.rs | 1:1' 'opens'
keys Space G; expect 'no changes since the last commit' 'says when there is nothing to show'

sed -i '5s/.*/changed five/; 1500s/.*/changed far/' "$project/src/auth.rs"
rm "$project/src/gone.rs"
printf 'const TTL: u64 = 3600;\n' >"$project/src/session.rs"
start src/same.rs; expect 'same.rs | 1:1' 'opens again'; sleep 1
keys Space G; expect ' src/auth.rs ───' 'a heading for each file'
expect ' src/gone.rs ───' 'also for a deleted one'; expect ' src/session.rs ───' 'and a new one'
expect '    5 changed five' 'lines have the number from their file'; expect '1500 changed far' 'however long it is'
expect 'auth 5' 'old lines are there too'; expect 'fn gone() {}' 'and those of a deleted file'
expect '⋯' 'a gap between parts of a file'; without 'auth 700' 'unchanged parts are left out'
expect '[all changes] | src/auth.rs | ' 'the bottom bar names the file under the cursor'
expect ' same.rs  [all changes]' 'it has a tab'
keys ']' g; expect 'src/auth.rs | 5:' 'goes to a change'
keys ']' g; expect 'src/auth.rs | 1500:' 'and the next one'
keys ']' g ']' g; expect 'src/session.rs | 1:' 'and into other files'
keys '[' g '[' g; expect 'src/auth.rs | 1500:' 'and back'
mouse 0 20 2 M; mouse 0 20 2 m; expect 'src/auth.rs | 1500:' 'a click on a heading does nothing'
mouse 0 10 5 M; mouse 0 10 5 m; expect 'src/auth.rs | 5:' 'one on a line goes there'
keys g O; for _ in $(seq 50); do [[ -n $(git diff --cached --name-only) ]] && break; sleep 0.1; done
[[ $(git diff --cached --numstat) == $'1\t1\tsrc/auth.rs' ]] || fail 'g O stages the change'; echo 'ok: g O stages the change'
keys g O; for _ in $(seq 50); do [[ -z $(git diff --cached --name-only) ]] && break; sleep 0.1; done
[[ -z $(git diff --cached --name-only) ]] || fail 'and unstages it'; echo 'ok: and unstages it'
keys ']' g; expect 'src/auth.rs | 1500:' 'and moves on'
keys Enter; expect 'NORMAL | src/auth.rs | 1500:' 'enter opens the file on that line'
expect 'auth 1490' 'all of it'
keys C-o; expect '[all changes] | src/auth.rs | 1500:' 'ctrl-o returns to the page'
keys /; type_ 'changed'; keys Enter; expect 'src/auth.rs | 5:7 | match 1 of 2' '/ searches the page'
keys n; expect 'src/auth.rs | 1500:7 | match 2 of 2' 'and n goes on'; keys Escape
keys ':'; type_ '%s/auth 5$/x/'; keys Enter; expect 'not found: auth 5' 'replacing leaves removed lines alone'
keys ':'; type_ '2,3s/auth/x/'; keys Enter; expect 'line numbers need a single file' 'and wants no line numbers'
printf 'late\n' >"$project/src/zlate.rs"; git checkout -q src/auth.rs; sleep 1.5
keys Space G; expect ' src/zlate.rs ───' 'opening it again brings new changes'
without 'changed five' 'without the ones that are gone'
[[ $(screen | grep -c 'all changes\]') == 2 ]] || fail 'in the same tab'; echo 'ok: in the same tab'
keys ':' b c Enter; without '[all changes]' 'closes'
keys ':' q Enter; expect QUIT 'quits'

settings vim_mode; start src/session.rs 14; expect 'session.rs | 1:1' 'opens in vim mode'; sleep 1
keys Space G; expect '[all changes]' 'works there too'
keys g Space; expect 'NORMAL | src/gone.rs | 1:1' "and so does Zed's own key to open the file"
echo 'all good'
