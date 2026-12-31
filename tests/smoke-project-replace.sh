#!/usr/bin/env bash
set -euo pipefail
source "$(dirname "$0")/smoke-lib.sh"
export XDG_CONFIG_HOME="$work/config" XDG_DATA_HOME="$work/data" XDG_STATE_HOME="$work/state"
project=$work/project
mkdir -p "$work/config/zed" "$project/src"
settings() { echo "{ $1 \"enable_language_server\": false }" >"$work/config/zed/settings.json"; }
start() {
  stop
  tmux_ -f /dev/null new-session -d -x 80 -y 30 -c "$project" "$binary $1 2>'$work/err'; cat '$work/err'; echo QUIT; sleep 60"
}
git init -q "$project"
seq -f 'line %g' 40 >"$project/src/a.txt"; sed -i '10s/.*/let needle = 1;/; 30s/.*/a needle and a needle/' "$project/src/a.txt"
printf 'one\nneed\nneedle too\n' >"$project/src/b.txt"
seq -f 'many %g' 1500 >"$project/src/many.txt"
printf 'same\nsecond\n' >"$project/src/same.txt"
commit_all "$project"

state() { md5sum "$project"/src/*.txt; }
before=$(state)
settings '"helix_mode": true,'; start src/same.txt; expect 'same.txt | 1:1' 'opens'; sleep 1
keys Space /; type_ 'needle'; keys Enter; expect 'match 1 of 4' 'finds'
keys ':'; type_ '%s//thread/g'; keys Enter; expect '4 replaced on 3 lines in 2 files' 'replaces what was found in every file'
expect 'let thread = 1;' 'in the first'; expect 'a thread and a thread' 'more than once on a line'; expect 'thread too' 'and in the next'
[[ $(state) == "$before" ]] || fail 'nothing is saved yet'; echo 'ok: nothing is saved yet'
keys u; expect 'let needle = 1;' 'one undo takes it back'; expect 'needle too' 'in every file'
keys ':' w Enter; expect ' saved' 'saves'; [[ $(state) == "$before" ]] || fail 'which leaves the files as they were'; echo 'ok: which leaves the files as they were'
keys ':'; type_ '%s/needle/pin/'; keys Enter; expect '3 replaced on 3 lines in 2 files' 'without g only the first on each line'
expect 'a pin and a needle' 'so the second stays'; keys Escape; expect '| 2 unsaved files' 'counts the unsaved files'; without 'b.txt [+]' 'without a tab for each'; keys ':' w Enter; expect ' saved' 'saves again'
keys Escape; without 'unsaved file' 'and then there are none'
keys u; expect 'a needle and a needle' 'undo still works'; expect '2 unsaved files' 'and is an edit again'; keys Space b; expect '2 results' 'the list of buffers leaves them out'; keys Escape; keys U; expect 'a pin and a needle' 'redone'
[[ $(sed -n 30p "$project/src/a.txt") == 'a pin and a needle' && $(sed -n 3p "$project/src/b.txt") == 'pin too' ]] || fail 'both files are written'; echo 'ok: both files are written'
[[ $(grep -c . "$project/src/a.txt") == 40 ]] || fail 'the hidden lines are still there'; echo 'ok: the hidden lines are still there'
keys g g ':'; type_ 's/line/LINE/'; keys Enter; expect '1 replaced on 1 line in 1 file' ':s only replaces on the selected line'
keys ':' w Enter; expect ' saved' 'saves'
keys ':'; type_ '%s/pin/bolt/'; keys Enter; keys Escape; expect '2 unsaved files' 'more edits'
keys L; expect 'NORMAL | src/same.txt' 'the next tab skips them'; keys H; expect 'NORMAL | [search results]' 'also backwards'
keys g g Enter; expect 'NORMAL | src/a.txt [+]' 'opening one'; expect '[search results]  a.txt [+]' 'gives it a tab'; expect '1 unsaved file' 'and leaves the other'; click 3 0; expect 'NORMAL | src/same.txt' 'clicks still find their tab'; keys H H; expect 'NORMAL | [search results]' 'and returns'
keys ':' w Enter; expect ' saved' 'saves'; expect '[search results]  a.txt' 'the one looked at stays'
keys ':'; type_ '%s/bolt/nut/'; keys Enter; expect '3 replaced' 'once more'; keys ':' b c Enter; expect ' b.txt [+]' 'without the page, unsaved files show'; expect ' a.txt [+]' 'all of them'
keys ':' q Enter; expect 'unsaved changes in' 'and still protect the edits'; keys ':' w a Enter; expect ' saved' 'saves all'
keys Space /; type_ 'many'; expect 'of 1002+' 'stops early while typing'; keys Enter; expect 'match 1 of 1500' 'enter finds the rest'
seq -f 'crowd %g' 10500 >"$project/src/crowd.txt"; sleep 1
keys Space /; type_ 'crowd'; keys Enter; expect 'of 10002+' 'finds too many'; keys ':'; type_ '%s//few/'; keys Enter
expect 'search again for the rest' 'says that some are left'
keys ':' q '!' Enter; expect QUIT 'quits'
grep -q few "$project/src/crowd.txt" && fail 'and drops it'; echo 'ok: and drops it'

for file in $(seq 150); do echo "needle $file" >"$project/src/more$file.txt"; done
rm -rf "$work/state"; start src/same.txt; expect 'same.txt | 1:1' 'opens a project with many files'; sleep 1
keys Space /; type_ 'needle'; keys Enter; expect 'of 151' 'finds in all'
keys ':'; type_ '%s//pin/g'; keys Enter; expect 'in 151 files' 'replaces in all' 50; keys ':' w Enter; expect ' saved' 'and saves all' 100
without ' more1.txt ' 'without leaving their tabs'
[[ $(cat "$project"/src/*.txt | grep -c needle) == 0 ]] || fail 'none is left'; echo 'ok: none is left'
keys ':' q '!' Enter; expect QUIT 'quits'

# Loose file outside any git repo: project search & replace must reuse the open dirty buffer.
loose=$work/loose
mkdir -p "$loose"
printf 'my zebra\n' >"$loose/a.txt"
printf 'other zebra\n' >"$loose/b.txt"
stop; rm -rf "$work/state"
tmux_ -f /dev/null new-session -d -x 80 -y 24 -c "$loose" "$binary a.txt 2>'$work/err'; cat '$work/err'; echo QUIT; sleep 60"
expect 'NORMAL | a.txt | 1:1' 'opens loose file'
keys i; type_ 'EDIT '; keys Escape
expect '1 EDIT my zebra' 'edits loose file without saving'
keys Space /; type_ 'zebra'; expect 'match 1 of 2' 'project search finds open dirty loose file and sibling'
keys Enter
expect 'EDIT my zebra' 'search results show unsaved edits from open buffer'
keys ':'; type_ '%s//lion/g'; keys Enter
expect '2 replaced on 2 lines in 2 files' 'replaces in both files'
keys ':'; type_ 'wa'; keys Enter
expect ' saved' 'saves both files'
[[ $(cat "$loose/a.txt") == 'EDIT my lion' ]] || fail "loose file kept both edit and replace (got: $(cat "$loose/a.txt"))"
[[ $(cat "$loose/b.txt") == 'other lion' ]] || fail "sibling file replaced (got: $(cat "$loose/b.txt"))"
echo 'ok: loose file keeps both unsaved edit and project replace on :wa'

# Unsaved match added only in memory is also found by project search, and space f reuses the tab.
keys ':' b c Enter
expect 'NORMAL | a.txt' 'returns to loose file'
keys g g i; type_ 'freshword '; keys Escape
keys Space /; type_ 'freshword'; expect 'match 1 of 1' 'finds unsaved-only match in loose file'; keys Escape
keys Space f; type_ 'a.txt'; expect '> a.txt' 'picker lists loose file'; keys Enter
expect '1 freshword EDIT my lion' 'space f reuses the open dirty buffer'
keys ':' q '!' Enter; expect QUIT 'quits'

# Open gitignored file inside a git repo must stay excluded from project search & replace.
printf 'secret.env\n' >"$project/.gitignore"
printf 'secret_zebra\n' >"$project/secret.env"
printf 'secret_zebra\n' >"$project/src/tracked.txt"
commit_all "$project"
rm -rf "$work/state"; start secret.env
expect 'NORMAL | secret.env | 1:1' 'opens gitignored file'
keys Space /; type_ 'secret_zebra'; expect 'match 1 of 1' 'project search skips open gitignored file'
keys Enter
keys ':'; type_ '%s//secret_lion/g'; keys Enter
expect '1 replaced on 1 line in 1 file' 'replaces only in tracked file'
keys ':'; type_ 'wa'; keys Enter
expect ' saved' 'saves tracked file'
[[ $(cat "$project/src/tracked.txt") == 'secret_lion' ]] || fail 'tracked file should be updated'
[[ $(cat "$project/secret.env") == 'secret_zebra' ]] || fail 'gitignored file must remain untouched'
echo 'ok: project replace skips open gitignored files'
keys ':' q '!' Enter; expect QUIT 'quits'

# A file and a symlink to it are one file, in a repository or not.
for kind in loose repository; do
  links=$work/links-$kind
  mkdir -p "$links"
  printf 'my zebra\n' >"$links/real.txt"; ln -s real.txt "$links/link.txt"
  printf 'other zebra\n' >"$links/other.txt"
  if [[ $kind == repository ]]; then git init -q "$links"; commit_all "$links"; fi
  stop; rm -rf "$work/state"
  tmux_ -f /dev/null new-session -d -x 80 -y 24 -c "$links" "$binary link.txt 2>'$work/err'; cat '$work/err'; echo QUIT; sleep 60"
  expect 'NORMAL | real.txt | 1:1' "$kind: opens the file behind a symlink"
  keys i; type_ 'EDIT '; keys Escape
  expect '1 EDIT my zebra' "$kind: edits it without saving"
  keys Space f; type_ 'link.txt'; expect '> link.txt' "$kind: picker lists the symlink"; keys Enter
  expect '1 EDIT my zebra' "$kind: space f on the symlink reuses the open buffer"
  keys Space /; type_ 'zebra'; expect 'match 1 of 2' "$kind: project search lists the file once"
  keys Enter; keys ':'; type_ '%s//lion/g'; keys Enter
  expect '2 replaced on 2 lines in 2 files' "$kind: replaces it once"
  keys ':'; type_ 'wa'; keys Enter
  expect ' saved' "$kind: saves"
  [[ $(cat "$links/real.txt") == 'EDIT my lion' ]] || fail "$kind: keeps the edit and the replace (got: $(cat "$links/real.txt"))"
  [[ $(cat "$links/other.txt") == 'other lion' ]] || fail "$kind: replaces in the other file"
  [[ -L $links/link.txt ]] || fail "$kind: the symlink stays a symlink"
  echo "ok: $kind: a symlinked file keeps both unsaved edit and project replace on :wa"
  keys ':' q '!' Enter; expect QUIT 'quits'
done
echo 'all good'
