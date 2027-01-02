#!/usr/bin/env bash
set -euo pipefail
source "$(dirname "$0")/smoke-lib.sh"
export XDG_CONFIG_HOME="$work/config" XDG_DATA_HOME="$work/data" XDG_STATE_HOME="$work/state"
command_() { keys ':'; type_ "$1"; keys Enter; }
start() { # start <argument...>
  stop
  tmux_ -f /dev/null new-session -d -x 80 -y 24 -c "$work/project" "$binary $* 2>'$work/err'; cat '$work/err'; echo QUIT; sleep 60"
}
mkdir -p "$work/config/zed" "$work/project"; git init -q "$work/project"
echo '{ "helix_mode": true, "enable_language_server": false }' >"$work/config/zed/settings.json"
saved() { cat "$work"/state/paned/*project.json; }
file=$work/project/draft.txt; printf 'one\ntwo\n' >"$file"; printf 'other\n' >"$work/project/second.txt"
kept() { for _ in $(seq 50); do [[ $(saved) == *"$1"* ]] && { echo "ok: $2"; return; }; sleep 0.1; done; fail "$2"; }
gone() { for _ in $(seq 50); do [[ $(saved) != *"$1"* ]] && { echo "ok: $2"; return; }; sleep 0.1; done; fail "$2"; }
crash() { pkill -KILL -P "$(tmux_ display -p '#{pane_pid}')" -x paned; expect QUIT "$1"; }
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
command_ wa; expect ' saved' 'saves them'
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

# A file that cannot be opened keeps its edits, and that has to be said.
start second.txt; expect 'NORMAL | second.txt' 'opens a file'
keys g h i; type_ 'locked '; keys Escape; kept 'locked more other' 'its edit is kept'; stop
chmod 000 "$work/project/second.txt"
start ''; expect 'second.txt could not be opened, its unsaved edits are kept' 'says which edits are not back'
command_ q; expect QUIT 'quits'; kept 'locked more other' 'and they are still kept'
chmod 644 "$work/project/second.txt"
start ''; expect 'unsaved edits are back in second.txt' 'until it can be opened'
command_ 'q!'; expect QUIT 'quits'

# Files that open while a large project is still being scanned. How many get in each other's way depends
# on the number of cores, so this does not find every mistake on a small machine.
for i in $(seq 400); do mkdir -p "$work/project/$((i % 20))/$i"; : >"$work/project/$((i % 20))/$i/file"; done
many=
for i in $(seq 100); do
  echo text >"$work/project/many-$i.txt"
  many+="{\"path\":\"$work/project/many-$i.txt\",\"row\":0,\"column\":0,\"unsaved\":{\"text\":\"draft $i\\n\",\"written\":null}},"
done
store=$(echo "$work"/state/paned/*project.json)
for _ in 1 2 3 4 5; do
  stop
  echo "{\"files\":[${many%,}],\"active\":null,\"comments\":[],\"discussions\":[],\"others\":{\"files\":[],\"comments\":[]}}" >"$store"
  start ''; expect 'unsaved edits are back in' 'many files have unsaved edits'
  keys Space b; expect '100 results' 'and all of them are open again' 30
done
echo 'all good'
