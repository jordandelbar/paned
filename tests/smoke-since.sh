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

# Too many files for one page.
keys Space g; expect '6 changed files' 'space g lists the files on the page'
expect 'one.txt  +1 -1' 'also committed ones, with how much changed'; type_ 'two'; expect '> two.txt' 'finds one'
keys Enter; expect '[since main] | two.txt | 5:1' 'and goes to its change on the page'
keys i; type_ 'by me '; expect '5 by me agent in two' 'where it can be edited'; keys Escape u; without 'by me' 'and undone'
keys Space g; expect '6 changed files' 'lists them again'
keys Up Up; expect '> two.txt' 'selects one'; echo 'one more' >"$project/aaa.txt"
expect '7 changed files' 'a new file shows up in the open list'; expect 'aaa.txt  +1 -0' 'with its lines'
expect '> two.txt' 'and the same one is selected'
rm "$project/aaa.txt"; expect '6 changed files' 'until it is gone'; expect '> two.txt' 'still the same one'; keys Escape
keys ':'; type_ '%s/agent in two/two 5/'; keys Enter; expect '1 replaced' 'puts an old line back without saving'; sleep 1
keys Space g; expect '6 changed files' 'the file is still listed'; expect 'two.txt  +0 -0' 'without changes'; type_ 'two'; keys Enter
expect '[since main] | two.txt' 'and can be gone to'; keys u; expect '5 agent in two' 'and the change is back'
keys Space g; type_ 'gone'; expect '> gone.txt  +0 -1' 'finds a deleted file'
keys Enter; expect '[since main] | gone.txt | ' 'and goes there'
only() { keys ':'; type_ "only $1"; keys Enter; }
only three.txt; expect '[since main: three.txt, 1 of 6 files]' 'shows only some files'
expect '50 agent again' 'with their changes'; without 'agent in two' 'and not the others'
keys Space g; expect '1 changed files' 'space g lists only those too'; keys Escape
sed -i '55s/.*/and again/' "$project/three.txt"; expect '55 and again' 'keeps up with those'
echo 'one more' >"$project/more.txt"; expect 'three.txt, 1 of 7 files]' 'and only counts a new one'
git checkout -q three.txt; rm "$project/more.txt"; expect 'three.txt, 1 of 6 files]' 'also when it is gone'
keys Space L; expect '> main  ' 'lists the commits with a filter'; keys Enter
expect '[since main: three.txt, 1 of 6 files]' 'the page keeps its filter'
only '!t*.txt !fresh.txt'; expect '!fresh.txt, 3 of 6 files]' 'leaves files out'
expect '5 mine' 'and shows the rest'; without '50 agent again' 'without those'
keys ':'; type_ '%s/mine/unsaved/'; keys Enter; expect '5 unsaved' 'edits one'
only two.txt; expect 'two.txt, 2 of 6 files]' 'an unsaved file stays'; expect '5 unsaved' 'with its edits'
keys ':'; type_ '%s/unsaved/mine/'; keys Enter ':' w Enter; expect 'two.txt, 1 of 6 files]' 'until it is saved'
tmux_ send-keys ':' 'only' Enter; expect '[since main] | ' 'all files again'; expect '5 mine' 'with their changes'
tmux_ send-keys ':' 'only one.txt' Enter ':' '%s/ 7$/ seven/' Enter
expect 'in 1 file' 'a command right after it only changes what is shown'; expect 'one.txt, 1 of 6 files]' 'and not the others'
# With as many changed lines as before, git has nothing new to say when that is saved.
sed -i '7s/.*/changed before/' "$project/two.txt"
keys u; only 'one.txt two.txt'; expect 'two.txt, 2 of 6 files]' 'shows two files'; expect 'changed before' 'one with changes that are not committed'; sleep 1
keys ':'; type_ '%s/changed before/edited/'; keys Enter; expect '7 edited' 'edits one of them'
only one.txt; expect 'one.txt, 2 of 6 files]' 'it stays'; sleep 1; keys ':' w Enter; expect 'one.txt, 1 of 6 files]' 'until the edit is saved'
git checkout -q two.txt; git show main:one.txt >"$project/one.txt"
only '*.txt'; expect '*.txt, 5 of 6 files]' 'a file without changes is not shown'
only two.txt; expect 'two.txt, 1 of 6 files]' 'and the total is the same with another filter'
sed -i '5s/.*/changed/' "$project/same.txt"; only same.txt; expect 'same.txt, 1 of 7 files]' 'one more file'
expect '5 changed' 'with its change'; keys ':'; type_ '%s/changed/unsaved/'; keys Enter; expect '5 unsaved' 'edited here'
git checkout -q same.txt; sleep 1; expect 'same.txt, 1 of 7 files]' 'counts although git does not list it any more'
only two.txt; expect 'two.txt, 2 of 7 files]' 'and with another filter'
only same.txt; keys ':' w '!' Enter; expect 'saved' 'until it is saved'; git checkout -q same.txt
only two.txt; expect 'two.txt, 1 of 6 files]' 'and back to what it was'
# Opening a page again must not lose sight of edits, also without a change left.
keys ':'; type_ '%s/agent in two/two 5/'; keys Enter; expect '1 replaced' 'puts an old line back'
only three.txt; expect 'three.txt, 2 of 6 files]' 'the unsaved file stays'; sleep 1
keys Space L; expect '> main  ' 'lists the commits once more'; keys Enter; expect '4 two 4' 'opens the page again'; sleep 1
expect 'three.txt, 2 of 6 files]' 'with the unsaved file'; expect '4 two 4' 'and what is around the edit'
keys ':' w Enter; expect 'three.txt, 1 of 6 files]' 'until it is saved'
eventually '[[ $(sed -n 5p "$project/two.txt") == "two 5" ]]' 'which the page does'; git checkout -q two.txt
sed -i '5s/.*/changed/' "$project/same.txt"; keys Space G; expect '[all changes] | ' 'opens the page since the last commit'
expect '5 changed' 'with what is not committed'; keys ':'; type_ '%s/^changed$/same 5/'; keys Enter; expect '1 replaced' 'puts a line back there'
only one.txt; expect '[all changes: one.txt, 2 of 2 files]' 'the unsaved file stays there too'; sleep 1; keys Space G; sleep 1
expect '[all changes: one.txt, 2 of 2 files]' 'also when it is opened again'; expect '5 same 5' 'with the edit'
keys ':' w Enter; expect '[all changes: one.txt, 1 of 1 files]' 'until it is saved'
eventually '[[ $(sed -n 5p "$project/same.txt") == "same 5" ]]' 'which that page does'
only ''; expect '[all changes] | ' 'without the filter'; sleep 1
echo 'line' >>"$project/three.txt"; expect '61 line' 'a file that is on both pages shows up'; git checkout -q three.txt; sleep 1; without '61 line' 'and goes again'
keys ':' bc Enter
only two.txt; expect 'two.txt, 1 of 6 files]' 'as before'
sed -i '5s/.*/mine/' "$project/one.txt"
tmux_ send-keys ':' 'only' Enter; expect '50 agent again' 'all files are back'
tmux_ send-keys ':' 'only two.txt' Enter Space g; expect '1 changed files' 'right after a filter it lists only what is left'; keys Escape
only nothing; expect 'nothing, 0 of 6 files]' 'says when nothing matches'
keys Space g; expect '0 changed files' 'also in the list'; keys Escape
only '[a'; expect 'error parsing glob' 'says what is wrong with a filter'
only ''; expect '[since main] | ' 'shows everything again'; expect '5 mine' 'with all changes'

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
