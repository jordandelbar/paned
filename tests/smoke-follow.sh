#!/usr/bin/env bash
set -euo pipefail
source "$(dirname "$0")/smoke-lib.sh"
# Polling only sees one edit per second to a file, so a quick second one is lost.
unset ZED_FILE_WATCHER_MODE
export XDG_CONFIG_HOME="$work/.config" XDG_DATA_HOME="$work/.data" XDG_STATE_HOME="$work/.data/state"
mkdir -p "$XDG_CONFIG_HOME/zed" "$XDG_DATA_HOME" "$work/src"
echo '{ "helix_mode": true, "enable_language_server": false }' >"$XDG_CONFIG_HOME/zed/settings.json"
printf '.config\n.data\n' >"$work/.gitignore"
seq -f 'line %g' 1 200 >"$work/a.txt"
seq -f 'other %g' 1 200 >"$work/src/b.txt"
git -C "$work" init -q
commit_all "$work"

tmux_ -f /dev/null new-session -d -x 80 -y 20 -c "$work" "$binary a.txt 2>'$work/.data/err'; cat '$work/.data/err'; sleep 60"
expect 'NORMAL | a.txt' 'opens'
sleep 0.5
keys Space; sleep 2.5; keys F
expect 'FOLLOWING | waiting for changes' 'space F starts following, however slowly it is typed'

sed -i 's/^line 90$/agent was here/' "$work/a.txt"
expect 'agent was here' 'goes to an edit in the open file'
expect '    line 90' 'and shows the old line'
expect 'FOLLOWING | a.txt | 90:1' 'with the cursor on it'
sed -i 's/^line 30$/second edit/' "$work/a.txt"
expect 'second edit' 'an edit further up is found too'
expect '    line 30' 'with its old line'
expect '| 30:1' 'and the cursor'
sed -i 's/^line 150$/third edit/; /^line 151$/d' "$work/a.txt"
expect '| 150:1' 'the newest edit wins over older ones'
expect '    line 151' 'and removed lines show'

sed 's/^other 77$/renamed over/' "$work/src/b.txt" >"$work/src/b.txt.tmp.1"
mv "$work/src/b.txt.tmp.1" "$work/src/b.txt"
expect 'FOLLOWING | src/b.txt | 77:1' 'opens another file, written through a temporary one'
sed -i 's/^line 10$/passed over/' "$work/a.txt"; sleep 0.05; sed -i 's/^other 120$/shown/' "$work/src/b.txt"
expect 'FOLLOWING | src/b.txt | 120:1' 'of two files changed together, shows the latest'
sleep 2.5
sed -i 's/^line 180$/newest/' "$work/a.txt"
expect 'FOLLOWING | a.txt | 17' 'the other one goes to its next change, not the one passed over'
sed -i 's/^other 77x*$/&/; s/^renamed over$/back again/' "$work/src/b.txt"
expect 'FOLLOWING | src/b.txt | 77:1' 'and back to the second file'
expect '    other 77' 'with its old line'
printf 'fresh one\nfresh two\n' >"$work/src/new.txt"
expect 'FOLLOWING | src/new.txt' 'opens a new file'
expect 'fresh two' 'and shows its text'
echo 'fresh three' >>"$work/src/new.txt"
expect '| 3:1' 'and goes to what is added later'
keys ':' 'q' '!' Enter
echo 'all passed'
