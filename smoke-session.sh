#!/usr/bin/env bash
# Symbols, :s, the welcome screen, and what comes back after quitting.
set -euo pipefail
unset WAYLAND_DISPLAY DISPLAY HC_TERMINAL_ID
cd "$(dirname "$0")"
binary=$PWD/target/debug/zedlib
work=$(mktemp -d)
session=zedlib-session-$$
tmux_() { tmux -L "$session" "$@"; }
trap 'tmux_ kill-server 2>/dev/null || true; rm -rf "$work"' EXIT
export XDG_CONFIG_HOME="$work/config" XDG_DATA_HOME="$work/data" XDG_STATE_HOME="$work/state"
screen() { tmux_ capture-pane -p "$@"; }
keys() { for key in "$@"; do tmux_ send-keys "$key"; sleep 0.08; done; }
fail() { echo "FAILED: $1"; screen; cat "$work/err"; exit 1; }
expect() {
  for _ in $(seq 80); do [[ $(screen) == *"$1"* ]] && { echo "ok: $2"; return; }; sleep 0.1; done
  fail "$2 (no '$1')"
}
without() { sleep 0.4; [[ $(screen) != *"$1"* ]] || fail "$2"; echo "ok: $2"; }
command_() { keys ':'; tmux_ send-keys -l "$1"; keys Enter; }
start() { # start <argument...>
  tmux_ kill-server 2>/dev/null || true
  tmux_ -f /dev/null new-session -d -x 80 -y 24 -c "$work/project" "$binary $* 2>'$work/err'; cat '$work/err'; echo QUIT; sleep 60"
}
mkdir -p "$work/config/zed" "$work/project/src" "$work/project/.git"
rm -r "$work/project/.git"; git init -q "$work/project"
echo '{ "helix_mode": true }' >"$work/config/zed/settings.json"
{ echo 'struct Shelf {'; echo '    size: u32,'; echo '}'; echo; echo 'impl Shelf {'; echo '    fn grow(&mut self) {}'
  echo '    fn shrink(&mut self) {}'; echo '}'; seq -f '// filler %g' 40; echo 'fn at_the_end() {}'; } >"$work/project/src/shelf.rs"
printf 'red car red\nred bus\nblue car\nRED van\n' >"$work/project/colors.txt"

start src/shelf.rs
expect 'NORMAL | src/shelf.rs' 'opens'
keys 6 G Space s
expect '6 symbols' 'space s lists the symbols'
expect '│   fn grow ' 'over the code'
expect '│ Search symbols ' 'with room to type'
[[ $(screen -e) =~ │[^│]*38\;2\;([0-9;]+)mfn[^│]*38\;2\;([0-9;]+)mgrow && ${BASH_REMATCH[1]} != "${BASH_REMATCH[2]}" ]] || fail 'in color'
echo 'ok: in color'
tmux_ send-keys -l 'end'; expect '49 fn at_the_end' 'the code moves to the selected symbol'
expect '1 symbols' 'which typing narrows down'
backgrounds=$(screen -e | grep -E '  (49|50) ' | grep -oE '48;2;[0-9;]+m' | sort -u | wc -l)
[[ $backgrounds == 2 ]] || fail 'and highlights only that'; echo 'ok: and highlights only that'
keys Escape; expect '    1 struct Shelf {' 'esc goes back'
expect 'src/shelf.rs | 6:1' 'and leaves the cursor alone'
keys Space s; tmux_ send-keys -l 'end'; sleep 0.3; keys Enter
expect 'src/shelf.rs | 49:4' 'enter goes to one'
without 'Search symbols' 'and closes the list'

start colors.txt
expect 'red car red' 'opens a text file'
keys Space s; expect 'no symbols in this file' 'text has no symbols'
command_ 's/red/green/'
expect '1 green car red' ':s replaces the first match on the line'
expect '1 replaced on 1 line' 'and says so'
expect '2 red bus' 'and leaves other lines alone'
command_ '%s/red/pink/g'
expect '1 green car pink' ':%s replaces in the whole file'
expect '4 pink van' 'in any case, as / does'
expect '3 replaced on 3 lines' 'and counts the lines'
keys u; expect '4 RED van' 'one undo takes back all of it'
expect '1 green car red' 'and nothing else'
command_ '2,3s/(\w+) (\w+)/\2 \1/'
expect '2 bus red' 'groups can swap places'
expect '3 car blue' 'on the given lines'
expect '1 green car red' 'only'
keys g g x x; command_ 's/^/- /'
expect '1 - green car red' 'without a range it uses the selected lines'
expect '2 - bus red' 'all of them'
expect '    3 car blue' 'and no others'
command_ 's/(/x/'; expect 'bad pattern' 'a bad pattern is explained'
command_ 's/nowhere/x/'; expect 'not found: nowhere' 'and so is a missing one'
keys ':' q '!' Enter; expect QUIT 'quits'

# The welcome screen and sessions.
saved() { cat "$work"/state/zedlib/*project.json; }
rm -rf "$work/state"
start
expect 'Find a file ' 'without a file there is a welcome screen'
[[ $(tmux_ display-message -p '#{pane_title}') == Zedlib ]] || fail 'names its pane'; echo 'ok: names its pane'
expect 'space f' 'with keys to press'
keys Space f; expect 'files' 'which work'
tmux_ send-keys -l 'shelf'; sleep 0.4; keys Enter; expect 'src/shelf.rs | 1:1' 'opens a file'
without 'Find a file' 'the welcome screen is gone'
command_ 30; expect '30:1' 'moves the cursor'
keys Space m; tmux_ send-keys -l 'why filler'; keys Enter; expect '💬 1' 'comments'
sleep 0.5; [[ $(saved) == *'why filler'* ]] || fail 'comments are saved at once'; echo 'ok: comments are saved at once'
[[ $(stat -c %a "$work"/state/zedlib/*project.json) == 600 ]] || fail 'privately'; echo 'ok: privately'
keys Space f; sleep 0.3; tmux_ send-keys -l 'colors'; sleep 0.4; keys Enter; expect 'colors.txt | 1:1' 'opens another'
keys j j; expect '3:1' 'moves there too'
keys ':' q Enter; expect QUIT 'quits'
sed -i '1i // new first line\n// and second' "$work/project/src/shelf.rs"
start
expect 'NORMAL | colors.txt | 3:1' 'the last file comes back, with its cursor'
expect 'shelf.rs' 'the other one too'
keys g p; expect 'src/shelf.rs | 30:1' 'with its own cursor'
expect 'filler 22  💬 why filler' 'the comment follows its line, which moved while closed'
command_ q; expect QUIT 'quits again'

start colors.txt
expect 'colors.txt | 3:1' 'a single file opens where it was left'
without 'shelf.rs' 'without the others'
expect '💬 1' 'comments are still there to send'
command_ q; expect QUIT 'quits'
printf 'message\n' >"$work/project/.git/COMMIT_EDITMSG"
start .git/COMMIT_EDITMSG
expect 'COMMIT_EDITMSG' 'edits a commit message'; command_ q; expect QUIT 'quits'
[[ $(saved) != *COMMIT_EDITMSG* ]] || fail 'which is not remembered'; echo 'ok: which is not remembered'
rm "$work/project/colors.txt"
start
expect 'src/shelf.rs | 30:1' 'the rest of the session is intact, without a deleted file'
[[ ! -e $work/project/colors.txt ]] || fail 'which stays deleted'; echo 'ok: which stays deleted'
command_ bc; expect 'Find a file' 'closing the last file shows the welcome screen'
keys i; tmux_ send-keys -l 'typed'; expect 'typed' 'typing there starts a new text'
keys Escape; command_ 'q!'; expect QUIT 'quits'
printf '{ broken' >"$(command ls "$work"/state/zedlib/*project.json)"
start; expect 'saved session ignored' 'a damaged session is reported, not fatal'
echo 'all good'
