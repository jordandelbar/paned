#!/usr/bin/env bash
# A replace without a pattern replaces what the search found, no more and no less.
set -euo pipefail
source "$(dirname "$0")/smoke-lib.sh"
export XDG_CONFIG_HOME="$work/config" XDG_DATA_HOME="$work/data" XDG_STATE_HOME="$work/state"
project=$work/project; mkdir -p "$work/config/zed" "$project"; git init -q "$project"
printf 'token TOKEN token\n' >"$project/case.txt"
command_() { keys ':'; type_ "$1"; keys Enter; }
for mode in helix vim; do
  stop; rm -rf "$work/state"
  echo "{ \"${mode}_mode\": true, \"enable_language_server\": false }" >"$work/config/zed/settings.json"
  tmux_ -f /dev/null new-session -d -x 80 -y 24 -c "$project" "$binary case.txt 2>'$work/err'; cat '$work/err'; echo QUIT; sleep 60"
  expect 'NORMAL | case.txt' "$mode opens"
  if [[ $mode == helix ]]; then keys e; fi
  keys '*'; expect 'of 2' "$mode: * finds the word in this case only"
  command_ '%s//name/g'; expect '1 name TOKEN name' "$mode: and that is what gets replaced"; keys u
  command_ '%s//name/gi'; expect '1 name name name' "$mode: i replaces any case"; keys u
  command_ '%s/token/name/g'; expect '1 name name name' "$mode: a pattern of its own has smart case"; keys u
  command_ 'q!'; expect QUIT 'quits'
done
echo 'all good'
