#!/usr/bin/env bash
set -euo pipefail
source "$(dirname "$0")/smoke-lib.sh"

export XDG_CONFIG_HOME="$work/.config" XDG_DATA_HOME="$work/.data" XDG_STATE_HOME="$work/.data/state"
mkdir -p "$XDG_CONFIG_HOME/zed/themes" "$work/src/deep"
echo .config >"$work/.gitignore"; echo .data >>"$work/.gitignore"
cat >"$XDG_CONFIG_HOME/zed/themes/t.json" <<'T'
{ "name": "Smoke", "author": "t", "themes": [{ "name": "Smoke", "appearance": "dark",
  "style": { "editor.indent_guide": "#141516", "editor.indent_guide_active": "#171819",
             "editor.background": "#010203", "text": "#ddeeff",
             "syntax": { "keyword": { "color": "#0a0b0c" } } } }] }
T
cat >"$XDG_CONFIG_HOME/zed/settings.json" <<'T'
{ "helix_mode": true, "enable_language_server": false,
  "theme": { "mode": "system", "light": "One Light", "dark": "Smoke" } }
T
echo 'fn target() {}' >"$work/src/deep/needle_file.rs"
git -C "$work" init -q
seq -f 'let value_%g = "text";' 1 60 >"$work/a.rs"
commit_all "$work"
echo err >>"$work/.git/info/exclude"

mkdir -p "$work/more"; echo 'fn added() {}' >"$work/more/fresh.rs"
rm "$work/src/deep/needle_file.rs"
sed -i 's/value_1 =/first =/; s/value_40 =/fortieth =/; /value_50 /d' "$work/a.rs"
tmux_ -f /dev/null new-session -d -x 80 -y 24 -c "$work" "$binary . 2>'$work/err'; cat '$work/err'; echo QUIT; sleep 60"
expect 'Find a file' 'opens the project'
keys Space g
expect '3 changed files' 'space g lists the changed files'
expect 'a.rs  modified +2 -3' 'with what changed in them'
row=$(screen -e | grep 'a.rs' | sed -n 1p)
[[ $row =~ 38\;2\;([0-9;]+)m\+2 ]] && added=${BASH_REMATCH[1]}
[[ $row =~ 38\;2\;([0-9;]+)m-3 && ${BASH_REMATCH[1]} != "${added:?+2 has no color}" ]] || { echo 'FAILED: colors'; echo "$row" | cat -v; exit 1; }
echo 'ok: with added and removed counts in their own colors'
expect 'src/deep/needle_file.rs  deleted' 'including deleted files'
expect 'more/fresh.rs  untracked' 'and untracked ones'
echo 'fn late() {}' >"$work/more/late.rs"
expect '4 changed files' 'the list follows changes on disk'
type_ 'a.rs'; expect '> a.rs' 'filters a.rs'; keys Enter
expect ' let value_1 = "text";' 'opening one shows its old lines'
expect 'a.rs | 1:1' 'and starts at the first change'
keys ']' g
expect 'let value_40 = "text";' 'every change is expanded'
keys Space D
expect 'a.rs | 40:1' 'space D keeps the cursor in place'
without 'value_40 =' 'space D hides every change'
keys Space D
expect 'let value_40 = "text";' 'space D shows them again'
keys Space g; type_ 'needle'; expect '> src/deep/needle_file.rs' 'finds deleted'; keys Enter
expect 'fn target() {}' 'a deleted file shows its old text'
keys Space g; type_ 'fresh'; expect '> more/fresh.rs' 'finds untracked'; keys Enter
expect 'fn added() {}' 'an untracked file opens'
keys ':' q Enter
expect QUIT 'quits git session'
if [[ -e $work/src/deep/needle_file.rs ]]; then echo 'FAILED: looking at a deleted file restored it'; exit 1; fi
echo 'ok: looking at a deleted file does not restore it'

start() {
  stop; rm -rf "$XDG_STATE_HOME"
  tmux_ -f /dev/null new-session -d -x 80 -y 24 "$binary '$work/a.rs' 2>'$work/err'; cat '$work/err'; echo QUIT; sleep 60"
}

cat >"$XDG_CONFIG_HOME/zed/settings.json" <<'T'
{ "vim_mode": true, "enable_language_server": false,
  "theme": { "mode": "system", "light": "One Light", "dark": "Smoke" } }
T
printf 'foo bar\nfoobar foo\nend foo\n' >"$work/a.rs"
start
expect ' NORMAL | a.rs' 'back in vim mode'
keys '*'
expect '2 of 3' 'star finds whole words only'
keys '#'
expect '1 of 3' 'hash goes backwards'
keys v /; type_ 'end'; keys Enter d
expect '1 nd foo' 'a visual selection extends to the match'
keys ':' 'q' '!' Enter
expect QUIT 'quits vim search'

printf 'fn a() {\n    if b {\n        c();\n\n        d("    e");\n    }\n}\n' >"$work/a.rs"
start
expect '▏   if b {' 'an indented line has a guide'
expect '▏   ▏   c();' 'a nested line has two'
expect $'  4 ▏   ▏\n' 'guides continue through a blank line'
expect 'd("    e");' 'spaces inside the text have none'
keys j j
expect '38;2;20;21;22m▏' 'guides use the theme color' '' -e
expect '38;2;23;24;25m▏' 'the block with the cursor uses the active color' '' -e
keys '>' '>'
expect '▏   ▏   ▏   c();' 'indenting adds a guide'
keys ':' 'q' '!' Enter
expect QUIT 'quits indent guides'

cat >"$XDG_CONFIG_HOME/zed/settings.json" <<'T'
{ "indent_guides": { "enabled": false }, "vim_mode": true, "enable_language_server": false,
  "theme": { "mode": "system", "light": "One Light", "dark": "Smoke" } }
T
start
expect '     if b {' 'the Zed setting turns guides off'
if [[ $(screen) == *▏* ]]; then echo 'FAILED: no guides are left'; screen; exit 1; fi
echo 'ok: no guides are left'
keys ':' 'q' '!' Enter
expect QUIT 'quits'
echo 'all passed'
