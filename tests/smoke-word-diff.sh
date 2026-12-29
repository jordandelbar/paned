#!/usr/bin/env bash
set -euo pipefail
source "$(dirname "$0")/smoke-lib.sh"
export XDG_CONFIG_HOME="$work/config" XDG_DATA_HOME="$work/data" XDG_STATE_HOME="$work/state"
project=$work/project
mkdir -p "$XDG_CONFIG_HOME/zed/themes" "$project"
cat >"$XDG_CONFIG_HOME/zed/themes/word.json" <<'T'
{
  "name": "WordDiff",
  "author": "t",
  "themes": [{
    "name": "WordDiff",
    "appearance": "dark",
    "style": {
      "editor.background": "#101112",
      "text": "#ddeeff",
      "created": "#00aa00",
      "deleted": "#aa0000",
      "version_control.word_added": "#00ff00ff",
      "version_control.word_deleted": "#ff0000ff"
    }
  }]
}
T
cat >"$XDG_CONFIG_HOME/zed/settings.json" <<'S'
{
  "helix_mode": true,
  "theme": "WordDiff",
  "enable_language_server": false
}
S

printf 'fn main() {\n    let answer = old_value + 1;\n}\n' >"$project/main.rs"
git -C "$project" init -q
commit_all "$project"
printf 'fn main() {\n    let answer = new_value + 1;\n}\n' >"$project/main.rs"

start() {
  stop; rm -rf "$XDG_STATE_HOME"
  tmux_ -f /dev/null new-session -d -x 80 -y 24 -c "$project" "$binary main.rs 2>'$work/err'; cat '$work/err'; echo QUIT; sleep 60"
}

start
expect 'NORMAL | main.rs' 'opens modified file'
expect '▎' 'loads git diff'
keys Space D
expect 'old_value' 'expands modified hunk inline'

# Changed words get word_deleted / word_added backgrounds; unchanged text keeps row tint.
deleted_row=$(screen -e | grep 'old_value' | head -1)
added_row=$(screen -e | grep 'new_value' | head -1)
[[ $deleted_row == *'48;2;255;0;0m'*'old'* ]] || fail "deleted word highlighted (got: $deleted_row)"
[[ $deleted_row != *'48;2;255;0;0m'*'answer'* ]] || fail "unchanged deleted text keeps row tint"
echo 'ok: deleted word highlighted without tinting unchanged text'
[[ $added_row == *'48;2;0;255;0m'*'new'* ]] || fail "added word highlighted (got: $added_row)"
[[ $added_row != *'48;2;0;255;0m'*'answer'* ]] || fail "unchanged added text keeps row tint"
echo 'ok: added word highlighted without tinting unchanged text'

# Overview page (`space G`) also highlights changed words.
keys Space G
expect 'main.rs ─' 'opens overview'
expect 'old_value' 'overview shows deleted line'
ov_del=$(screen -e | grep 'old_value' | head -1)
ov_add=$(screen -e | grep 'new_value' | head -1)
[[ $ov_del == *'48;2;255;0;0m'*'old'* ]] || fail 'overview highlights deleted word'
[[ $ov_add == *'48;2;0;255;0m'*'new'* ]] || fail 'overview highlights added word'
echo 'ok: overview highlights changed words too'

# Respects Zed's `word_diff_enabled: false` setting.
cat >"$XDG_CONFIG_HOME/zed/settings.json" <<'S'
{
  "helix_mode": true,
  "theme": "WordDiff",
  "enable_language_server": false,
  "word_diff_enabled": false
}
S
start
expect 'NORMAL | main.rs' 'reopens with word_diff_enabled=false'
expect '▎' 'loads git diff with word diff off'
keys Space D
expect 'old_value' 'expands modified hunk with word diff off'
off_del=$(screen -e | grep 'old_value' | head -1)
off_add=$(screen -e | grep 'new_value' | head -1)
[[ $off_del != *'48;2;255;0;0m'* ]] || fail 'word_diff_enabled=false disables deleted word highlight'
[[ $off_add != *'48;2;0;255;0m'* ]] || fail 'word_diff_enabled=false disables added word highlight'
echo 'ok: word_diff_enabled=false turns word highlights off'
keys ':' q '!' Enter; expect QUIT 'quits'
echo 'all passed'
