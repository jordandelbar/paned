#!/usr/bin/env bash
# Comments that take a discussion along, and long ones that need more than one line.
set -euo pipefail
source "$(dirname "$0")/smoke-lib.sh"
export XDG_RUNTIME_DIR="$work" XDG_CONFIG_HOME="$work/config" XDG_DATA_HOME="$work/data" XDG_STATE_HOME="$work/state"
export PATH="$work/bin:$PATH" HC_TERMINAL_ID=t1
mkdir -p "$work/bin" "$work/config/zed"
echo '{ "vim_mode": true, "enable_language_server": false }' > "$work/config/zed/settings.json"
seq -f 'line %g' 40 > "$work/a.txt"
# Amp only answers in its terminal, so the test can answer for it.
cat > "$work/bin/hc" <<'F'
#!/bin/sh
case "$1" in
  get) echo '{"labels":{"herdr.tab":"T"}}';;
  ls) two=
      if [ -e "$XDG_RUNTIME_DIR/two" ]; then two=',{"address":"t3","agent":"mu","status":"idle","cwd":"'"$XDG_RUNTIME_DIR"'"}'; fi
      echo '{"terminals":[{"address":"t2","agent":"amp","status":"idle","cwd":"'"$XDG_RUNTIME_DIR"'"}'"$two"']}';;
  send)
    if [ -e "$XDG_RUNTIME_DIR/blocked" ]; then echo busy >&2; exit 1; fi
    printf '%s\n' "$3" > "$XDG_RUNTIME_DIR/message";;
esac
F
chmod +x "$work/bin/hc"
start() {
  stop
  tmux_ -f /dev/null new-session -d -x 80 -y 24 -c "$work" \
    "$binary a.txt 2>'$work/err'; cat '$work/err'; echo QUIT; sleep 60"
  expect 'NORMAL | a.txt' 'opens'
}
ask() { # ask <question> <answer>
  rm -f "$work/message"
  keys Space q; type_ "$1"; keys Enter
  # A follow-up goes to the same agent.
  [[ ${3:-} == again ]] || { expect 'choose who gets the question' "asks $1"; keys Enter; }
  eventually '[[ -s $work/message ]]' 'it arrives'
  "${PANED_TEST_BINARY:-$paned}" reply "$(sed -n '1s/^\[Paned question \(.*\)\]$/\1/p' "$work/message")" "$2"
  expect "│ ${2%%$'\n'*}" 'the answer is shown'
}
# The same text can also be beside the code.
prompt() { eventually "[[ \$(screen | tail -1) == '💬 $1'* ]]" "$2"; }
sent() { eventually "[[ \$(cat '$work/message') == *'$1'* ]]" "$2"; }
start
keys j V j j; ask 'Why these?' 'To be safe.'; keys Escape
keys Space m; expect '💬 with discussion (tab: without): ' 'a comment takes the discussion along'
expect '│ To be safe.' 'which stays in view'
keys Tab; expect '💬 without discussion (tab: with): ' 'tab leaves it out'
keys Tab; expect '💬 with discussion' 'and takes it along again'
type_ 'drop them'; keys Enter; expect 'line 4  💬 drop them' 'the comment is on the last line'
touch "$work/blocked"; keys Space M; expect 'comments not sent: busy' 'a failed send'
without 'resolved' 'resolves nothing'
rm "$work/blocked"; keys Space M; expect 'sent 1 comment' 'sends it'
expect '✓ resolved' 'and resolves the discussion'
diff "$work/message" - <<'M' || fail 'the message'
Comments on the code:

a.txt:2-4
```
line 2
line 3
line 4
```
Earlier discussion, for background only:
You: Why these?
Amp: To be safe.
Comment: drop them
M
echo 'ok: with the lines, the discussion and the comment'
keys Space m; expect '💬' 'on a resolved one'; without 'discussion (tab' 'there is nothing to take along'; keys Escape

keys 1 0 G; ask 'Why ten?' 'No idea.'
keys Space m Tab; type_ 'alone'; keys Enter; expect '1 comment to send' 'writes one without it'
keys Space m; expect '💬 without discussion (tab: with): alone' 'which is remembered'; keys Escape
keys Space M; sent 'Comment: alone' 'sends it'
[[ $(cat "$work/message") != *'No idea.'* ]] || fail 'the discussion was sent'
expect 'line 10  💭 Amp answered' 'and the discussion stays open'

keys Space m; type_ 'later'; keys Enter; expect '1 comment to send' 'a comment'
ask 'Sure?' 'Yes.' again
keys Space M; sent 'No idea.' 'has the discussion from when it was written'
[[ $(cat "$work/message") != *'Sure?'* ]] || fail 'the follow-up was sent'
[[ $(screen) != *'💭 Amp answered'* ]] && fail 'one with a follow-up was resolved'
echo 'ok: one with a follow-up stays open'

keys Space m; type_ 'kept'; keys Enter; expect '1 comment to send' 'another comment'
keys ':' q '!' Enter; expect QUIT 'quits'
start; expect '💬 kept' 'it comes back'
keys Space m; expect '💬 with discussion (tab: without): kept' 'still with the discussion'; keys Enter
keys Space M; sent $'Amp: Yes.\nComment: kept' 'and sends it'

# At the bottom of the screen, where the prompt could cover the line.
keys g g 2 2 G
expect '   22 line 22' 'the last line in view'
keys Space m; type_ "$(printf 'word %.0s' {1..40})end"
expect 'word end' 'shows the end of a long comment'
[[ $(screen | grep -c word) == 3 ]] || fail 'on three lines'; echo 'ok: on three lines'
expect '💬 word word' 'and its start'
expect ' line 22' 'without covering the line'
type_ "$(printf ' more%.0s' {1..300})"; type_ ' last'; expect 'more last' 'a very long one shows its end'
[[ $(screen | grep -c more) == 11 && $(screen) == *'💬 …'* ]] || fail 'on half of the screen'; echo 'ok: on half of the screen, with its label'
expect ' line 22' 'with the line still there'
keys Escape; expect 'NORMAL | a.txt' 'and the bar shrinks again'
[[ $(screen | grep -c ' line ') == 23 ]] || fail 'rows are missing'; echo 'ok: and the bar shrinks again'

# A comment on lines 2 to 4, with a discussion inside it.
start() { # again, without what is left from before
  stop; rm -rf "$work/state"
  tmux_ -f /dev/null new-session -d -x 80 -y 24 -c "$work" \
    "$binary a.txt 2>'$work/err'; cat '$work/err'; echo QUIT; sleep 60"
  expect 'NORMAL | a.txt' 'starts afresh'
}
start
keys 3 G; ask 'Inner?' 'Inner answer.'
keys 2 G V j j; ask 'Outer?' 'Outer answer.'; keys Escape
keys Space m; type_ 'change it'; keys Enter; expect '1 comment to send' 'a comment on the outer discussion'
keys 3 G; expect '│ Inner answer.' 'the other discussion'
keys Space m; expect '(tab: without): change it' 'opens from inside'
expect '│ Outer answer.' 'with its own discussion in the box'; without '│ Inner answer.' 'and not the one at the cursor'
type_ ' now'; keys Enter; keys Space M; sent 'Comment: change it now' 'sends it'
[[ $(cat "$work/message") == *'Outer answer.'* && $(cat "$work/message") != *'Inner answer.'* ]] || fail 'the wrong discussion was sent'
keys g g; expect 'line 3  💭 Amp answered' 'the inner one stays open'; expect 'line 4  ✓ resolved' 'and the outer one is resolved'

# The box of a long answer says which keys scroll it, and the label stays in view.
keys 1 0 G; ask 'Long?' "$(seq -f $'a longer point %g\n' 30)"
keys Space m; expect ' ctrl-' 'without a text, the keys are the usual ones'
type_ 'draft'; expect ' pgdn ↓ ' 'with one, ctrl-u is for the text'
keys NPage; expect 'pg' 'page down'; keys PPage; expect ': draft' 'and page up leave it alone'
keys C-u; expect ' ctrl-' 'which ctrl-u clears'; without ': draft' 'completely'
type_ "$(printf 'more %.0s' {1..300})"
expect '💬 with discussion (tab: without): …' 'a very long comment still says what tab has chosen'
keys Tab; expect '💬 without discussion (tab: with): …' 'also after tab'; keys Escape

# An archived discussion and an open one on the same line.
start
keys 5 G; ask 'Old?' 'Old answer.'; keys Space A; expect 'archived' 'archives it'
# Amp has answered here, so this has to go to another agent.
touch "$work/two"; keys Space q Tab; expect 'another agent' 'asks another one'
rm "$work/message"; type_ 'Open?'; keys Enter
eventually '[[ -s $work/message ]] || { keys Enter; false; }' 'it arrives'
"${PANED_TEST_BINARY:-$paned}" reply "$(sed -n '1s/^\[Paned question \(.*\)\]$/\1/p' "$work/message")" 'Open answer.'
expect '│ Open answer.' 'the open one'
keys ':'; type_ archived; keys Enter; expect '[archived' 'the page with the archived one'
keys ']' q; expect '│ Old answer.' 'shows it'
keys Space m; without 'discussion (tab' 'a comment there does not offer the hidden one'
type_ 'from the archive'; keys Enter; keys Space M; expect 'choose' 'asks who gets it'; keys Enter
sent 'from the archive' 'sends it'
[[ $(cat "$work/message") != *'Open answer.'* ]] || fail 'the hidden discussion was sent'
keys ':'; type_ 'e a.txt'; keys Enter; expect '💭 Mu answered' 'and the hidden one stays open'

# A follow-up that failed and is taken back leaves the discussion as it was.
rm "$work/two"; start
keys 5 G; ask 'Why five?' 'Five is enough.'; keys Escape
keys Space m; type_ 'use six'; keys Enter; expect '1 comment to send' 'a comment on a discussion'
touch "$work/blocked"; keys Space q; type_ 'Really?'; keys Enter; expect 'question failed: busy' 'a follow-up fails'
rm "$work/blocked"; keys Space q; expect 'Really?' 'is kept'; keys C-u Enter; expect 'unsent question removed' 'and is taken back'
keys Space M; sent 'Comment: use six' 'the comment is sent'
expect 'line 5  ✓ resolved' 'and still resolves the discussion'

# A removed line and the one that replaced it.
git init -q -b main "$work/project"; seq -f 'one %g' 9 > "$work/project/a.txt"; commit_all "$work/project"
sed -i '5s/.*/new five/' "$work/project/a.txt"
open() {
  stop
  tmux_ -f /dev/null new-session -d -x 80 -y 24 -c "$work/project" \
    "$binary a.txt 2>'$work/err'; cat '$work/err'; echo QUIT; sleep 60"
  expect 'NORMAL | a.txt' 'opens the repository'
  # There are no changes to show until git has been read.
  eventually '[[ $(screen) == *"[all changes]"* ]] || { keys Space G; sleep 0.3; false; }' 'shows the changes'
  expect 'one 5' 'with the removed line'
  keys g g ']' c; sleep 0.2
}
rm -rf "$work/state"; open
keys k; ask 'Why gone?' 'It was old.'; keys Escape
keys Space m; type_ 'bring it back'; keys Enter; expect '1 comment to send' 'a comment on the removed line'
keys j Space m; expect '💬' 'on the new line'; without ': bring it back' 'there is no comment yet'
without 'discussion (tab' 'and no discussion'
type_ 'rename it'; keys Enter; expect '2 comments to send' 'it gets its own'
expect 'one 5  💬 bring it back' 'the marker of the first is on the removed line'
expect 'new five  💬 rename it' 'and that of the second on the new one'
keys k Space m; expect '(tab: without): bring it back' 'the other one is as it was'; keys Escape
keys ':'; type_ 'e a.txt'; keys Enter; expect 'NORMAL | a.txt' 'in the file'
without 'one 5' 'the removed line is not shown'; expect '💬 bring it back' 'but its comment is'
keys ':' q '!' Enter; expect QUIT 'quits'
open
expect 'one 5  💬 bring it back' 'the marker is on the removed line after a restart'
keys k Space m; expect '(tab: without): bring it back' 'which still has the comment'; keys Escape
keys j Space m; prompt 'rename it' 'and the one on the new line'; keys Enter
keys Space M; sent $'Amp: It was old.\nComment: bring it back' 'sends the first with its discussion'
[[ $(cat "$work/message") == *$'new five\n```\nComment: rename it'* ]] || fail 'the second has only its line'

# Two removed lines that are the same.
sed -i '5,6s/.*/one 5/' "$work/project/a.txt"; commit_all "$work/project"
sed -i -e '5s/.*/new five/' -e '6d' "$work/project/a.txt"
rm -rf "$work/state"; open
keys k k Space m; type_ 'upper'; keys Enter; expect '1 comment to send' 'a comment on the upper one'
keys j Space m; without ': upper' 'the lower one has none yet'; type_ 'lower'; keys Enter; expect '2 comments to send' 'and gets its own'
both() {
  [[ $(screen | grep -E 'upper|lower' | tr -s ' ' | sed 's/ *$//') == *'one 5 💬 upper'*$'\n'*'one 5 💬 lower' ]] || fail "$1"
  echo "ok: $1"
}
both 'each on its own line'
keys ':' q '!' Enter; expect QUIT 'quits'
open; both 'also after a restart'
keys k Space m; prompt lower 'the lower one opens its own'; keys Escape
keys k Space m; prompt upper 'and so does the upper one'; keys Escape
keys ':' q '!' Enter; expect QUIT 'quits'
# A commit in between moves the lines in the old text.
git -C "$work/project" stash -q; sed -i '1i top' "$work/project/a.txt"; commit_all "$work/project"; git -C "$work/project" stash pop -q
open; keys k Space m; eventually '[[ $(screen | tail -1) =~ ^💬\ (upper|lower) ]]' 'a comment is still found when a commit moved the lines'; keys Escape
echo 'all good'
