#!/usr/bin/env bash
set -euo pipefail
source "$(dirname "$0")/smoke-lib.sh"
export XDG_CONFIG_HOME="$work/config" XDG_DATA_HOME="$work/data" XDG_STATE_HOME="$work/state"
command_() { keys ':'; type_ "$1"; keys Enter; }
start() {
  stop; rm -rf "$work/state"
  tmux_ -f /dev/null new-session -d -x 80 -y 24 -c "$work/project" "$binary $* 2>'$work/err'; cat '$work/err'; echo QUIT; sleep 60"
}
open() { keys Space f; expect 'files' 'the file list'; type_ "$1"; sleep 0.4; keys Enter; expect "$1 | 1:1" "opens $1"; }
mkdir -p "$work/config/zed" "$work/project"; git init -q "$work/project"
echo '{ "helix_mode": true, "enable_language_server": false }' >"$work/config/zed/settings.json"
printf 'one\ntwo\nthree\n' >"$work/project/a.txt"; printf 'other\n' >"$work/project/b.txt"; commit_all "$work/project"
sed -i 's/two/TWO/' "$work/project/a.txt"

# Whatever still refers to the file must not keep the edits.
for reason in change comment; do
  start b.txt; expect 'b.txt | 1:1' 'opens b.txt'; open a.txt
  keys i; type_ 'junk '; keys Escape; expect '1 junk one' 'edits it'
  case $reason in
    change) keys g g ']' g; expect 'two' 'with its change open';;
    comment) keys Space m; type_ 'a note'; keys Enter; expect '💬 1' 'with a comment';;
  esac
  command_ 'bc!'; expect 'b.txt | 1:1' 'closes it'
  keys Space f; expect 'files' 'the file list'; type_ a.txt; sleep 0.4; keys Enter
  expect 'NORMAL | a.txt' "opens it again after $reason"
  without 'junk' "without the edits after $reason"
  keys u; without 'junk' 'which undo does not bring back'
done

start; expect 'Find a file' 'starts without a file'; open a.txt
keys C-o; expect 'no earlier position' 'there is nothing before the first file'
expect '1 one' 'which stays on screen'

start; expect 'Find a file' 'starts without a file'; keys i; type_ 'typed'; keys Escape
command_ wa; expect 'no file to save to' ':wa does not claim to save text without a file'
open a.txt; keys i; type_ 'new '; keys Escape
command_ wa; expect 'saved all but [no file]' 'nor when it saves others'
[[ $(head -1 "$work/project/a.txt") == 'new one' ]] || fail 'which are saved'; echo 'ok: which are saved'
command_ wqa; expect 'no file to save to' 'and :wqa does not quit'
command_ 'q!'; expect QUIT 'quits'
echo 'all good'
