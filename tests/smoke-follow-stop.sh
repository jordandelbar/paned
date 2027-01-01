#!/usr/bin/env bash
# Follow mode filtering (ignored/binary/bursts), stopping, resuming, and unsaved protection.
set -euo pipefail
source "$(dirname "$0")/smoke-lib.sh"
unset ZED_FILE_WATCHER_MODE
export XDG_CONFIG_HOME="$work/.config" XDG_DATA_HOME="$work/.data" XDG_STATE_HOME="$work/.data/state"
mkdir -p "$XDG_CONFIG_HOME/zed" "$XDG_DATA_HOME" "$work/src" "$work/many"
echo '{ "helix_mode": true, "enable_language_server": false }' >"$XDG_CONFIG_HOME/zed/settings.json"
printf '.config\n.data\nignored\n' >"$work/.gitignore"
seq -f 'line %g' 1 200 >"$work/a.txt"
seq -f 'other %g' 1 200 >"$work/src/b.txt"
git -C "$work" init -q
commit_all "$work"

unchanged() {
  local before; before=$(screen)
  "${@:2}"
  sleep 1.2
  if [[ $(screen) != "$before" ]]; then echo "FAILED: $1"; echo "$before"; screen; exit 1; fi
  echo "ok: $1"
}
tmux_ -f /dev/null new-session -d -x 80 -y 20 -c "$work" "$binary a.txt 2>'$work/.data/err'; cat '$work/.data/err'; sleep 60"
expect 'NORMAL | a.txt' 'opens'
sleep 0.5
keys Space F
expect 'FOLLOWING | waiting for changes' 'starts following'
# Open src/b.txt once while following so resuming later only tracks new edits in it.
sed -i 's/^other 50$/earlier edit/' "$work/src/b.txt"
expect 'FOLLOWING | src/b.txt | 50:1' 'tracks second file'

mkdir "$work/ignored"
unchanged 'ignored files are left alone' cp "$work/a.txt" "$work/ignored/c.txt"
unchanged 'so are files that are not text' cp /bin/ls "$work/program"
for i in $(seq 30); do echo "$i" >"$work/many/$i.txt"; done
expect 'files changed at once' 'a burst of files is announced instead'
expect 'earlier edit' 'without leaving the current file'
sed -i 's/^line 5$/after the burst/' "$work/a.txt"
expect 'after the burst' 'following goes on afterwards'

keys k
expect 'NORMAL | stopped following' 'a key stops it'
line() { screen -e | grep 'burst'; }
highlighted=$(line)
keys Escape; sleep 0.5
if [[ $(line) == "$highlighted" ]]; then echo 'FAILED: escape clears the highlight on new text'; line; exit 1; fi
echo 'ok: new text is highlighted until escape'
keys j
unchanged 'nothing moves once stopped' sed -i 's/^other 9$/unseen/' "$work/src/b.txt"
keys Space F
expect 'FOLLOWING | waiting for changes' 'resumes following'
sed -i 's/^other 180$/seen again/' "$work/src/b.txt"
expect 'FOLLOWING | src/b.txt | 180:1' 'space F resumes with new changes only'
keys Escape; sleep 0.3
keys o; type_ 'mine'; keys Escape; sleep 0.3
keys Space F
expect 'FOLLOWING | waiting for changes' 'resumes with unsaved edit'
sed -i 's/^other 20$/theirs/' "$work/src/b.txt"
expect 'src/b.txt has unsaved edits here, and changed on disk' 'unsaved edits are never replaced'
expect 'mine' 'and stay on screen'
keys ':' 'q' '!' Enter
echo 'all passed'
