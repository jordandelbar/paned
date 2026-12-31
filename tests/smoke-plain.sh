#!/usr/bin/env bash
set -euo pipefail
source "$(dirname "$0")/smoke-lib.sh"
export XDG_CONFIG_HOME="$work/config" XDG_DATA_HOME="$work/data" XDG_STATE_HOME="$work/state"
project=$work/project
mkdir -p "$work/config/zed" "$project"
git() { command git -C "$project" -c user.name=t -c user.email=t@t "$@"; }
start() {
  stop
  tmux_ -f /dev/null new-session -d -x 90 -y 30 -c "$project" "env -u HC_TERMINAL_ID $binary $1 2>'$work/err'; cat '$work/err'; echo QUIT; sleep 60"
}
staged() { git diff --cached --name-only; }
wait_for() { for _ in $(seq 50); do eval "$1" && { echo "ok: $2"; return; }; sleep 0.1; done; screen; echo "FAILED: $2"; exit 1; }
echo '{ "enable_language_server": false }' >"$work/config/zed/settings.json"
git init -q
seq -f 'line %g' 40 >"$project/a.txt"; printf 'fn main() {\n    let one = 1;\n}\n' >"$project/b.rs"
git add . && git commit -qm one
sed -i '5s/.*/changed/' "$project/a.txt"; sed -i '2s/one/two/' "$project/b.rs"

start ''; expect '                          alt-f' 'the welcome screen has the keys for plain mode'
expect 'ctrl-s, ctrl-q' 'for saving and quitting too'
keys M-f; expect '2 files' 'alt-f finds files'; type_ 'a.txt'; sleep 0.4; keys Enter
expect $'\n a.txt | 1:1' 'opens one, without a mode in the bottom bar'
type_ 'dd :w /x '; expect 'dd :w /x line 1' 'typing is just typing'
keys C-s; expect ' saved' 'ctrl-s saves'; grep -qF 'dd :w /x line 1' "$project/a.txt"; echo 'ok: it is in the file'
keys C-z; expect '    1 line 1' 'ctrl-z undoes'; keys C-s; expect ' saved' 'saves again'
keys Home S-Right S-Right BSpace; expect '1 ne 1' 'shift and arrows select, backspace deletes'
keys C-z; expect '    1 line 1' 'undone'
tmux_ set-buffer 'pasted '; tmux_ paste-buffer -p; expect 'pasted ' 'pasting works'; keys C-z
keys C-f; type_ 'line 2'; expect '/line 2' 'ctrl-f searches'; keys Enter; expect ' | match 1 of 11' 'and selects what it finds'
keys F3; expect 'match 2 of 11' 'f3 goes on'; keys F4; expect 'match 1 of 11' 'f4 goes back'
keys Escape; without 'match' 'escape hides the matches'
keys C-g; type_ '30'; keys Enter; expect ' | 30:1' 'ctrl-g goes to a line'
keys C-h; type_ 'line 30/thirty/'; keys Enter; expect '30 thirty' 'ctrl-h replaces'; keys C-z
keys C-_; expect 'a.txt' 'ctrl-/ does no harm where there are no comments'
type_ 'x'; keys C-q; expect 'unsaved changes in a.txt (ctrl-g q! discards them)' 'ctrl-q protects edits'; keys C-z C-s; expect ' saved' 'saved'
keys M-g; expect 'b.rs' 'alt-g lists changes, right away'; keys Escape
keys C-Home M-.; expect ' | 5:1' 'alt-. goes to the next change'
keys M-y; wait_for '[[ $(staged) == a.txt ]]' 'alt-y stages it'
keys C-Home M-. M-Y; wait_for '[[ -z $(staged) ]]' 'alt-Y unstages it'
keys M-G; expect '[all changes] | a.txt' 'alt-G shows all changes'
keys M-. M-m; type_ 'why?'; keys Enter; expect 'changed  💬 why?' 'alt-m comments'; expect '(alt-M)' 'and says how to send'
keys C-f; type_ 'let one'; keys Enter; expect 'match 1 of 1' 'ctrl-f searches the page, also removed lines'; keys C-Home M-.
keys M-Enter; expect $'\n a.txt | 5:1' 'alt-enter opens the file'; keys C-o; expect '[all changes] | a.txt' 'ctrl-o goes back'
keys M-.; type_ 'on page '; keys C-s; expect ' saved' 'edits on the page'; wait_for "grep -q 'on page' '$project'/*" 'are saved'
keys M-b; expect 'a.txt' 'alt-b switches files'; keys Escape
keys C-w; without '[all changes]' 'ctrl-w closes a tab'
keys M-p; type_ 'let two'; keys Enter; expect '[search results] | b.rs' 'alt-p searches the project'; keys M-Enter; expect $'\n b.rs' 'and opens the match'
keys C-_; expect '// on page' 'ctrl-/ comments a line out'; keys C-_ C-s; expect ' saved' 'and back in'
keys M-F; expect 'FOLLOWING' 'alt-F follows'; sleep 0.5; type_ 'q'; expect 'stopped following (alt-F resumes)' 'a key stops it'
without 'q ' 'without being typed'
keys C-k; expect '╭' 'the key hints work'; keys Escape
echo '{ "helix_mode": true, "enable_language_server": false }' >"$work/config/zed/settings.json"
expect 'NORMAL' 'turning helix mode on works while it runs'
keys Space M; expect 'copied instead' 'with its own keys'
echo '{ "vim_mode": false, "enable_language_server": false }' >"$work/config/zed/settings.json"; sleep 1.6; without 'NORMAL' 'and off again'
keys C-q; expect QUIT 'ctrl-q quits'
echo 'all good'
