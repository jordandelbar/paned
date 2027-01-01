#!/usr/bin/env bash
# Migrating legacy session filenames (before 0557a3c1) and handling malformed sessions.
set -euo pipefail
source "$(dirname "$0")/smoke-lib.sh"
export XDG_CONFIG_HOME="$work/config" XDG_DATA_HOME="$work/data" XDG_STATE_HOME="$work/state"
mkdir -p "$work/config/zed" "$work/a/b" "$work/a%b"
echo '{ "helix_mode": true, "enable_language_server": false }' >"$work/config/zed/settings.json"
command_() { keys ':'; type_ "$1"; keys Enter; }
start() { # start <project> <argument>
  stop
  tmux_ -f /dev/null new-session -d -x 90 -y 24 -c "$1" "$binary $2 2>'$work/err'; cat '$work/err'; echo QUIT; sleep 60"
}
for project in "$work/a/b" "$work/a%b"; do git init -q "$project"; echo text >"$project/note.txt"; done

# Until 0557a3c1 both projects had this one file.
shared="$work/state/paned/$(tr / % <<<"$work/a/b").json"
old() { # old <project> <text>
  echo "{\"path\":\"$1/note.txt\",\"row\":0,\"column\":0,\"unsaved\":{\"text\":\"$2\\n\",\"written\":null}}"
}
for order in 'a/b a%b' 'a%b a/b'; do
  stop; rm -rf "$work/state"; mkdir -p "$work/state/paned"
  echo "{\"files\":[$(old "$work/a%b" 'percent draft'),$(old "$work/a/b" 'slash draft')],\"active\":null,\"comments\":[]}" >"$shared"
  for project in $order; do
    start "$work/$project" note.txt; expect 'draft' "an old session comes back in $project"
    [[ $project == 'a/b' ]] && own=slash || own=percent
    # Not quit: both edits have to survive when the terminal is closed.
    expect "1 $own draft" 'with its own edit'; sleep 1
  done
done
stop; rm -rf "$work/state"; mkdir -p "$work/state/paned"
echo "{\"files\":[$(old "$work/a%b" 'percent draft')]}" >"$shared"
echo '{}' >"$work/state/paned/=$(sed 's/%/%25/g; s|/|%2F|g' <<<"$work/a%b").json"
start "$work/a%b" ''; expect 'percent draft' 'also next to a newer session'
command_ 'q!'; expect QUIT 'quits'
start "$work/a/b" ''; expect 'Find a file' 'and it is gone from the old one'; without 'percent' 'for good'

for order in 'a/b a%b' 'a%b a/b'; do
  stop; rm -rf "$work/state"; mkdir -p "$work/state/paned"
  echo "{\"files\":[$(old "$work/a%b" 'percent draft'),$(old "$work/a/b" 'slash draft')],\"comments\":[]}" >"$shared"
  for project in $order; do
    [[ $project == 'a/b' ]] && own=slash other=percent || own=percent other=slash
    start "$work/$project" ''; expect "1 $own draft" "an old session of all of $project has its edit"; without "$other" 'and no other'
    [[ $(screen) != *'a%b/'* && $(screen) != *'a/b/'* ]] || fail 'in one tab'; echo 'ok: in one tab'
    command_ 'q!'; expect QUIT 'discards it'
  done
done

percent="$work/state/paned/=$(sed 's/%/%25/g; s|/|%2F|g' <<<"$work/a%b").json"
both() { stop; rm -rf "$work/state"; mkdir -p "$work/state/paned"; echo "{\"files\":[$(old "$work/a%b" 'older draft')]}" >"$shared"; echo "$1" >"$percent"; }
slash_is_clean() {
  start "$work/a/b" ''; expect 'Find a file' 'the other project starts blank'; without 'older' 'without the edit'
  command_ 'e note.txt'; expect '1 text' 'opens its own file'; command_ 'q!'; expect QUIT 'and quits'
  grep -q 'older draft' "$shared" || fail 'the edit is kept'; echo 'ok: the edit is kept'
}
both "{\"files\":[$(old "$work/a%b" 'newer draft')]}"; slash_is_clean
start "$work/a%b" ''; expect 'newer draft' 'its own project has the newer edit'; command_ 'q!'; expect QUIT 'discards it'
start "$work/a%b" ''; expect 'older draft' 'and then the older one'; command_ 'q!'; expect QUIT 'quits'
both '{ malformed'; slash_is_clean; rm "$percent"
start "$work/a%b" ''; expect 'older draft' 'the edit is back once the session can be read'; command_ 'q!'; expect QUIT 'quits'
[[ $(cat "$work/a%b/note.txt") == text ]] || fail 'the file is untouched'; echo 'ok: the file is untouched'
echo 'all good'
