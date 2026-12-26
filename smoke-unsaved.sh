#!/usr/bin/env bash
# Unsaved edits survive a closed pane or a crash.
set -euo pipefail
source "$(dirname "$0")/smoke-lib.sh"
export XDG_CONFIG_HOME="$work/config" XDG_DATA_HOME="$work/data" XDG_STATE_HOME="$work/state"
command_() { keys ':'; type_ "$1"; keys Enter; }
start() { # start <argument...>
  stop
  tmux_ -f /dev/null new-session -d -x 80 -y 24 -c "$work/project" "$binary $* 2>'$work/err'; cat '$work/err'; echo QUIT; sleep 60"
}
mkdir -p "$work/config/zed" "$work/project"; git init -q "$work/project"
echo '{ "helix_mode": true }' >"$work/config/zed/settings.json"
saved() { cat "$work"/state/zedlib/*project.json; }
file=$work/project/draft.txt; printf 'one\ntwo\n' >"$file"; printf 'other\n' >"$work/project/second.txt"
kept() { for _ in $(seq 50); do [[ $(saved) == *"$1"* ]] && { echo "ok: $2"; return; }; sleep 0.1; done; fail "$2"; }
gone() { for _ in $(seq 50); do [[ $(saved) != *"$1"* ]] && { echo "ok: $2"; return; }; sleep 0.1; done; fail "$2"; }
crash() { pkill -KILL -P "$(tmux_ display -p '#{pane_pid}')" -x zedlib; expect QUIT "$1"; }
start draft.txt
expect 'draft.txt | 1:1' 'opens a file to edit'
keys j i; type_ 'typed '; keys Escape; expect '2 typed two' 'types without saving'; expect 'draft.txt [+] | 2:7' 'which moves the cursor'
kept 'typed two' 'unsaved text is kept'
[[ $(cat "$file") == $'one\ntwo' ]] || fail 'but not in the file'; echo 'ok: but not in the file'
start draft.txt
expect '2 typed two' 'a closed pane loses nothing'
expect 'unsaved edits are back in draft.txt' 'and says so'
keys Escape; expect 'draft.txt [+] | 2:7' 'still unsaved, with the cursor in place'
keys u; expect '    2 two' 'undo goes back to the file'
keys U; expect '2 typed two' 'and redo to the edits'
sleep 0.8; crash 'crashes'
start second.txt
expect 'second.txt | 1:1' 'another file opens on its own'
keys i; type_ 'more '; keys Escape; kept 'more other' 'and is kept as well'
[[ $(saved) == *'typed two'* ]] || fail 'next to the first'; echo 'ok: next to the first'
crash 'crashes again'
start
keys Escape; expect 'draft.txt [+]' 'both come back'; expect 'second.txt [+]' 'without naming a file'
command_ wa; expect 'saved' 'saves them'
[[ $(cat "$file") == $'one\ntyped two' ]] || fail 'to the files'; echo 'ok: to the files'
gone 'typed two' 'and keeps no copy'
command_ q; expect QUIT 'quits'

start draft.txt; expect 'draft.txt | 2:' 'opens it again'
without '[+]' 'without unsaved edits'
keys g g i; type_ 'mine '; keys Escape; kept 'mine one' 'edits it'; crash 'crashes'
sleep 0.1; printf 'theirs\n' >"$file"
start draft.txt
expect 'which changed on disk since' 'warns if the file has changed'
expect '1 mine one' 'and shows the edits'
command_ w; expect 'changed on disk (:w! overwrites)' 'which do not overwrite the change'
[[ $(cat "$file") == theirs ]] || fail 'by accident'; echo 'ok: by accident'
keys u; expect '1 theirs' 'undo shows the change'
keys U; expect '1 mine one' 'and redo the edits'
command_ 'q!'; expect QUIT 'quits without saving'
[[ $(saved) != *'mine one'* ]] || fail 'which discards them'; echo 'ok: which discards them'
start draft.txt; expect '1 theirs' 'for good'
keys g g i; type_ 'last '; keys Escape; kept 'last theirs' 'edits once more'; crash 'crashes'; rm "$file"
start
expect '1 last theirs' 'edits to a deleted file come back too'
[[ ! -e $file ]] || fail 'without creating it'; echo 'ok: without creating it'
command_ 'bc!'; gone 'last theirs' 'closing the buffer discards them'
command_ 'q!'; expect QUIT 'quits'
echo 'all good'
