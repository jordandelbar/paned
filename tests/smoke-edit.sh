#!/usr/bin/env bash
set -euo pipefail
source "$(dirname "$0")/smoke-lib.sh"
export XDG_CONFIG_HOME="$work/config" XDG_DATA_HOME="$work/data" XDG_STATE_HOME="$work/state"
project=$work/project
mkdir -p "$XDG_CONFIG_HOME/zed" "$project/src"
echo '{ "helix_mode": true, "enable_language_server": false }' >"$XDG_CONFIG_HOME/zed/settings.json"
printf 'fn existing() {}\n' >"$project/src/existing.rs"
printf 'fn extra() {}\n' >"$project/src/extra.rs"
git -C "$project" init -q
commit_all "$project"

tmux_ -f /dev/null new-session -d -x 90 -y 24 -c "$project" "$binary . 2>'$work/err'; cat '$work/err'; echo QUIT; sleep 60"
expect 'Find a file' 'opens project'

# Tab completion completes directories and cycles files.
keys ':'; type_ 'e s'; keys Tab
expect ':e src/' 'tab completes directory'
keys Tab
expect ':e src/ex' 'tab completes common prefix'
keys Tab
expect ':e src/existing.rs' 'tab picks first match'
keys Enter
expect 'fn existing() {}' ':e opens existing file'
expect 'NORMAL | src/existing.rs' 'shows opened file in status bar'

# :e creates a brand new file in an existing directory.
keys ':'; type_ 'e src/brand_new.rs'; keys Enter
expect 'NORMAL | src/brand_new.rs' ':e opens missing file'
keys i; type_ 'pub fn created() {}'; keys Escape ':' w Enter
expect ' saved' ':w saves the new file'
grep -qF 'pub fn created() {}' "$project/src/brand_new.rs"
echo 'ok: :e + :w writes new file to disk'

# :e creates missing parent directories only on save.
keys ':'; type_ 'e nested/deep/dir/leaf.rs'; keys Enter
expect 'NORMAL | nested/deep/dir/leaf.rs' ':e opens path with missing parent directories'
[[ ! -d "$project/nested" ]] || fail 'missing parent directories should not be created before :w'
echo 'ok: parent dirs not created before :w'
keys i; type_ 'fn leaf() {}'; keys Escape ':' w Enter
expect ' saved' ':w creates parent dirs and saves'
grep -qF 'fn leaf() {}' "$project/nested/deep/dir/leaf.rs"
echo 'ok: :w created nested parent dirs and saved file'

# :o alias works too.
keys ':'; type_ 'o src/extra.rs'; keys Enter
expect 'fn extra() {}' ':o opens another file'

# Opening a directory reports an error instead of crashing.
keys ':'; type_ 'e src'; keys Enter
expect 'src is a directory' ':e refuses directories'

# :e without arguments reloads, and :e! discards unsaved edits.
keys Escape i; type_ '// dirty '; keys Escape
keys ':'; type_ 'e'; keys Enter
expect 'unsaved changes (:e!' ':e refuses to discard dirty buffer'
keys ':'; type_ 'e!'; keys Enter
expect 'reloaded' ':e! reloads discarding changes'
without '// dirty' 'dirty edits are gone after :e!'

# :e on an existing open file switches back to its tab.
keys ':'; type_ 'e src/existing.rs'; keys Enter
expect 'fn existing() {}' ':e switches back to already open file'

keys ':'; type_ 'q!'; keys Enter
expect QUIT 'quits'
echo 'all passed'
