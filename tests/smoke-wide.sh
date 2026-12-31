#!/usr/bin/env bash
# Wide characters take two cells, while Zed's editor scrolls as if they took one.
set -euo pipefail
source "$(dirname "$0")/smoke-lib.sh"
export XDG_CONFIG_HOME="$work/config" XDG_DATA_HOME="$work/data" XDG_STATE_HOME="$work/state"
project=$work/project; mkdir -p "$work/config/zed" "$project"; git init -q "$project"
echo '{ "vim_mode": true, "enable_language_server": false }' >"$work/config/zed/settings.json"
wide() { printf '日%.0s' $(seq "$1"); }
{
  echo "let a = \"$(wide 100)\"; // end"
  echo "let b = \"$(printf 'x%.0s' $(seq 230))\"; // tail"
  echo 'short'
  echo "$(wide 21)abc"
} >"$project/wide.rs"
cursor() { tmux_ display -p '#{cursor_x},#{cursor_y}'; }
at() { eventually "[[ \$(cursor) == $1 ]]" "$2"; }

tmux_ -f /dev/null new-session -d -x 50 -y 12 -c "$project" "$binary wide.rs 2>'$work/err'; cat '$work/err'; sleep 60"
expect 'wide.rs | 1:1' 'opens'; at 6,0 'the cursor starts after the line numbers'
# The text has 44 cells: 21 wide characters fill 42 of them, and a narrow one still fits.
expect "$(wide 21)ab" 'a line ends at the edge'; without 'abc' 'and not after it'
type_ '$'; expect '日"; // end' 'the end of a long wide line shows'; at 49,0 'with the cursor on it'
type_ 'F日'; at 48,0 'moving back keeps the cursor in view'
click 40 0; at 48,0 'a click goes to a character'
type_ 'rX'; expect '日X' 'which is the one that changes'
[[ $(screen | head -1) == *'日X' ]] || fail 'at the cursor'; echo 'ok: at the cursor'; type_ 'u'
type_ '0'; at 6,0 'back at the start'; expect 'let a = "日' 'which shows again'
type_ '$'; at 49,0 'and at the end'
click 30 1; type_ 'rY'; expect 'xYx' 'a click on a narrow line below works too'; at 30,1 'in the cell that was clicked'
type_ 'u'; type_ 'gg0'; at 6,0 'back at the start'
type_ 'j$'; expect 'x"; // tail' 'a long narrow line shows its end'; at 48,1 'with the cursor on it'
echo 'all good'
