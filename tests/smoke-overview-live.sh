#!/usr/bin/env bash
set -euo pipefail
source "$(dirname "$0")/smoke-lib.sh"
export XDG_CONFIG_HOME="$work/config" XDG_DATA_HOME="$work/data" XDG_STATE_HOME="$work/state"
project=$work/project
mkdir -p "$work/config/zed" "$project"
echo '{ "helix_mode": true, "enable_language_server": false }' >"$work/config/zed/settings.json"
git() { command git -C "$project" -c user.name=t -c user.email=t@t -c commit.gpgsign=false "$@"; }
git init -q
for file in one two both same; do seq -f "$file %g" 60 >"$project/$file.txt"; done
git add .; git commit -qm base; git tag base
sed -i '5s/.*/first in one/' "$project/one.txt"; sed -i '3s/.*/first in both/' "$project/both.txt"
git commit -qam first; git tag first
sed -i '5s/.*/second in two/' "$project/two.txt"; sed -i '50s/.*/second in both/' "$project/both.txt"
git commit -qam second; git tag second
# As `jj edit` does it: the files are those of the commit, and git is on its parent.
edit() { # edit <commit> <parent>
  git reset -q "$2"
  for file in one two both; do git show "$1:$file.txt" >"$project/$file.txt"; done
}

edit second first
tmux_ -f /dev/null new-session -d -x 80 -y 40 -c "$project" "$binary same.txt 2>'$work/err'; cat '$work/err'; echo QUIT; sleep 60"
expect 'same.txt | 1:1' 'opens'; sleep 1
keys Space G; expect ' two.txt ───' 'shows the changes'; expect '50 second in both' 'in every file'
keys ']' g; expect 'both.txt | 50:1' 'goes to one'

edit first base
expect ' one.txt ───' 'another commit brings its files'; expect '3 first in both' 'and its changes'
without ' two.txt ───' 'instead of the others'; without 'both 50' 'also inside a file'
expect '[all changes] | both.txt | ' 'the cursor stays in its file'

keys g p; expect 'NORMAL | same.txt | 1:1' 'goes to another tab'
edit second first; sleep 1.5
expect 'NORMAL | same.txt | 1:1' 'which stays'
keys g n; expect ' two.txt ───' 'while the page follows'; without ' one.txt ───' 'just the same'

keys g e k; expect '[all changes] | two.txt | ' 'moves to a file'
keys I; type_ 'mine '; keys Escape; expect '| 1 unsaved file' 'with an edit'
edit first base
expect ' one.txt ───' 'changes come in around it'
expect 'mine ' 'and it stays on the page'; expect '| 1 unsaved file' 'unsaved'
keys u; without 'mine ' 'undo still works'

git reset -q --hard; expect 'NORMAL | [no changes]' 'without changes, it says so'
seq 3 >"$project/fresh.txt"; expect ' fresh.txt ───' 'and a new file shows up by itself'
keys ':' q '!' Enter; expect QUIT 'quits'
echo 'all good'
