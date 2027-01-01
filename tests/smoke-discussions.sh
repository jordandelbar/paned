#!/usr/bin/env bash
# Where the box of a discussion opens, and going from one to the next.
set -euo pipefail
source "$(dirname "$0")/smoke-lib.sh"
export XDG_RUNTIME_DIR="$work" XDG_CONFIG_HOME="$work/config" XDG_DATA_HOME="$work/data" XDG_STATE_HOME="$work/state"
mkdir -p "$work/config/zed"
echo '{ "vim_mode": true, "enable_language_server": false }' > "$work/config/zed/settings.json"
seq -f 'line %g' 60 > "$work/a.txt"; seq -f 'other %g' 9 > "$work/b.txt"
tmux_ -f /dev/null new-session -d -x 90 -y 30 -c "$work" \
  "env -u HC_TERMINAL_ID $binary a.txt 2>'$work/err'; cat '$work/err'; sleep 60"
ask() { keys Space q; type_ "$1"; keys Enter; expect 'question copied' "asks $1"; keys Escape; }
expect 'NORMAL | a.txt' 'opens'
keys ']' q; expect 'no discussions in this file' '] q without any'
keys j V j j; ask 'middle?'
expect '│ middle?' 'the box opens on the last line'
keys k; expect 'a.txt | 3:1' 'one line up'; without '│ middle?' 'it is out of the way of the code'
keys Space Q; expect 'discussion resolved' 'the keys work there'
keys Space q; expect '│ middle?' 'a follow-up from there shows what it is about'; keys Escape
without '│ middle?' 'until it is cancelled'
# Two discussions that end on the same line.
keys 8 G; ask 'inner?'
keys 5 G V j j j; ask 'outer?'
keys Escape g g 7 G; expect '│ outer?' 'the larger one opens above the smaller one'
keys j; expect '│ inner?' 'which has the last line'; without '│ outer?' 'for itself'
keys 5 0 G; ask 'far?'
keys g g
keys ']' q; expect 'a.txt | 4:1' '] q goes to the last line of the first one'; expect '│ middle?' 'with its box, also when resolved'
keys ']' q; expect '│ outer?' 'then to the larger one'
keys ']' q; expect '│ inner?' 'then to the smaller one'
keys ']' q; expect '│ far?' 'then to one that was off the screen'
expect 'line 49' 'with the code before it in view'
keys ']' q; expect '│ middle?' 'and around to the first'
keys '[' q; expect '│ far?' '[ q goes the other way'
keys Space A; expect 'discussion archived' 'an archived one'
keys '[' q; expect '│ inner?' 'the one before it'; keys ']' q; expect '│ middle?' 'is skipped'
keys ':'; type_ 'e b.txt'; keys Enter; expect 'other 1' 'another file'
keys ']' q; expect 'no discussions in this file' 'has none of its own'
keys 3 G; ask 'there?'
keys Space t; expect '[discussions]' 'the page with all of them'
keys g g; seen=
for _ in 1 2 3 4; do keys ']' q; sleep 0.3; seen+=$(screen | grep -o '│ [a-z]*?' || true); done
for box in middle outer inner there; do
  [[ $seen == *"│ $box?"* ]] || fail "] q misses $box on the page: $seen"
done
[[ $seen != *'far?'* ]] || fail 'the page stops at an archived one'
echo 'ok: ] q goes through all files on the page'
# A line that is gone since an older commit, and not since the last one.
stop
project=$work/project; mkdir "$project"
git init -q -b main "$project"; seq -f 'one %g' 60 > "$project/one.txt"; commit_all "$project"
git -C "$project" checkout -qb work
sed -i '5s/.*/agent in one/' "$project/one.txt"; commit_all "$project"
tmux_ -f /dev/null new-session -d -x 90 -y 30 -c "$project" \
  "env -u HC_TERMINAL_ID $binary one.txt 2>'$work/err'; cat '$work/err'; sleep 60"
expect 'NORMAL | one.txt' 'opens in a repository'
keys 2 0 G; ask 'kept?'
keys Space L; expect '> main  ' 'lists the commits'; keys Enter
expect '[since main] | ' 'shows what changed since main'
keys g g ']' c k; ask 'why gone?'
expect '│ why gone?' 'a question about a removed line'
keys Space t; expect '[discussions]' 'is on the page with all of them'
sleep 1; expect '    one 5  ' 'with the removed line'
keys g g ']' q; expect '│ why gone?' 'and its box'
keys ']' q; expect '│ kept?' 'next to one about a line that is still there'
echo 'all good'
