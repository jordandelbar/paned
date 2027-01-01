#!/usr/bin/env bash
# Saved discussions in files with unsaved edits, on removed lines, and with agents in a terminal.
set -euo pipefail
source "$(dirname "$0")/smoke-lib.sh"
export XDG_RUNTIME_DIR="$work" XDG_CONFIG_HOME="$work/config" XDG_DATA_HOME="$work/data" XDG_STATE_HOME="$work/state"
mkdir -p "$work/config/zed"
echo '{ "vim_mode": true, "enable_language_server": false }' > "$work/config/zed/settings.json"
seq -f 'line %g' 40 > "$work/a.txt"; seq -f 'other %g' 9 > "$work/b.txt"
start() { # start <argument...>
  stop
  tmux_ -f /dev/null new-session -d -x 90 -y 24 -c "$work" \
    "env -u HC_TERMINAL_ID $binary $* 2>'$work/err'; cat '$work/err'; echo QUIT; sleep 60"
  tmux_ set -s set-clipboard on
}
open() { start a.txt; expect 'NORMAL | a.txt' 'opens'; }
tmux_buffer() { tmux_ show-buffer 2>/dev/null; }
ask() { # ask <question> [answer]
  keys Space q; type_ "$1"; keys Enter; expect 'question copied' "asks $1"
  eventually "[[ \$(tmux_buffer) == *'Question: $1'* ]]" 'it is on the clipboard'
  [[ -z ${2:-} ]] || {
    "${PANED_TEST_BINARY:-$paned}" reply "$(tmux_buffer | sed -n '1s/^\[Paned question \(.*\)\]$/\1/p')" "$2"
    expect "│ ${2//\*/}" 'the answer is shown'
  }
}
# Unsaved edits only come back once their file is open, and the discussion is about one of those lines.
keep() { eventually "grep -qF 'line 4\\ntyped\\n' '$work'/state/paned/*.json" "$1"; }
fresh() { stop; rm -rf "$work/state"; }
fresh; seq -f 'line %g' 40 > "$work/a.txt"; open
keys 5 G O; type_ 'typed'; keys Escape; ask 'Why typed?' 'On purpose.'
keys Space m; type_ 'about it'; keys Enter; expect '1 comment to send' 'with a comment'
eventually "grep -q 'about it' '$work'/state/paned/*.json && grep -q '\"unsaved\"' '$work'/state/paned/*.json" 'saved with the edits'
start b.txt; expect 'b.txt | 1:1' 'opens another file first'
keys 2 G; ask 'Other?' 'So that it is saved again.'
keys ':'; type_ 'e a.txt'; keys Enter
expect 'typed  💬 about it  💭 Agent answered' 'both are still on the line'
start b.txt; expect 'b.txt | 2:1' 'opens the other file again'
keys Space t; expect '[discussions]' 'the page with all of them'; keys ']' q; expect 'typed  💬 about it  💭 Agent answered' 'has the line too'; sleep 0.8
# The page with the open ones must not take the edits of a file that it does not show.
start b.txt; expect 'b.txt | 2:1' 'opens the other file once more'
keys Space M; expect '1 comment copied' 'sends the comment from there'
eventually "[[ \$(tmux_buffer) == *\$'a.txt:5\n\`\`\`\ntyped\n'* ]]" 'with the line as it was edited'
keys ':' q Enter; expect 'unsaved changes in a.txt' 'and the file is open now'
sleep 0.8; keep 'with its edits still saved'
start a.txt; expect 'typed  ✓ resolved' 'the file with the edits'; keys 5 G Space A; expect 'archived' 'archives its discussion'
sleep 0.8; start b.txt; expect 'b.txt | 2:1' 'opens the other file'
keys Space t; expect '1 archived not shown' 'the page without the archived one'; sleep 0.8
keys ':' q Enter; expect QUIT 'quits'; keep 'the edits are still saved'
start b.txt; expect 'b.txt | 2:1' 'opens it again'
keys ':'; type_ archived; keys Enter; expect '[archived' 'the page with the archived one'
expect '│ On purpose.' 'on its line'; keys ':' q Enter; expect 'unsaved changes in a.txt' 'has the edits'
# A new file that was never written.
fresh; start b.txt; expect 'b.txt | 1:1' 'starts afresh'
keys ':'; type_ 'e new.txt'; keys Enter; expect 'new.txt' 'a new file'
keys i; type_ 'brand new'; keys Escape; ask 'Why new?' 'It was missing.'
keys Space m; type_ 'name it'; keys Enter; expect '1 comment to send' 'with a comment'
eventually "grep -q 'name it' '$work'/state/paned/*.json && grep -q '\"unsaved\"' '$work'/state/paned/*.json" 'saved with its text'
start b.txt; expect 'b.txt | 1:1' 'another file first'; expect '💬 1 💭 1' 'and the new file is not gone'
[[ ! -e $work/new.txt ]] || fail 'the new file was created'
start .; expect 'brand new  💬 name it  💭 Agent answered' 'and both are back in the project'
# A removed line, which only a page with the changes shows.
fresh; project=$work/project; git init -q -b main "$project"; seq -f 'one %g' 9 > "$project/a.txt"; commit_all "$project"
sed -i '5s/.*/new five/' "$project/a.txt"
changes() {
  stop
  tmux_ -f /dev/null new-session -d -x 90 -y 24 -c "$project" \
    "env -u HC_TERMINAL_ID $binary a.txt 2>'$work/err'; cat '$work/err'; echo QUIT; sleep 60"
  tmux_ set -s set-clipboard on; expect 'NORMAL | a.txt' 'opens the repository'
}
all_changes() { eventually '[[ $(screen) == *"[all changes]"* ]] || { keys Space G; sleep 0.3; false; }' 'shows the changes'; }
changes; all_changes; keys g g ']' c k; ask 'Why gone?' 'It was old.'
eventually "grep -q 'It was old' '$work'/state/paned/*.json" 'is saved'
changes; expect 'new five  💭 Agent answered' 'in the file it is beside what replaced the line'
# The diff loads later, and has the removed line without showing it. The second key is only drawn after
# paned looked for that line.
expect '▎   5 new five' 'its diff is there'
keys j; expect 'a.txt | 2:1' 'a key'; keys j; expect 'a.txt | 3:1' 'and another one'
expect 'new five  💭 Agent answered' 'it stays beside what replaced the line' 10
all_changes; expect 'one 5  💭 Agent answered' 'and on the page with the removed line again'
without 'new five  💭' 'and not on the new one'
keys ':'; type_ 'e a.txt'; keys Enter; expect 'NORMAL | a.txt' 'goes back to the file'
expect 'new five  💭 Agent answered' 'it is beside what replaced the line again'
# Terminal agents, where a restart can give another one the same address.
fresh; mkdir "$work/bin"; export PATH="$work/bin:$PATH"
cat > "$work/bin/hc" <<'F'
#!/bin/sh
case "$1" in
  get) echo '{"labels":{"herdr.tab":"T"}}';;
  ls) echo '{"terminals":[{"address":"t2","agent":"'"$(cat "$XDG_RUNTIME_DIR/agent")"'","status":"idle"}]}';;
  send) printf '%s\n' "$3" > "$XDG_RUNTIME_DIR/message";;
esac
F
printf '#!/bin/sh\nexec sleep 60\n' > "$work/bin/codex"; chmod +x "$work/bin/"*
herdr() {
  stop
  tmux_ -f /dev/null new-session -d -x 90 -y 24 -c "$work" \
    "env HC_TERMINAL_ID=t1 $binary a.txt 2>'$work/err'; cat '$work/err'; echo QUIT; sleep 60"
  expect 'NORMAL | a.txt' 'opens in herdr'
}
echo amp > "$work/agent"; herdr
keys 3 G Space q; type_ 'Secret?'; keys Enter; expect 'choose who gets the question' 'asks Amp'; keys Enter
expect 'asked Amp' 'which gets it'
"${PANED_TEST_BINARY:-$paned}" reply "$(sed -n '1s/^\[Paned question \(.*\)\]$/\1/p' "$work/message")" 'Yes.'
expect '💭 Amp answered' 'and answers'; keys ':' q Enter; expect QUIT 'quits'
rm "$work/message"; echo mu > "$work/agent"; herdr
expect '💭 Amp answered' 'still has the name'
keys 3 G Space q; type_ 'More?'; keys Enter; expect 'Mu t2' 'asks who gets the follow-up'
[[ ! -e $work/message ]] || fail 'another agent got the history'
keys Escape; keys Space q; expect ': More?' 'not sent yet'; keys C-u Enter
expect 'unsent question removed' 'taken back'; expect '💭 Amp answered' 'which leaves the name'
# One from tmux has a process, which herdr does not check.
keys ':' q Enter; expect QUIT 'quits'
sed -i 's/"process": null/"process": 123/' "$work"/state/paned/*.json; herdr
keys 3 G Space q; type_ 'More?'; keys Enter; expect 'Mu t2' 'asks that for one from tmux too'
[[ ! -e $work/message ]] || fail 'another agent got the history'
keys Enter; expect 'asked Mu' 'and sends it there'
# Closed while a follow-up waits.
keys ':' q '!' Enter; expect QUIT 'quits'; herdr; expect '💭 unsent' 'it is unsent'
keys 3 G Space q C-u Enter; expect 'unsent question removed' 'taken back'; expect '💭 Mu answered' 'with the name of the last agent'
# The agent of a question that waits is saved as well.
echo codex > "$work/agent"; keys 9 G Space q; type_ 'Slow?'; keys Enter
expect 'waiting for Codex' 'asks Codex'
eventually "grep -q '\"name\": \"codex\"' '$work'/state/paned/*.json" 'which is saved right away'
# A promise to keep the question has to be true.
chmod -w "$work/state/paned"; keys 1 2 G Space q; type_ 'Kept?'; keys Enter; expect '│ Kept?' 'asks another one'
keys ':' q Enter; expect ':q! quits anyway' 'does not say that it is kept'
without 'keeps the question' 'as it is not saved'
for line in 3 9 12; do keys $line G Space Q; done; sleep 0.3
keys ':' q Enter; expect ':q! quits anyway' 'nor quits once all are resolved'
chmod +w "$work/state/paned"; keys ':' q Enter; expect QUIT 'quits once it is saved'
echo 'all good'
