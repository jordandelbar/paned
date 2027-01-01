#!/usr/bin/env bash
# Comments and questions on every line of a selection.
set -euo pipefail
source "$(dirname "$0")/smoke-lib.sh"
export XDG_CONFIG_HOME="$work/config" XDG_DATA_HOME="$work/data" XDG_STATE_HOME="$work/state"
comment() { keys Space m; sleep 0.1; type_ "$1"; keys Enter; }
copied() { eventually "[[ \$(tmux_ show-buffer 2>/dev/null) == *'$1'* ]]" "$2"; }
start() { # start <settings>
  stop; rm -rf "$work/state"
  echo "$1" >"$work/config/zed/settings.json"
  tmux_ -f /dev/null new-session -d -x 60 -y 20 -c "$work" "$binary d.txt 2>'$work/err'; cat '$work/err'; echo QUIT; sleep 60"
  tmux_ set -s set-clipboard on
}
mkdir -p "$work/config/zed"
seq -f 'line %g' 30 >"$work/d.txt"

start '{ "vim_mode": true, "enable_language_server": false }'
expect 'NORMAL | d.txt' 'vim starts'; keys j j; comment 'inner'; expect 'line 3  💬 inner' 'a comment on one line'
keys k V j j; comment 'outer'; expect 'line 4   💬 outer' 'a larger selection is a new comment'
expect '💬 inner' 'and leaves the one inside it alone'
keys Escape g g 6 j C-v j j; comment 'block'; expect 'line 9  💬 block' 'a comment on a block'
keys Space M; copied 'd.txt:2-4' 'the larger one has its own lines'; copied 'd.txt:7-9' 'and the block all of its lines'
keys Escape g g 6 j C-v j j Space q; type_ 'why?'; keys Enter
expect 'question copied' 'a question about a block'; copied 'd.txt:7-9' 'has all of its lines too'

start '{ "enable_language_server": false }'
expect ' d.txt | 1:1' 'plain mode starts'
mouse 0 6 1 M; mouse 32 8 1 M; mouse 32 10 3 M; mouse 0 10 3 m
keys M-m; type_ 'dragged'; keys Enter; expect 'line 4  💬 dragged' 'a comment on lines selected with the mouse'
keys M-M; copied 'd.txt:2-4' 'has all of them'
mouse 0 10 8 M; mouse 32 8 8 M; mouse 32 8 6 M; mouse 0 8 6 m
keys M-q; type_ 'why?'; keys Enter; expect 'question copied' 'a question about lines selected with the mouse'
copied 'd.txt:7-9' 'has all of them too'
echo 'all good'
