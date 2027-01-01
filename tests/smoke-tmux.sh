#!/usr/bin/env bash
# Sends comments to stand-in agents in the panes of a real tmux.
set -euo pipefail
source "$(dirname "$0")/smoke-lib.sh"
export XDG_CONFIG_HOME="$work/config" XDG_STATE_HOME="$work/state"
mkdir -p "$work/bin" "$work/config/zed"
echo '{ "helix_mode": true, "enable_language_server": false }' >"$work/config/zed/settings.json"
printf 'one\n\033[201~two\n' >"$work/a.txt"
# The terminal shows what it gets, like a prompt, unless it is asking something.
cat >"$work/bin/pi" <<F
#!/usr/bin/env bash
printf '\033[?2004h'
if [[ -e '$work/asking' ]]; then stty -echo; fi
while IFS= read -r line; do printf '%s\n' "\$line" >>"$work/got-\$1"; done
F
chmod +x "$work/bin/pi"
comment() { keys Space m; sleep 0.1; type_ "$1"; keys Enter; expect "💬 $1" "writes '$1'"; }
agent() { # agent <name> <tmux command...>
  local name=$1; shift
  tmux_ "$@" -d -P -F '#{pane_id}' -c "$work" "'$work/bin/pi' $name"
}
tmux_ -f /dev/null new-session -d -x 90 -y 40 -c "$work" \
  "$paned --trust a.txt 2>'$work/err'; cat '$work/err'; echo QUIT; sleep 60"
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

touch "$work/asking"; agent asking split-window >/dev/null; sleep 0.3
keys Space M; expect 'is it asking something?' 'does not answer a question of the agent'
expect '💬 choose' 'and keeps the comment'
# The last line only gets there with enter.
! grep -q 'Comment: choose' "$work/got-asking" || fail 'enter was not pressed'; echo 'ok: enter was not pressed'
echo 'all good'
