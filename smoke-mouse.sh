#!/usr/bin/env bash
# Mouse and clipboard, in helix and vim mode. Stand-ins for wl-copy and wl-paste keep the real clipboard out of it.
set -euo pipefail
cd "$(dirname "$0")"
binary=$PWD/target/debug/zedlib
work=$(mktemp -d)
session=zedlib-mouse-$$
tmux_() { tmux -L "$session" "$@"; }
trap 'tmux_ kill-server 2>/dev/null || true; rm -rf "$work"' EXIT
screen() { tmux_ capture-pane -p "$@"; }
keys() { for key in "$@"; do tmux_ send-keys "$key"; sleep 0.05; done; }
fail() { echo "FAILED: $1"; echo "clipboard: $(cat "$work/clip" 2>/dev/null)"; screen; exit 1; }
expect() {
  for _ in $(seq 50); do [[ $(screen) == *"$1"* ]] && { echo "ok: $2"; return; }; sleep 0.1; done
  fail "$2 (no '$1')"
}
copied() {
  for _ in $(seq 30); do [[ $(cat "$work/clip"; echo .) == "$1." ]] && { echo "ok: $2"; return; }; sleep 0.1; done
  fail "$2"
}
# Cells count from 0 here: mouse <button> <column> <row> <M for down, m for up>
mouse() { tmux_ send-keys -l $'\e'"[<$1;$(($2 + 1));$(($3 + 1))$4"; sleep 0.05; }
click() { mouse 0 "$1" "$2" M; mouse 0 "$1" "$2" m; }

mkdir -p "$work/bin" "$work/config/zed" "$work/src"
cat > "$work/bin/wl-copy" <<F
#!/bin/sh
case "\$*" in *--primary*) cat > '$work/primary';; *) cat > '$work/clip';; esac
F
cat > "$work/bin/wl-paste" <<F
#!/bin/sh
case "\$*" in *--primary*) cat '$work/primary';; *) cat '$work/clip';; esac
F
chmod +x "$work/bin/"*
seq -f 'line %g has words' 99 > "$work/src/a.txt"
sed -i '3s/.*/日本 wide text/; 4s/.*/\ttabbed text/' "$work/src/a.txt"
seq -f 'other %g' 9 > "$work/src/b.txt"
start() { # start <settings> <file or folder>
  tmux_ kill-server 2>/dev/null || true
  rm -rf "$work/state"
  echo "$1" > "$work/config/zed/settings.json"
  : > "$work/clip"
  tmux_ -f /dev/null new-session -d -x 80 -y 24 \
    "env PATH='$work/bin':\$PATH WAYLAND_DISPLAY=fake XDG_CONFIG_HOME='$work/config' XDG_STATE_HOME='$work/state' $binary '$work/src/$2' 2>'$work/err'; cat '$work/err'; sleep 60"
}

# The text starts in column 6, and there is no buffer line while one file is open.
start '{ "helix_mode": true }' a.txt
expect 'NORMAL | a.txt | 1:1' 'helix starts'
click 11 1; expect '| 2:6' 'a click places the cursor'
click 11 2; expect '| 3:8' 'wide characters take two cells'
click 10 3; expect '| 4:2' 'tabs are taken into account'
click 60 4; expect '| 5:17' 'past the end of a line goes to its end'
sleep 0.5; click 14 5; click 14 5; keys y; copied 'has' 'a double-click selects a word, and y copies it'
mouse 0 6 7 M; mouse 32 9 7 M; mouse 32 10 7 M; mouse 0 10 7 m
keys y; copied 'line' 'a drag selects'
echo -n 'FROM OUTSIDE' > "$work/clip"
click 6 8; keys P; expect 'FROM OUTSIDEline 9' 'P pastes from the system clipboard'
keys u; click 6 9; keys Space p; expect 'FROM OUTSIDE' 'and so does space p'
keys u; keys x Space y; sleep 0.3; grep -q '^line 10 has words' "$work/clip" || fail 'space y copies'; echo 'ok: space y copies'
click 6 0
for _ in 1 2 3; do mouse 65 20 10 M; done
sleep 0.4; [[ $(screen) == '   10 line 10'* ]] || fail 'the wheel scrolls three lines a step'
echo 'ok: the wheel scrolls three lines a step'
expect '| 1:1' 'and leaves the cursor where it was'
click 6 0; expect '| 10:1' 'clicks follow the scrolled text'
for _ in 1 2 3 4 5; do mouse 64 20 10 M; done; expect '  1 line 1 has' 'the wheel stops at the top'

# Pickers and the buffer line
keys Space f; expect '2 files' 'the picker opens'
click 5 2; expect 'other 1' 'a click opens the file it is on'
expect '| b.txt | 1:1' 'the second file is active'
click 3 0; expect '| a.txt |' 'a click on the buffer line switches'
click 10 0; expect '| b.txt |' 'and back'
click 8 3; expect '| 3:3' 'clicks allow for the buffer line'
keys Space f; mouse 65 5 5 M; sleep 0.3; [[ $(screen) == *'> b.txt'* ]] || fail 'the wheel moves through a picker'; echo 'ok: the wheel moves through a picker'
keys Escape; sleep 0.7

# Following
keys Space F; expect 'FOLLOWING' 'following starts'
tmux_ send-keys -l $'\e[O'; sleep 0.1; click 8 4; tmux_ send-keys -l $'\e[I'; sleep 0.4
expect 'FOLLOWING' 'a click that comes just before focus only focuses'
tmux_ send-keys -l $'\e[O'; sleep 0.1; tmux_ send-keys -l $'\e[I'; click 8 4; sleep 0.4
expect 'FOLLOWING' 'and so does one just after'
click 8 4; expect 'stopped following' 'any other click stops following'
keys Space F; expect 'FOLLOWING' 'following again'; mouse 65 8 4 M; expect 'stopped following' 'the wheel stops it too'
keys ':' q Enter; sleep 0.5
[[ $(tmux_ display -p '#{mouse_any_flag}') == 0 ]] || fail 'the mouse is released on exit'; echo 'ok: the mouse is released on exit'

start '{ "vim_mode": true }' a.txt
expect 'NORMAL | a.txt | 1:1' 'vim starts'
mouse 0 6 4 M; mouse 32 8 4 M; mouse 32 10 4 M; mouse 0 10 4 m
expect 'VISUAL' 'a drag starts visual mode'
keys y; sleep 0.3; echo "drag copied: $(cat "$work/clip")"
keys g g y y; copied $'line 1 has words\n' 'yy copies the line'
keys j p; expect '  3 line 1 has words' 'and p pastes it as a line'
echo -n 'OUTSIDE' > "$work/clip"; keys g g '"' + P; expect 'OUTSIDEline 1' 'the + register is the system clipboard'
keys i; click 6 1; tmux_ send-keys -l 'typed '; expect 'typed line 2' 'a click in insert mode keeps typing there'

start '{ "vim_mode": true, "vim": { "use_system_clipboard": "never" } }' a.txt
expect 'NORMAL | a.txt | 1:1' 'vim starts without the system clipboard'
keys y y j p; expect '  3 line 1 has words' 'yanks still paste'
copied '' 'and leave the system clipboard alone'
keys '"' + y y; copied $'line 1 has words\n' 'unless asked with +'

# No clipboard program can be used here, as over ssh.
tmux_ kill-server; sleep 0.2
tmux_ -f /dev/null new-session -d -x 80 -y 24 "env -u WAYLAND_DISPLAY -u DISPLAY XDG_CONFIG_HOME='$work/config' XDG_STATE_HOME='$work/state' $binary '$work/src/b.txt'"
tmux_ set -s set-clipboard on
expect 'NORMAL | b.txt' 'vim starts without clipboard programs'
keys '"' + y y; sleep 0.4
[[ $(tmux_ show-buffer) == 'other 1' ]] || fail 'the terminal is asked to copy'; echo 'ok: the terminal is asked to copy'
keys '"' + p; expect '  2 other 1' 'and pasting uses the last copy'
echo 'all good'
