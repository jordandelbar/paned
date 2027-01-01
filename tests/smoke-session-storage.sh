#!/usr/bin/env bash
# Where sessions are kept, and what happens when they cannot be.
set -euo pipefail
source "$(dirname "$0")/smoke-lib.sh"
export XDG_CONFIG_HOME="$work/config" XDG_DATA_HOME="$work/data" XDG_STATE_HOME="$work/state"
mkdir -p "$work/config/zed" "$work/a/b" "$work/a%b"
trap 'tmux_ kill-server 2>/dev/null || true; chmod -R u+w "$work"; rm -rf "$work" "$work.home" "$work.runtime"' EXIT
echo '{ "helix_mode": true, "enable_language_server": false }' >"$work/config/zed/settings.json"
command_() { keys ':'; type_ "$1"; keys Enter; }
start() { # start <project> <argument>
  stop
  tmux_ -f /dev/null new-session -d -x 90 -y 24 -c "$1" "$binary $2 2>'$work/err'; cat '$work/err'; echo QUIT; sleep 60"
}
saved() { cat "$work"/state/paned/*.json; }
for project in "$work/a/b" "$work/a%b"; do git init -q "$project"; echo text >"$project/note.txt"; done

start "$work/a/b" note.txt; expect 'note.txt | 1:1' 'opens a project'
keys i; type_ 'draft '; keys Escape; eventually '[[ $(saved) == *"draft text"* ]]' 'keeps an unsaved edit'
start "$work/a%b" ''; expect 'Find a file' 'a project with a similar name has a session of its own'
command_ 'e note.txt'; expect '1 text' 'without that edit'
keys Space m; type_ 'here only'; keys Enter; expect '1 comment to send' 'which keeps its own comments'
command_ q; expect QUIT 'quits'
start "$work/a/b" ''; expect 'draft text' 'the first session is still there'; without 'here only' 'also on its own'
command_ 'q!'; expect QUIT 'quits'
start "$work/a%b" ''; expect 'here only' 'and so is the second'
command_ q; expect QUIT 'quits'

rm -rf "$work/state"; start "$work/a/b" note.txt; expect 'note.txt | 1:1' 'opens'
eventually '[[ -e $work/state/paned ]]' 'saves the session'; chmod 500 "$work/state/paned"
keys Space m; type_ 'not lost'; keys Enter; expect 'session not saved' 'says when it cannot be saved'
keys l h; expect 'note.txt | 1:1' 'once, not after every key'
chmod 700 "$work/state/paned"
command_ q; expect QUIT 'quits'
[[ $(saved) == *'not lost'* ]] || fail 'and saves it then'; echo 'ok: and saves it then'
echo 'all good'
