#!/usr/bin/env bash
# Plays an agent that edits files on disk while zedlib follows.
set -euo pipefail
unset WAYLAND_DISPLAY DISPLAY # Leaves the real clipboard alone.
# Polling only sees one edit per second to a file, so a quick second one is lost.
unset ZED_FILE_WATCHER_MODE
cd "$(dirname "$0")"
binary=$PWD/target/debug/zedlib
work=$(mktemp -d)
session=zedlib-follow-$$
tmux_() { tmux -L "$session" "$@"; }
trap 'tmux_ kill-server 2>/dev/null || true; rm -rf "$work"' EXIT
export XDG_CONFIG_HOME="$work/.config" XDG_DATA_HOME="$work/.data" XDG_STATE_HOME="$work/.data/state"
mkdir -p "$XDG_CONFIG_HOME/zed" "$XDG_DATA_HOME" "$work/src" "$work/many"
echo '{ "helix_mode": true }' >"$XDG_CONFIG_HOME/zed/settings.json"
printf '.config\n.data\nignored\n' >"$work/.gitignore"
seq -f 'line %g' 1 200 >"$work/a.txt"
seq -f 'other %g' 1 200 >"$work/src/b.txt"
git -C "$work" init -q
git -C "$work" add .
git -C "$work" -c user.name=t -c user.email=t@t -c commit.gpgsign=false commit -qm init

screen() { tmux_ capture-pane -p "$@"; }
keys() { for key in "$@"; do tmux_ send-keys "$key"; sleep 0.08; done; }
expect() {
  for _ in $(seq 100); do
    if [[ $(screen) == *"$1"* ]]; then echo "ok: $2"; return; fi
    sleep 0.1
  done
  echo "FAILED: $2 (wanted '$1')"; screen; exit 1
}
unchanged() {
  local before; before=$(screen)
  "${@:2}"
  sleep 1.5
  if [[ $(screen) != "$before" ]]; then echo "FAILED: $1"; echo "$before"; screen; exit 1; fi
  echo "ok: $1"
}
tmux_ -f /dev/null new-session -d -x 80 -y 20 -c "$work" "$binary a.txt 2>'$work/.data/err'; cat '$work/.data/err'; sleep 60"
expect 'NORMAL | a.txt' 'opens'
sleep 1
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

mkdir "$work/ignored"
unchanged 'ignored files are left alone' cp "$work/a.txt" "$work/ignored/c.txt"
unchanged 'so are files that are not text' cp /bin/true "$work/program"
for i in $(seq 30); do echo "$i" >"$work/many/$i.txt"; done
expect 'files changed at once' 'a burst of files is announced instead'
expect 'fresh three' 'without leaving the current file'
sed -i 's/^line 5$/after the burst/' "$work/a.txt"
expect 'after the burst' 'following goes on afterwards'

keys k
expect 'NORMAL | stopped following' 'a key stops it'
line() { screen -e | grep 'burst'; }
highlighted=$(line)
keys Escape; sleep 0.8
if [[ $(line) == "$highlighted" ]]; then echo 'FAILED: escape clears the highlight on new text'; line; exit 1; fi
echo 'ok: new text is highlighted until escape'
keys j
unchanged 'nothing moves once stopped' sed -i 's/^other 9$/unseen/' "$work/src/b.txt"
keys Space F
sed -i 's/^other 180$/seen again/' "$work/src/b.txt"
expect 'FOLLOWING | src/b.txt | 180:1' 'space F resumes with new changes only'
keys Escape; sleep 0.6
keys o; tmux_ send-keys -l 'mine'; keys Escape; sleep 0.6
keys Space F
sed -i 's/^other 20$/theirs/' "$work/src/b.txt"
expect 'src/b.txt has unsaved edits here, and changed on disk' 'unsaved edits are never replaced'
expect 'mine' 'and stay on screen'
keys ':' 'q' '!' Enter
echo 'all passed'
