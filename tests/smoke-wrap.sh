#!/usr/bin/env bash
set -euo pipefail
source "$(dirname "$0")/smoke-lib.sh"
export XDG_CONFIG_HOME="$work/config" XDG_DATA_HOME="$work/data" XDG_STATE_HOME="$work/state"
mkdir -p "$work/config/zed" "$work/project"; git init -q "$work/project"
echo '{ "helix_mode": true, "enable_language_server": false }' >"$work/config/zed/settings.json"
seq -s ' ' 100 180 >"$work/project/text.md"; seq 1200 | sed "1s/.*/$(seq -s ' ' 100 180)/" >"$work/project/many.md"
{ printf 'let x = "'; seq -s ' ' 100 160 | tr -d '\n'; echo '";'; } >"$work/project/code.rs"
start() {
  stop
  tmux_ -f /dev/null new-session -d -x 90 -y 24 -c "$work/project" "$binary $* 2>'$work/err'; cat '$work/err'; echo QUIT; sleep 60"
}
# Every number has to be on screen, at any width.
whole() {
  for width in 90 89 88 87 86 70 69 68 67 41 40 39 38 90; do
    tmux_ resize-window -x "$width" -y 24; missing=all
    for _ in $(seq 30); do
      shown=" $(screen | sed 's/^ *1 / /' | tr -s ' \n' ' ') "; missing=
      for number in $(seq 100 180); do [[ $shown == *" $number "* ]] || missing+=" $number"; done
      [[ -z $missing ]] && break; sleep 0.1
    done
    [[ -z $missing ]] || fail "$1 at $width columns, without$missing"
  done
  echo "ok: $1"
}
start text.md; expect 'text.md | 1:1' 'opens'; whole 'all text is visible at any width'
start many.md; expect 'many.md | 1:1' 'opens'; whole 'also with wider line numbers'
start code.rs; expect 'code.rs | 1:1' 'opens a line that does not wrap'; without '160";' 'whose end is off screen'
keys g l; expect '160";' 'moving there scrolls to it'
keys g h; expect 'let x = "100' 'and back'
echo 'all good'
