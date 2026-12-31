#!/usr/bin/env bash
# Symlinks that lead to another file than before, also out of the project.
set -euo pipefail
source "$(dirname "$0")/smoke-lib.sh"
export XDG_CONFIG_HOME="$work/config" XDG_DATA_HOME="$work/data" XDG_STATE_HOME="$work/state"
project=$work/project outside=$work/outside
mkdir -p "$work/config/zed" "$project" "$outside"
echo '{ "helix_mode": true, "enable_language_server": false }' >"$work/config/zed/settings.json"
git init -q "$project"
command_() { keys ':'; type_ "$1"; keys Enter; }
start() {
  stop
  tmux_ -f /dev/null new-session -d -x 90 -y 24 -c "$project" "$binary $1 2>'$work/err'; cat '$work/err'; echo QUIT; sleep 60"
}
kept() { eventually "grep -q '$1' '$work'/state/paned/*.json" "$2"; }
fresh() { # fresh <folder of the files>
  stop; rm -rf "$work/state"; echo other >"$1/other.txt"; echo one >"$1/real.txt"
  touch -d @0 "$1/other.txt" "$1/real.txt"
  ln -sfn "$1/real.txt" "$project/link.txt"
}
pick() { keys Space f; type_ 'link.txt'; expect '> link.txt' 'lists the symlink'; keys Enter; expect 'link.txt' 'opens it'; }
has() { [[ $(cat "$1") == "$2" ]] || fail "$3"; echo "ok: $3"; }
old_session() {
  local written; written=$(stat -c %.9Y "$project/real.txt"); mkdir -p "$work/state/paned"
  echo "{\"files\":[{\"path\":\"$project/link.txt\",\"row\":0,\"column\":0,\"unsaved\":{\"text\":\"draft one\\n\",\"written\":[${written%.*},$((10#${written#*.}))]}}],\"comments\":[]}" \
    >"$work/state/paned/$(tr / % <<<"$project").json"
}

fresh "$project"; old_session
start ''; expect 'link.txt may lead to another file now' 'an old session cannot tell where a symlink led'
pick; expect 'draft one' 'opening it brings the edit back'; command_ w; expect 'changed on disk' 'saving asks first'
command_ 'w!'; expect ' saved' 'and saves'; has "$project/real.txt" 'draft one' 'to its file'; command_ 'q!'; expect QUIT 'quits'
fresh "$project"; old_session; ln -sfn other.txt "$project/link.txt"
start other.txt; expect '1 other' 'but not for the file that it leads to since'
command_ w; expect ' saved' 'saves'; command_ q; expect QUIT 'quits'; has "$project/other.txt" other 'which keeps its text'
start ''; expect 'link.txt may lead to another file now' 'and says so'
pick; expect 'draft one' 'opening the symlink brings the edit back'
command_ w; expect 'changed on disk' 'saving asks first'; has "$project/other.txt" other 'and leaves the file alone'
sleep 1; start ''; expect 'draft one' 'also after closing the terminal'
command_ w; expect 'changed on disk' 'it still asks'
command_ 'w!'; expect ' saved' 'then saves'; has "$project/other.txt" 'draft one' 'when told to'
command_ q; expect QUIT 'quits'

fresh "$outside"; start ''; expect 'Find a file' 'starts'; pick; expect '1 one' 'a file outside of the project'
keys i; type_ 'draft '; keys Escape; kept 'draft one' 'an edit is kept'
ln -sfn "$outside/other.txt" "$project/link.txt"
for command in w wa wq; do command_ "$command"; expect 'leads to another file now' ":$command refuses"; keys Escape; done
has "$outside/other.txt" other 'the new file is untouched'
command_ 'w!'; expect ' saved' 'saves when told to'; has "$outside/other.txt" 'draft one' 'to the new file'; has "$outside/real.txt" one 'and not the old one'
keys i; type_ 'more '; keys Escape; kept 'more ' 'the next edit is kept'
start ''; expect 'more ' 'for the new file'; command_ w; expect ' saved' 'which can be saved'; has "$outside/real.txt" one 'the old one is untouched'
command_ q; expect QUIT 'quits'

fresh "$outside"; start ''; expect 'Find a file' 'starts'; pick; expect '1 one' 'opens'
keys Space m; type_ 'look here'; keys Enter; expect 'one  💬 look here' 'comments through a symlink out of the project'
command_ bc; expect 'Find a file' 'closes it'
command_ "e $outside/real.txt"; expect 'one  💬 look here' 'the comment shows on the real file'
keys Space m; type_ ' too'; keys Enter; expect '💬 look here too' 'and can be changed there'
command_ q; expect QUIT 'quits'
start ''; expect 'Find a file' 'starts again'; command_ "e $outside/real.txt"; expect '💬 look here too' 'also after a restart'
command_ q; expect QUIT 'quits'
echo 'all good'
