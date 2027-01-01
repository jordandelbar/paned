#!/usr/bin/env bash
# Sends comments to stand-in agents in the panes of a real tmux.
set -euo pipefail
source "$(dirname "$0")/smoke-lib.sh"
export XDG_CONFIG_HOME="$work/config" XDG_STATE_HOME="$work/state"
mkdir -p "$work/bin" "$work/config/zed"
echo '{ "helix_mode": true, "enable_language_server": false }' >"$work/config/zed/settings.json"
printf 'one\n\033[201~two\n' >"$work/a.txt"
# The terminal shows what it gets, like a prompt, unless it is asking something.
# `plain` does not know pastes, `late` asks something once it has one, and
# `draft` has an earlier paste in its prompt and then asks something, with the cursor left there.
cat >"$work/bin/pi" <<F
#!/usr/bin/env bash
if [[ \$1 != plain ]]; then printf '\033[?2004h'; fi
# Or the codes around a paste would show as text.
stty -echoctl
if [[ \$1 == asking || \$1 == late || \$1 == draft ]]; then stty -echo; fi
if [[ \$1 == draft ]]; then printf '\n> [Pasted text #1 +3 lines]'; fi
while IFS= read -r line; do
  printf '%s\n' "\$line" >>"$work/got-\$1"
  if [[ \$1 == late && -z \${asked:-} ]]; then
    asked=1; printf '> [Pasted text #1 +3 lines]\nAllow this command?\n1. Yes'
  elif [[ \$1 == draft && -z \${asked:-} ]]; then
    asked=1; printf '\0337\033[HAllow this command? 1. Yes\0338'
  fi
done
F
cp "$work/bin/pi" "$work/bin/codex"
# One of these can be made to take longer than what comes after it.
cat >"$work/bin/tmux" <<F
#!/usr/bin/env bash
for command in load-buffer paste-buffer; do
  if [[ " \$* " == *" \$command "* && -e "$work/slow-\$command" ]]; then
    rm "$work/slow-\$command"; sleep 1.5
  fi
done
exec '$(command -v tmux)' "\$@"
F
chmod +x "$work/bin/"*
comment() { keys Space m; sleep 0.1; type_ "$1"; keys Enter; expect "💬 $1" "writes '$1'"; }
agent() { # agent <name> <tmux command...>
  local name=$1; shift
  tmux_ "$@" -d -P -F '#{pane_id}' -c "$work" "'$work/bin/pi' $name"
}
# Tall, as each split halves paned, and its list only says how many there are with room for a frame.
tmux_ -f /dev/null new-session -d -x 90 -y 80 -c "$work" \
  "PATH='$work/bin':\$PATH $paned --trust a.txt 2>'$work/err'; cat '$work/err'; echo QUIT; sleep 60"
expect 'NORMAL | a.txt' 'opens'

comment 'nobody'; keys Space M
expect 'no agent is running in tmux' 'says that there is no agent'
far=$(agent far new-window); sleep 0.3
keys Space M; expect 'sent 1 comment to pi' 'finds the agent in another window'
eventually "grep -q 'Comment: nobody' '$work/got-far'" 'which gets the comment'

near=$(agent near split-window); sleep 0.3
keys j; comment 'closest'; keys Space M; expect 'sent 1 comment to pi' 'sends without asking which'
eventually "grep -q 'Comment: closest' '$work/got-near'" 'to the one in the same window'
! grep -q 'closest' "$work/got-far" || fail 'and only to that one'; echo 'ok: and only to that one'
[[ $(grep -c $'\033\[201~' "$work/got-near") == 1 ]] || fail 'code cannot end the paste'
echo 'ok: code cannot end the paste'

second=$(agent second split-window); sleep 0.3
comment 'choose'; keys Space M; expect '2 agents, choose' 'asks when there are two'
expect "pi $second" 'by their pane'; keys Escape
tmux_ kill-pane -t "$second"; tmux_ kill-pane -t "$near"; tmux_ kill-pane -t "$far"

# No enter in any of these, and the last line only gets there with one.
for state in asking late draft; do
  pane=$(agent $state split-window); sleep 0.3
  keys Space M; expect 'no text in the prompt' "$state: does not answer a question of the agent"
  expect '💬 choose' "$state: and keeps the comment"
  ! grep -q 'Comment: choose' "$work/got-$state" || fail "$state: enter was not pressed"
  echo "ok: $state: enter was not pressed"; tmux_ kill-pane -t "$pane"
done
pane=$(agent plain split-window); sleep 0.3
keys Space M; expect 'takes no text now' 'sends nothing where a paste counts as typed'
[[ ! -e $work/got-plain ]] || fail 'not even a line'; echo 'ok: not even a line'
tmux_ kill-pane -t "$pane"

# Another agent takes over the terminal while paned asks which one to send to.
pane=$(tmux_ split-window -d -P -F '#{pane_id}' "'$work/bin/pi' old; '$work/bin/codex' new")
other=$(agent other split-window); sleep 0.3
keys Space M; expect '2 agents, choose' 'asks again'; type_ "pi $pane"
pkill -f "$work/bin/pi old"; sleep 0.3; keys Enter
expect 'is gone' 'does not send to an agent that was not chosen'
[[ ! -e $work/got-new ]] || fail 'which gets nothing'; echo 'ok: which gets nothing'

pkill -f "$work/bin/codex new"
# The same, but once the message is on its way.
pane=$(tmux_ split-window -d -P -F '#{pane_id}' "'$work/bin/pi' old; '$work/bin/codex' new"); sleep 0.3
touch "$work/slow-load-buffer"; keys Space M; expect '2 agents, choose' 'and again'; type_ "pi $pane"; keys Enter
eventually '[[ ! -e $work/slow-load-buffer ]]' 'the message is being prepared'
pkill -f "$work/bin/pi old"; expect "the agent in $pane is gone" 'a late replacement is noticed too'
[[ ! -e $work/got-new ]] || fail 'and gets nothing'; echo 'ok: and gets nothing'
[[ -z $(tmux_ list-buffers) ]] || fail 'no message is left behind in tmux'; echo 'ok: no message is left behind in tmux'
pkill -f "$work/bin/codex new"; pane=$(agent slow split-window); sleep 0.3
# Or paned gets too small to show the comment.
tmux_ select-layout even-vertical >/dev/null
touch "$work/slow-paste-buffer"; keys Space M; expect '2 agents, choose' 'two at once'; type_ "pi $pane"; keys Enter
comment 'second'; keys Space M; expect '2 agents, choose' 'the second while the first waits'
type_ "pi $other"; keys Enter
eventually "grep -qs 'Comment: second' '$work/got-other'" 'the second gets there'
eventually "grep -qs 'Comment: choose' '$work/got-slow'" 'and so does the first'
! grep -q 'second' "$work/got-slow" || fail 'each to its own agent'
! grep -q 'choose' "$work/got-other" || fail 'each to its own agent'
echo 'ok: each to its own agent'
echo 'all good'
