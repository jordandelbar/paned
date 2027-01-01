#!/usr/bin/env bash
# Stand-ins for the clipboard programs keep the real clipboard out of it.
set -euo pipefail
source "$(dirname "$0")/smoke-lib.sh"
fail() { echo "FAILED: $1"; echo "clipboard: $(cat "$work/clip" 2>/dev/null)"; screen; exit 1; }
copied() {
  for _ in $(seq 30); do [[ $(cat "$work/clip"; echo .) == "$1." ]] && { echo "ok: $2"; return; }; sleep 0.1; done
  fail "$2"
}

mkdir -p "$work/bin" "$work/config/zed" "$work/src"
cat > "$work/bin/wl-copy" <<F
#!/bin/sh
case "\$*" in *--primary*) cat > '$work/primary';; *) cat > '$work/clip';; esac
F
cat > "$work/bin/wl-paste" <<F
#!/bin/sh
case "\$*" in *--primary*) cat '$work/primary';; *) cat '$work/clip';; esac
F
cp "$work/bin/wl-copy" "$work/bin/pbcopy"; cp "$work/bin/wl-paste" "$work/bin/pbpaste"
chmod +x "$work/bin/"*
seq -f 'line %g has words' 99 > "$work/src/a.txt"
sed -i '3s/.*/日本 wide text/; 4s/.*/\ttabbed text/' "$work/src/a.txt"
seq -f 'other %g' 9 > "$work/src/b.txt"
# Otherwise a repository around the temporary folder would be the project.
git init -q "$work/src"
start() { # start <settings> <file or folder>
  stop
  rm -rf "$work/state"
  echo "$1" > "$work/config/zed/settings.json"
  : > "$work/clip"
  tmux_ -f /dev/null new-session -d -x 80 -y 24 \
    "env PATH='$work/bin':\$PATH WAYLAND_DISPLAY=fake XDG_CONFIG_HOME='$work/config' XDG_STATE_HOME='$work/state' $binary '$work/src/$2' 2>'$work/err'; cat '$work/err'; sleep 60"
}

# The text starts in column 6, and there is no buffer line while one file is open.
start '{ "helix_mode": true, "enable_language_server": false }' a.txt
expect 'NORMAL | a.txt | 1:1' 'helix starts'
click 11 1; expect '| 2:6' 'a click places the cursor'
click 11 2; expect '| 3:8' 'wide characters take two cells'
click 10 3; expect '| 4:2' 'tabs are taken into account'
click 60 4; expect '| 5:17' 'past the end of a line goes to its end'
# At once, as a slow machine takes too long between two calls to tmux.
sleep 0.5; type_ "$(click_event 14 5; click_event 14 5)"; sleep 0.1; keys y; copied 'has' 'a double-click selects a word, and y copies it'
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

keys Space f; expect '2 files' 'the picker opens'
click 5 4; expect 'other 1' 'a click opens the file it is on'
keys Space f; expect '2 files' 'the picker opens again'; click 5 23; without '2 files' 'a click outside of it closes it'
expect '| b.txt | 1:1' 'the second file is active'
click 3 0; expect '| a.txt |' 'a click on the buffer line switches'
click 10 0; expect '| b.txt |' 'and back'
click 8 3; expect '| 3:3' 'clicks allow for the buffer line'
keys Space f; expect '2 files' 'the picker opens over two tabs'
click 1 5; click 78 5; sleep 0.3; expect '2 files' 'a click on its border does nothing'
tmux_ resize-window -x 80 -y 4; expect '> a.txt' 'a short pane still shows the selection'
keys Down; expect '> b.txt' 'and the next one'; keys Up; expect '> a.txt' 'and back'
click 5 2; expect '| a.txt |' 'and a click there opens it'
tmux_ resize-window -x 80 -y 24; keys Space f; expect '2 files' 'the picker opens again'
for columns in 7 6 5 4 3 2; do tmux_ resize-window -x $columns -y 24; sleep 0.2; done
for rows in 3 2; do tmux_ resize-window -x 6 -y $rows; sleep 0.2; done
tmux_ resize-window -x 80 -y 24; expect '2 files' 'a tiny pane does not stop it'; keys Escape; sleep 0.7
keys Space f; mouse 65 5 5 M; sleep 0.3; [[ $(screen) == *'> b.txt'* ]] || fail 'the wheel moves through a picker'; echo 'ok: the wheel moves through a picker'
keys Escape; sleep 0.7

keys Space F; expect 'FOLLOWING' 'following starts'
type_ $'\e[O'; sleep 0.1; click 8 4; type_ $'\e[I'; sleep 0.4
expect 'FOLLOWING' 'a click that comes just before focus only focuses'
type_ $'\e[O'; sleep 0.1; type_ $'\e[I'"$(click_event 8 4)"; sleep 0.4
expect 'FOLLOWING' 'and so does one just after'
click 8 4; expect 'stopped following' 'any other click stops following'
keys Space F; expect 'FOLLOWING' 'following again'; mouse 65 8 4 M; expect 'stopped following' 'the wheel stops it too'
keys ':' q Enter; sleep 0.5
[[ $(tmux_ display -p '#{mouse_any_flag}') == 0 ]] || fail 'the mouse is released on exit'; echo 'ok: the mouse is released on exit'

start '{ "vim_mode": true, "enable_language_server": false }' a.txt
expect 'NORMAL | a.txt | 1:1' 'vim starts'
mouse 0 6 4 M; mouse 32 8 4 M; mouse 32 10 4 M; mouse 0 10 4 m
expect 'VISUAL' 'a drag starts visual mode'
keys y; sleep 0.3; echo "drag copied: $(cat "$work/clip")"
keys g g y y; copied $'line 1 has words\n' 'yy copies the line'
keys j p; expect '  3 line 1 has words' 'and p pastes it as a line'
echo -n 'OUTSIDE' > "$work/clip"; keys g g '"' + P; expect 'OUTSIDEline 1' 'the + register is the system clipboard'
keys i; click 6 1; type_ 'typed '; expect 'typed line 2' 'a click in insert mode keeps typing there'

start '{ "vim_mode": true, "enable_language_server": false, "vim": { "use_system_clipboard": "never" } }' a.txt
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
