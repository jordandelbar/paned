#!/usr/bin/env bash
# Exercise the real CLI and sockets, with two fake agents and no real terminal sends.
set -euo pipefail
# One that only answers in its terminal. With its address, as the picker also searches folders, and the
# random name of the one here can have "amp" in it.
agent='amp t2'
source "$(dirname "$0")/smoke-lib.sh"
export XDG_RUNTIME_DIR="$work" XDG_CONFIG_HOME="$work/config" XDG_DATA_HOME="$work/data" XDG_STATE_HOME="$work/state"
export COLORFGBG="0;15" CLAUDE_CONFIG_DIR="$work/claude" CODEX_HOME="$work/codex"
export PATH="$work/bin:$PATH" HC_TERMINAL_ID=t1
mkdir -p "$work/bin" "$work/config/zed"
echo '{ "helix_mode": true, "enable_language_server": false }' > "$work/config/zed/settings.json"
printf 'use_cache();\nnext();\n' > "$work/example.rs"
cat > "$work/bin/hc" <<'F'
#!/bin/sh
case "$1" in
  get) if [ -e "$XDG_RUNTIME_DIR/tabs" ]; then
         echo '{"labels":{"herdr.tab":"T","herdr.space":"S"}}'
         exit 0
       fi
       title='⠋ Fix the cache | demo' app=codex
       if [ "$2" = t2 ]; then title=Reviewer app=amp; fi
       if [ -e "$XDG_RUNTIME_DIR/title" ]; then title=$(cat "$XDG_RUNTIME_DIR/title"); fi
       status="{\"app\":\"$app\"}"
       if [ -e "$XDG_RUNTIME_DIR/quit" ]; then status=null; fi
       echo "{\"labels\":{\"herdr.tab\":\"T\"},\"title\":\"$title\",\"status\":$status,\"foreground\":{\"pid\":42}}";;
  ls) if [ -e "$XDG_RUNTIME_DIR/solo" ]; then
        echo '{"terminals":[{"address":"t3","agent":"codex","status":"working"}]}'
        exit 0
      fi
      case "$*" in *herdr.tab=T*) [ ! -e "$XDG_RUNTIME_DIR/tabs" ] || {
        echo '{"terminals":[{"address":"t3","agent":"codex","cwd":"/x/demo","status":"idle"}]}'
        exit 0
      };; esac
      echo '{"terminals":[{"address":"t2","agent":"'"$(cat "$XDG_RUNTIME_DIR/agent" 2>/dev/null || echo amp)"'","status":"idle"},{"address":"t3","agent":"codex","cwd":"/x/demo","status":"idle"}]}';;
  send)
    echo "$2" >> "$XDG_RUNTIME_DIR/sends"
    if [ -e "$XDG_RUNTIME_DIR/blocked" ]; then echo busy >&2; exit 1; fi
    echo "$2" > "$XDG_RUNTIME_DIR/to"
    printf '%s\n' "$3" > "$XDG_RUNTIME_DIR/message";;
esac
F
cat > "$work/bin/codex" <<'F'
#!/bin/sh
set -eu
options='exec --sandbox read-only --skip-git-repo-check --color never'
echo "$*" > "$XDG_RUNTIME_DIR/asked"
case "$*" in "$options --ephemeral -"|"$options fork --ephemeral c0de-"[12]" -") ;; *) exit 1;; esac
[ -z "${HC_TERMINAL_ID-}" ] && [ -z "${CODEX_THREAD_ID-}" ]
[ "$PWD" = "$XDG_RUNTIME_DIR" ]
cat > "$XDG_RUNTIME_DIR/prompt"
echo 'background progress' >&2
case "$(cat "$XDG_RUNTIME_DIR/prompt")" in
  *'Question: Failure?'*) echo 'offline' >&2; exit 1;;
  *'Question: Follow up?'*) echo 'Second answer.';;
  *'Question: Slow?'*) echo $$ > "$XDG_RUNTIME_DIR/pid"; exec sleep 60;;
  *) echo 'First answer.';;
esac
F
cat > "$work/bin/claude" <<'F'
#!/bin/sh
set -eu
echo "$*" > "$XDG_RUNTIME_DIR/asked"
options="--no-session-persistence --strict-mcp-config --tools Read,Grep,Glob --add-dir $XDG_RUNTIME_DIR"
case "$*" in
  "--print $options") [ "$PWD" = "$XDG_RUNTIME_DIR" ];;
  "--print --resume c1a-2 --fork-session $options") [ "$PWD" = "$XDG_RUNTIME_DIR/elsewhere" ];;
  *) exit 1;;
esac
[ -z "${HC_TERMINAL_ID-}" ]
cat > "$XDG_RUNTIME_DIR/prompt"
case "$(cat "$XDG_RUNTIME_DIR/prompt")" in
  *'Question: Format?'*) printf 'Use `cache` and **never** a Vec<String>.\n\n- first\n- second one that is long enough to need another line in the box it is shown in\n  - nested\n\n```rust\nfn main() {}\n```\n';;
  *'Question: Long?'*) head -c 40000 /dev/zero | tr '\0' x;;
  *) echo 'From our chat.';;
esac
F
chmod +x "$work/bin/hc" "$work/bin/codex" "$work/bin/claude"
tmux_ -f /dev/null new-session -d -x 90 -y 24 -c "$work" \
  "$binary example.rs 2>'$work/err'; cat '$work/err'; echo QUIT; sleep 60"
expect 'NORMAL | example.rs' 'opens file'
keys Space m; type_ 'ordinary comment'; keys Enter
bar() { screen | tail -1; }
[[ $(bar) == *'💬 1'* && $(bar) != *'💭'* ]] || fail 'draft alone counts as a discussion'
ask() { keys Space q; eventually '[[ $(bar) == 💭* ]]' 'question prompt starts with a thought bubble'; type_ "$1"; keys Enter; }
id() { sed -n '1s/^\[Paned question \(.*\)\]$/\1/p' "$work/message"; }
choose() { expect '2 agents, choose who gets the question' 'pick an agent'; type_ "$agent"; keys Enter; }
# Selecting Codex starts a fresh process. Even a failed turn must never paste into a pane.
ask 'Failure?'
expect 'Codex (new chat, read-only)' 'picker says that Codex has no history'
expect 'Amp t2, Reviewer (visible in terminal)' 'picker warns about visible delivery'
type_ codex; keys Enter
expect 'offline' 'background failure is shown'
keys Space q; expect '💭 Codex (tab: with its chat): Failure?' 'failed question stays editable'
keys C-u; type_ 'Explain?'; keys Enter
expect 'First answer.' 'answer in the discussion'
expect '💭 Codex answered' 'name in the marker'
without 'background progress' 'stderr stays out of the editor'
prompt=$(cat "$work/prompt")
[[ $prompt == *'example.rs:1'*'use_cache();'*'Question: Explain?'* && $prompt != *'reply '* && $prompt != *'ordinary comment'* ]] || fail 'background question context'
ask 'Follow up?'
expect 'Second answer.' 'follow-up stays in Paned'
[[ $(bar) == *'💬 1 💭 1'* ]] || fail 'one comment and one discussion after a follow-up'
[[ $(cat "$work/prompt") == *'You: Explain?'*'Codex (new chat): First answer.'*'Question: Follow up?'* ]] || fail 'background history'
expect 'space Q resolve' 'reply notice advertises the shortcut'
keys Space Q
expect '✓ resolved' 'shortcut resolves the background discussion'
[[ $(bar) == *'💬 1'* && $(bar) != *'💭'* ]] || fail 'resolved discussion still counted'
# Codex is in this tab and Amp in another one of the same space.
touch "$work/tabs"
keys j; ask 'Other tab?'
expect '2 agents, choose who gets the question' 'agents in other tabs of the space are offered'
expect 'Amp t2 (visible in terminal)' 'with the one in the other tab'
keys Escape; keys Space q; expect "💭 new chat (tab: the agent's chat): Other tab?" 'not sent yet'; keys C-u Enter
expect 'unsent question removed' 'and removed again'
rm "$work/tabs"
touch "$work/solo"
keys Space Q; expect 'no discussion here' 'shortcut on an unrelated line'
ask 'Slow?'
expect '◷ waiting for Codex' 'single nearby Codex is automatic'
expect '│ ◷ Codex (new chat) is thinking…' 'the box shows that an answer is coming'
eventually '[[ -s $work/pid ]]' 'separate CLI started'
keys ':'; type_ resolve; keys Enter
eventually '! kill -0 "$(cat "$work/pid")" 2>/dev/null' 'resolving stops the background process'
[[ ! -e $work/sends ]] || fail 'a Codex question reached the agent terminal'
echo 'ok: no Codex questions reached the agent terminal'
rm "$work/solo"
keys ':' q Enter; expect QUIT 'close the first instance'
stop
# Only the comment is needed again.
for file in "$XDG_STATE_HOME"/paned/*.json; do
  sed -i.old '/^  "discussions": \[$/,/^  \],$/c\
  "discussions": [],
' "$file"; rm "$file.old"
done
tmux_ -f /dev/null new-session -d -x 90 -y 24 -c "$work" \
  "$binary example.rs 2>'$work/err'; cat '$work/err'; echo QUIT; sleep 60"
expect 'NORMAL | example.rs' 'restart for terminal delivery'
keys g g
ask 'Why cache?'
touch "$work/blocked"; choose
expect 'question failed: busy' 'failed send keeps the draft'
rm "$work/blocked"
keys Space q; expect 'chat): Why cache?' 'retry without retyping'; keys Enter; choose
expect 'asked Amp' 'immediate delivery'
expect '◷ waiting for Amp' 'pending marker beside the code'
first=$(id)
[[ -n $first && $(cat "$work/to") == t2 ]] || fail 'wrong agent or missing id'
message=$(cat "$work/message")
[[ $message == *'example.rs:1'*'use_cache();'*'Why cache?'*'Do not edit files.'*"reply $first"* && $message != *'ordinary comment'* ]] || fail 'question payload'
reply() { "${PANED_TEST_BINARY:-$paned}" reply "$@"; }
if reply "$first" '' 2>/dev/null; then fail 'accepted empty reply'; fi
reply "$first" 'It avoids a read.'
expect 'It avoids a read.' 'answer at the cursor'
expect '💭 Amp answered' 'answered marker'
keys j; without 'It avoids' 'box closes off the line'
# On One Light the blue overlay blends with the editor's #fafafa background.
blue='48;2;216;236;251m'
[[ $(screen -e | sed -n '1p') == *"$blue"* ]] || fail 'discussion line stays blue away from the cursor'
keys k; ask 'What if stale?'
expect 'asked Amp' 'follow-up goes directly to the same agent'
second=$(id)
[[ $first != "$second" && $(cat "$work/message") == *'Why cache?'*'Amp (Reviewer): It avoids a read.'*'What if stale?'* ]] || fail 'history or turn id'
if reply "$first" 'too late' 2>/dev/null; then fail 'accepted stale reply'; fi
reply "$second" 'Check the version.'
expect 'Check the version.' 'second answer'
expect 'It avoids a read.' 'earlier answer keeps the agent name'
expect 'Why cache?' 'earlier question remains visible'
keys ':'; type_ resolve; keys Enter
expect 'discussion resolved' 'human resolves the discussion'
expect '✓ resolved' 'resolved marker'
without '╱' 'resolution has no hatching'
expect 'Check the version.' 'resolving keeps the conversation visible'
keys j; without 'Check the version.' 'leaving the resolved line hides the conversation'
keys k; expect 'Why cache?' 'returning shows the resolved history without opening a prompt'
expect 'Check the version.' 'latest answer is still readable'
[[ $(bar) != *'💭'* ]] || fail 'reading the discussion reopened it'
expect 'ordinary comment' 'batch comment remains untouched'
[[ $(screen -e) == *'48;2;227;228;232m'* ]] || fail 'resolved lines use slate'
if reply "$second" 'duplicate' 2>/dev/null; then fail 'accepted resolved reply'; fi
keys Space q
expect 'Why cache?' 'review shows the first question'
expect 'Check the version.' 'review includes the last answer'
keys Escape
expect '✓ resolved' 'cancelling review keeps it resolved'
ask 'How often?'
expect 'asked Amp' 'sending reopens with the same agent'
expect '◷ waiting for Amp' 'reopened discussion is active'
[[ $(bar) == *'💬 1 💭 1'* ]] || fail 'reopened thread missing from bottom bar'
[[ $(cat "$work/message") == *'Amp (Reviewer): It avoids a read.'*'Amp (Reviewer): Check the version.'*'How often?'* ]] || fail 'lost resolved history'
pending=$(id)
keys ':'; type_ resolve; keys Enter
expect '✓ resolved' 'can resolve while waiting'
if reply "$pending" 'late' 2>/dev/null; then fail 'accepted a late reply'; fi
keys Space q; expect 'How often?' 'pending question retained'; keys Escape
keys Space M; expect '2 agents, choose who gets the comments' 'batch picker still works'
keys Enter; expect 'sent 1 comment' 'only the batch comment is sent'
[[ $(cat "$work/message") == *'ordinary comment'* && $(cat "$work/message") != *'Why cache?'* ]] || fail 'batch payload'

# A second instance in the same folder asks via the clipboard.
tmux_ set -s set-clipboard on
tmux_ new-window -c "$work" "env -u HC_TERMINAL_ID $binary example.rs 2>'$work/err2'; sleep 60"
expect '✓ resolved' 'the saved discussion with Amp'
ask 'Still there?'; expect 'question copied' 'a follow-up is copied where Amp cannot be reached'
tmux_ kill-window
tmux_ new-window -c "$work" "env -u HC_TERMINAL_ID XDG_STATE_HOME=$work/state2 $binary example.rs 2>'$work/err2'; sleep 60"
expect 'NORMAL | example.rs' 'second instance opens'
ask 'What does this return?'
expect 'question copied' 'outside herdr the prompt goes to the clipboard'
tmux_ show-buffer > "$work/message"
third=$(id)
[[ -n $third && ${first%%-*} != "${third%%-*}" ]] || fail 'missing second instance id'
reply "$third" "$(printf 'First line\nSecond line\n'; seq 30; echo 'Last line')"
expect 'First line' 'reply reaches the asking instance and is shown from its start'
without 'Last line' 'the end of a long answer is further down'
keys ':'; type_ resolve; keys Enter
expect 'First line' 'resolved conversation starts with the first answer'
expect 'Second line' 'multiline reply'
keys C-d C-d
expect 'Last line' 'scroll to the end of a resolved conversation'
keys C-u C-u
expect 'First line' 'scroll back while resolved'
expect '✓ resolved' 'scrolling keeps the discussion resolved'
ask 'And then?'
expect 'question copied' 'follow-up to a long answer'
expect '◷ Agent is thinking…' 'waiting is in view after a long answer'
tmux_ show-buffer > "$work/message"
keys j; reply "$(id)" "$(echo 'New answer'; seq 30; echo 'New end')"
expect 'Agent replied' 'an answer arrives while the cursor is elsewhere'
keys k; expect 'New answer' 'coming back shows the start of the new answer'
without 'New end' 'and not its end'
keys C-u; expect 'And then?' 'scrolling back from there shows the question'
keys C-d C-d C-d; expect 'New end' 'and forward its end'
tmux_ last-window
without 'First line' 'the other instance is unchanged'

# The old and new sides of a replacement may have the same line number.
cat > "$work/file.patch" <<'F'
diff --git a/test.txt b/test.txt
--- a/test.txt
+++ b/test.txt
@@ -1,3 +1,3 @@
 first
-old version
+new version
 last
F
tmux_ new-window -c "$work" "$binary --diff file.patch 2>'$work/err3'; sleep 60"
expect 'new version' 'opens a diff'
keys g g j j; ask 'Why add?'; choose
expect 'asked Amp' 'question on the replacement'
new_id=$(id)
keys g g j; ask 'Why remove?'; choose
expect 'asked Amp' 'independent question on the deleted line'
expect '💭 2' 'bottom bar counts both open discussions'
reply "$(id)" 'The old format expired.'
expect 'The old format expired.' 'reply on deleted line'
keys j
expect 'Why add?' 'replacement keeps its own question'
reply "$new_id" 'The new format is smaller.'
expect 'The new format is smaller.' 'reply on the replacement'
keys Space Q
expect 'new version  ✓ resolved' 'resolved replacement'
expect 'old version  💭 Amp answered' 'deleted line still has its own open thread'
expect '💭 1' 'only the unresolved discussion is counted'
keys Space t; expect '[discussions]' 'a page with the discussions of a diff'
expect 'old version  💭 Amp answered' 'with the one on the removed line'
keys j; expect 'new version  ✓ resolved' 'and the one that replaced it'
keys ']' q; expect 'The old format expired.' '] q goes to a removed line'
keys ']' q; expect 'The new format is smaller.' 'and on to the new one'
# Plain mode and Vim share the same resolve action as Helix.
for mode in plain vim; do
  stop; rm -rf "$XDG_STATE_HOME/paned"
  if [[ $mode == plain ]]; then
    echo '{"enable_language_server":false}' > "$work/config/zed/settings.json"
  else
    echo '{"vim_mode":true,"enable_language_server":false}' > "$work/config/zed/settings.json"
  fi
  tmux_ -f /dev/null new-session -d -x 90 -y 24 -c "$work" \
    "env -u HC_TERMINAL_ID $binary example.rs 2>'$work/err'; sleep 60"
  expect 'use_cache();' "opens in $mode"
  if [[ $mode == plain ]]; then keys M-q; else keys Space q; fi
  eventually '[[ $(bar) == 💭* ]]' "ask in $mode"
  type_ 'Why?'; keys Enter
  expect 'question copied' "pending discussion in $mode"
  if [[ $mode == plain ]]; then keys M-Q; else keys Space Q; fi
  expect '✓ resolved' "resolve shortcut in $mode"
  expect 'Why?' "history remains visible in $mode"
done

# With a known session, both agents answer from a copy of their chat.
stop; rm -rf "$XDG_STATE_HOME/paned"
echo '{ "helix_mode": true, "enable_language_server": false }' > "$work/config/zed/settings.json"
mkdir -p "$work/claude/sessions" "$work/codex" "$work/elsewhere"
echo "{\"sessionId\":\"c1a-2\",\"cwd\":\"$work/elsewhere\"}" > "$work/claude/sessions/42.json"
echo '{"id":"c0de-1","thread_name":"Fix the cache"}' > "$work/codex/session_index.jsonl"
printf 'one();\ntwo();\nthree();\nfour();\n' > "$work/lines.rs"
rm -f "$work/sends"
agent=claude; echo claude > "$work/agent"
tmux_ -f /dev/null new-session -d -x 90 -y 24 -c "$work" \
  "$binary lines.rs 2>'$work/err'; cat '$work/err'; echo QUIT; sleep 60"
expect 'NORMAL | lines.rs' 'opens for forked chats'
ask 'Why two?'
expect 'Codex (new chat, read-only)' 'picker offers a new Codex chat'
expect 'Claude (new chat, read-only)' 'picker offers a new Claude chat'
keys Escape
keys Space q; expect "💭 new chat (tab: the agent's chat): Why two?" 'cancelled question is a draft'
keys C-u Enter
expect 'unsent question removed' 'empty text removes an unsent question'
[[ $(bar) != *'💭'* ]] || fail 'removed question still counted'
# The chat of the agent knows why, but is only sent along when asked for.
keys Space q Tab; expect "💭 the agent's chat (tab: new chat):" 'tab asks with the chat of the agent'
type_ 'Why two?'; keys Enter
expect 'Codex t3, Fix the cache (copy of its chat, read-only)' 'picker offers a copy of the Codex chat'
expect 'Claude t2, Reviewer (copy of its chat, read-only)' 'picker offers a copy of the Claude chat'
keys Escape; keys Space q; expect "💭 the agent's chat (tab: new chat): Why two?" 'an unsent question keeps the choice'
keys Enter; choose
expect 'From our chat.' 'Claude answers from its chat'
expect '│ Claude (Reviewer) ' 'the answer says which chat it is from'
[[ $(cat "$work/asked") == *'--resume c1a-2'* ]] || fail 'not a copy of the chat'
[[ $(cat "$work/prompt") == *'answer from our conversation'*'one();'* ]] || fail 'fork prompt'
# A selection that only overlaps a discussion must send its own lines.
keys x x x; ask 'And these?'; expect '2 agents' 'a larger selection is a new discussion'; type_ codex; keys Enter
expect '💭 2' 'both discussions are open'
eventually '[[ $(cat "$work/prompt") == *"three();"*"Question: And these?"* ]]' 'all selected lines are sent'
[[ $(cat "$work/prompt") != *'Why two?'* ]] || fail 'history of another discussion was sent'
[[ $(cat "$work/prompt") == *'you have not seen the conversation'* ]] || fail 'a new chat must say when it guesses'
expect 'First answer.' 'Codex answers'
expect '│ Codex (new chat) ' 'from a new chat'
[[ $(cat "$work/asked") != *fork* ]] || fail 'the chat was sent along without asking for it'
without 'From our chat.' 'only the discussion of the selection is shown'
# The terminal of the agent can have another chat by now.
echo 'Something new | demo' > "$work/title"
echo '{"id":"c0de-2","thread_name":"Something new"}' >> "$work/codex/session_index.jsonl"
rm "$work/prompt" "$work/asked"
keys Space q Tab; expect '💭 Codex with its chat' 'a follow-up can have the chat too'
type_ 'Still you?'; keys Enter
eventually '[[ $(cat "$work/prompt") == *"And these?"*"Question: Still you?"* ]]' 'a follow-up has the history'
[[ $(cat "$work/asked") == *'fork --ephemeral c0de-1'* ]] || fail 'the history went to another chat'
expect 'Codex replied' 'and goes to the chat that was open at first'
expect '│ Codex (Fix the cache) ' 'under its name'
keys Space q; expect '💭 Codex (tab: with its chat):' 'the next one is for a new chat again'
type_ 'In short?'; keys Enter
eventually '[[ $(cat "$work/prompt") == *"Codex (Fix the cache): First answer."*"Question: In short?"* ]]' 'which gets the earlier answers'
[[ $(cat "$work/asked") != *fork* ]] || fail 'the follow-up sent the chat along'
expect 'Codex replied' 'and answers'
keys Space q Tab Tab Tab; expect '💭 another agent with its chat' 'another agent can have its chat too'
type_ 'And you?'; keys Enter
expect 'Codex t3, Something new (copy of its chat, read-only)' 'the new chat is offered as another agent'
keys Escape; keys Space q; expect 'And you?' 'not sent yet'; keys C-u Enter
expect 'unsent question removed' 'and removed again'
rm "$work/title"
keys g g
expect 'From our chat.' 'the smallest discussion at the cursor is shown'
# A second opinion on the same line, from an agent that does not know about the first one.
keys Space q; expect '💭 Claude (tab: with its chat):' 'the prompt says who is asked'
keys Tab Tab; expect '💭 another agent (tab: with its chat):' 'tab changes it'
without 'From our chat.' 'the first discussion is out of the way'
type_ 'Is two right?'; keys Enter
expect 'Claude (new chat, read-only)' 'a new chat of the same agent is another opinion too'
type_ codex; keys Enter
expect 'discussion 2 of 2' 'a second discussion'
expect 'First answer.' 'the second agent answers'
expect 'From our chat.' 'next to the first answer'
expect '💭 Claude & Codex answered' 'both share a marker beside the code'
[[ $(cat "$work/prompt") == *'Question: Is two right?'* && $(cat "$work/prompt") != *'Why two?'* ]] || fail 'second opinion saw the first discussion'
keys Space q; expect '💭 Codex (tab: with its chat):' 'the latest discussion comes first'
keys Tab Tab; expect '💭 Claude (tab: with its chat):' 'then the earlier one'
type_ 'Sure?'; keys Enter
eventually '[[ $(cat "$work/prompt") == *"Why two?"*"Question: Sure?"* && $(cat "$work/prompt") != *"Is two right?"* ]]' 'the follow-up goes to the chosen discussion'
expect 'Claude replied' 'which answers'
keys Space q Tab Tab Tab Tab; type_ 'Third?'; keys Enter
expect 'no other agent is running' 'there is no third agent'
keys Space q; expect '💭 another agent (tab: with its chat): Third?' 'the question is kept'
expect '💭 Codex & Claude answered, 1 unsent' 'an unsent question shares the marker too'; keys C-u Enter
expect 'unsent question removed' 'and can be removed'
keys Space Q; expect '2 discussions resolved' 'resolves both at once'
expect 'discussion 1 of 2, resolved' 'the first one'
expect 'discussion 2 of 2, resolved' 'and the second one'
expect 'one();  ✓ resolved' 'with one marker for the line'
without '💭 C' 'and nothing left open on it'
# Archived ones are out of the way but not gone.
keys Space A; expect '2 discussions archived' 'archives both'
expect 'one();  ✓ archived' 'with a marker for the line'
without 'From our chat.' 'without a box'
[[ $(screen -e | sed -n '2p') != *'48;2;227;228;232m'* ]] || fail 'archived lines have no color'
keys j k; without 'From our chat.' 'also when coming back to the line'
keys Space A; expect 'discussion 2 of 2, resolved' 'the same key brings them back'
keys Space A; expect '✓ archived' 'archives them again'
keys Space q; expect 'From our chat.' 'a follow-up shows what it is about'; type_ 'Back?'; keys Enter
expect '💭 Claude answered  ✓ Codex archived' 'and reopens only that one'
without 'discussion 1' 'the other one stays in the archive'
keys Space Q; expect 'discussion resolved' 'resolves it again'
# An unsent follow-up must not end up in the history.
mv "$work/bin/claude" "$work/bin/claude-off"
printf '#!/bin/sh\necho offline; exit 1\n' > "$work/bin/claude"; chmod +x "$work/bin/claude"
ask 'Lost?'; expect 'offline' 'failure printed on stdout is shown'
mv "$work/bin/claude-off" "$work/bin/claude"
keys Space Q; expect 'discussion resolved' 'resolves with an unsent follow-up'
without 'Lost?' 'unsent follow-up is dropped'
expect 'From our chat.' 'earlier turns stay'
ask 'Format?'
expect '💭 Claude answered  ✓ Codex archived' 'the one in the archive has its name'
expect 'Use cache and never a Vec<String>.' 'Markdown is formatted and generics survive'
expect '• second' 'lists have bullets'
eventually '[[ $(screen) =~ "│   "(shown|is|it|in|box)" " ]]' 'wrapped items are indented'
expect '│   • nested' 'nested items are indented'
without '```' 'code blocks have no fences'
expect '├──' 'a line separates the turns'
[[ $(screen) == *'│ You  '*'│ Claude (new chat)  '* ]] || fail 'names have a line of their own'
ask 'Long?'
expect '│ xxxxxxxx' 'a very long answer is not lost'
# Nothing typed on new lines asks nothing.
keys g e; keys Space q; eventually '[[ $(bar) == 💭* ]]' 'prompt on new lines'; keys Enter
without 'choose who gets' 'an empty question is not sent'
mv "$work/claude/sessions" "$work/claude/hidden"; echo unknown > "$work/title"
keys Space q Tab; type_ 'Which?'; keys Enter
expect 'question not sent: cannot tell which chat is open' 'no chat is guessed'
mv "$work/claude/hidden" "$work/claude/sessions"; rm "$work/title"
keys Space q C-u Enter; expect 'unsent question removed' 'and the question can be removed'
# All of them on one page.
keys ':'; type_ 'e example.rs'; keys Enter; expect 'use_cache();' 'another file'
keys j; ask 'Next?'; choose; expect 'From our chat.' 'with a discussion'
keys Space t; expect '[discussions]' 'a page with all discussions'
expect ' lines.rs ──' 'has the one file'
expect 'Claude (new chat)' 'starts at an open discussion'
keys /; type_ 'next'; keys Enter
expect ' example.rs ──' 'and the other file'
expect 'next();  💭 Claude answered' 'with a marker'
expect 'Next?' 'and its box at the cursor'
keys ']' q; expect 'lines.rs | 1:1' '] q goes to the other file in helix mode'
keys '[' q; expect 'Next?' 'and [ q back'
ask 'From the page?'
expect 'Claude replied at example.rs:2' 'a follow-up works on the page'
keys Space A; expect 'discussion archived' 'and so does archiving'
keys Space t; expect '2 archived not shown' 'says what is left out'
without 'example.rs ──' 'a refresh takes the archived one off the page'
keys ':'; type_ archived; keys Enter
expect '[archived discussions]' 'a page for the archived ones'
expect '│ Codex (new chat) ' 'where they can be read'
without 'xxxx' 'without the open one on the same line'
keys /; type_ 'next'; keys Enter
expect ' example.rs ──' 'has the one that was just archived'
expect 'next();  ✓ archived' 'with its marker'
expect 'From the page?' 'and its box'
mv "$work/bin/claude" "$work/bin/claude-off"
printf '#!/bin/sh\necho offline; exit 1\n' > "$work/bin/claude"; chmod +x "$work/bin/claude"
ask 'Fails?'; expect 'offline' 'a failed follow-up in the archive'
mv "$work/bin/claude-off" "$work/bin/claude"
keys Space q; expect 'Fails?' 'is kept'; keys C-u Enter
expect 'unsent question removed' 'and can be removed'
expect 'next();  ✓ archived' 'which leaves the discussion in the archive'
keys /; type_ 'one'; keys Enter; expect '│ Codex (new chat) ' 'the archived one of two on a line'
keys Space q; expect '💭 Codex (tab: with its chat):' 'a follow-up goes to the one in the box'; keys Escape
keys Space A; expect 'one();  💭 Claude answered  ✓ Codex resolved' 'and only that one leaves the archive'
[[ ! -e $work/sends ]] || fail 'a forked question reached the terminal'
keys ':' q Enter; expect QUIT 'quits without a warning, as discussions are saved'
# After a restart, a follow-up still knows the history and the chat.
stop
tmux_ -f /dev/null new-session -d -x 90 -y 24 -c "$work" \
  "$binary lines.rs 2>'$work/err'; cat '$work/err'; echo QUIT; sleep 60"
expect 'one();  💭 Claude answered  ✓ Codex resolved' 'discussions are back after a restart'
keys g g; rm -f "$work/prompt" "$work/asked"
keys Space q Tab Tab; expect '💭 Codex (tab: with its chat):' 'with their agents'; keys Escape
keys Space q Tab; expect '💭 Claude with its chat' 'and the chat'
type_ 'Remember?'; keys Enter
eventually '[[ $(cat "$work/prompt") == *"Why two?"*"Question: Remember?"* ]]' 'a follow-up has the history'
eventually '[[ $(cat "$work/asked") == *"--resume c1a-2"* ]]' 'and goes to the same chat'
echo 'all good'
