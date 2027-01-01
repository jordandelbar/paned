#!/usr/bin/env bash
set -euo pipefail
source "$(dirname "$0")/smoke-lib.sh"
export XDG_CONFIG_HOME="$work/config" XDG_DATA_HOME="$work/data" XDG_STATE_HOME="$work/state"
export GIT_CONFIG_GLOBAL="$work/gitconfig"
project=$work/project
mkdir -p "$work/config/zed" "$project"
git() { command git -C "$project" -c user.name=t -c user.email=t@t -c commit.gpgsign=false "$@"; }
settings() { echo "{ $1 \"enable_language_server\": false }" >"$work/config/zed/settings.json"; }
start() {
  stop
  tmux_ -f /dev/null new-session -d -x "${2:-100}" -y 40 -c "$project" "$binary $1 2>'$work/err'; cat '$work/err'; echo QUIT; sleep 60"
}
settings '"helix_mode": true,'
git init -q -b main
for file in one two three same; do seq -f "$file %g" 60 >"$project/$file.txt"; done
echo 'old file' >"$project/gone.txt"
git add .; git commit -qm 'the base'

start same.txt; expect 'same.txt | 1:1' 'opens'; sleep 1
keys Space G; expect '(space L: since another)' 'the empty page says where to look'
keys Space L; expect '> main  ' 'on main it starts at the last commit'
keys Enter; expect 'no changes since main' 'without changes since'
stop

# What an agent leaves behind: commits, and nothing that is not committed.
git checkout -qb work
sed -i '5s/.*/agent in one/' "$project/one.txt"; git commit -qam 'first step'; first=$(git rev-parse --short HEAD)
sed -i '5s/.*/agent in two/' "$project/two.txt"; git rm -q gone.txt; git commit -qam 'second step'
echo 'brand new' >"$project/fresh.txt"; git add .; git commit -qm 'third step'

start same.txt; expect 'same.txt | 1:1' 'opens on the branch'; sleep 1
keys Space G; expect 'no changes since the last commit' 'nothing since the last commit'
keys Space L; expect '4 commits' 'lists the commits'; expect '> main  ' 'starts where the branch left main'
expect 'the base' 'with what they are about'; expect 'last  ' 'the last one too'; expect "3 back  $first  first step" 'and how far back'
keys Enter; expect '[since main] | ' 'opens the page'
expect '5 agent in one' 'with the first commit'; expect '5 agent in two' 'the second'
expect 'brand new' 'the last'; expect 'old file' 'and a deleted file'; expect 'one 5' 'old lines are there too'
sleep 2; expect '5 agent in one' 'and they stay'

keys ']' g ']' g; expect 'one.txt | 5:' 'goes to a committed change'
tmux_ set -s set-clipboard on
keys Space m; type_ 'remove this'; keys Enter; expect 'agent in one  💬 remove this' 'takes a comment'
keys Space M; expect '1 comment copied' 'and sends it'
eventually '[[ $(tmux_ show-buffer 2>/dev/null) == *"one.txt:5"*"agent in one"*"Comment: remove this" ]]' 'with the file, line and code'
keys ':'; type_ '%s/agent in one/mine/'; keys Enter; expect '5 mine' 'the page can be edited'
keys ':' w Enter; expect 'saved' 'and saved'
[[ $(sed -n 5p "$project/one.txt") == mine ]] || fail 'to the real file'; echo 'ok: to the real file'
sleep 1; expect '5 mine' 'uncommitted changes are on the page'; expect '5 agent in two' 'next to committed ones'

sed -i '50s/.*/agent again/' "$project/three.txt"; expect '50 agent again' 'what the agent does next shows up'
echo 'not added' >"$project/untracked.txt"; expect 'not added' 'also in a new file'
git add .; git commit -qm 'fourth step'; sleep 1.5
expect '50 agent again' 'and stays when it is committed'; expect '[since main]' 'on the same page'
keys Space G; expect 'no changes since the last commit' 'space G still is about the last commit only'

keys Space L; expect '5 commits' 'lists the commits again'; type_ 'second'; expect '1 commits' 'finds a commit'; keys Enter
expect '[since ' 'opens it'; expect 'brand new' 'with what came after'; without 'agent in two' 'and not what it did itself'
expect '[since main]' 'in a tab of its own'

# A rebase must not bring the changes of main along.
git checkout -q main; sed -i '30s/.*/by others/' "$project/same.txt"; git commit -qam 'by others'
git checkout -q work; git rebase -q main
keys g p; expect 'NORMAL | [since main]' 'goes back to the other page'; sleep 1.5
without 'by others' 'a rebase leaves out what others did'; expect '5 mine' 'and keeps the rest'

git checkout -q main; expect 'NORMAL | [no changes since main]' 'says so when there are none left'
# A commit stays the one that was picked, also on a branch without it.
keys g n; expect 'NORMAL | [since ' 'the page of a commit is still there'
expect 'agent in one' 'and compares with that commit'; expect '5 one 5' 'not with where the branches split'
sed -i '6s/.*/not committed/' "$project/one.txt"; expect 'not committed' 'with what is not committed'
sed -i '40s/.*/only on disk/' "$project/one.txt"; expect 'only on disk' 'wherever it is'
git checkout -q one.txt
keys ':' q '!' Enter; expect QUIT 'quits'

# A symlink opens the file it leads to, which did not change.
git checkout -qb links; ln -s same.txt "$project/link.txt"
sed -i '5s/.*/next to a link/' "$project/one.txt"; git add .; git commit -qm 'a link'
ln -s same.txt "$project/loose.txt"
start same.txt; expect 'same.txt | 1:1' 'opens next to symlinks'; sleep 1
keys Space L; expect '> main  ' 'lists the commits there'; keys Enter
expect 'next to a link' 'shows the changed file'; without 'same 1' 'and not where new symlinks lead'
sed -i '5s/.*/the target/' "$project/same.txt"; expect 'the target' 'a change to that file shows up'
expect 'same 5' 'next to the old line'; without 'same 20' 'and nothing else of it'
git checkout -q same.txt; rm "$project/loose.txt"; stop

git checkout -q --orphan alone; git commit -qm 'on its own'
start same.txt; expect 'same.txt | 1:1' 'opens without a common commit'; sleep 1
keys Space L; expect '> last  ' 'then it starts at the last one'; keys Escape
stop
for i in $(seq 10001); do
  printf 'commit refs/heads/long\ncommitter t <t@t> %s +0000\ndata <<E\nnumber %s.\nE\n' "$i" "$i"
done | git fast-import --quiet
git checkout -qf long; echo text >"$project/same.txt"
start same.txt; expect 'same.txt | 1:1' 'opens with a long history'; sleep 1
keys Space L; expect '10000 commits, show what changed since, more not shown' 'says when there are more commits'
type_ 'number 2.'; expect '1 commits' 'finds an old one'; keys Escape; stop; rm "$project/same.txt"
settings ''; git checkout -qf work
start same.txt; expect 'same.txt | 1:1' 'opens in plain mode'; sleep 1
keys M-L; expect '> main  ' 'alt-L works there'; keys Enter; expect '[since main]' 'just the same'
echo 'all good'
