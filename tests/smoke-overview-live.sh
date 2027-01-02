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

# A change that git only reports while the page opens. This git waits before it does, and then the page
# still has to wait for the old text of its files.
mkdir "$work/bin"; real=$(type -P git)
cat >"$work/bin/git" <<F
#!/bin/sh
case " \$* " in
  *' status '*) : >'$work/asked'; while [ -e '$work/hold' ]; do sleep 0.02; done;;
  *' cat-file '*) sleep 0.5;;
esac
exec '$real' "\$@"
F
chmod +x "$work/bin/git"
# Zed asks a login shell for the PATH, where a profile can put other folders first. This is read last,
# unless direnv goes back to the PATH from before this folder.
unset DIRENV_DIR DIRENV_FILE DIRENV_DIFF DIRENV_WATCHES
echo "PATH='$work/bin':\$PATH" >"$work/env"; export ENV="$work/env"
rm "$project/fresh.txt"; sed -i '5s/.*/known before/' "$project/one.txt"; stop
tmux_ -f /dev/null new-session -d -x 80 -y 40 -c "$project" "$binary same.txt 2>'$work/err'; cat '$work/err'; echo QUIT; sleep 60"
expect 'same.txt | 1:1' 'opens again'; sleep 2
touch "$work/hold"; rm "$work/asked"; sed -i '5s/.*/found meanwhile/' "$project/two.txt"
eventually '[[ -e $work/asked ]]' 'looks for changes'
keys Space G; sleep 0.5; rm "$work/hold"
expect '5 known before' 'shows the change from before'; expect '5 found meanwhile' 'and the one that came in while it opened'
keys ':' q '!' Enter; expect QUIT 'quits'
echo 'all good'
