#!/usr/bin/env bash
# Trust boundary regressions: loose files, nested .zed, and outside-project replace.
set -euo pipefail
source "$(dirname "$0")/smoke-lib.sh"
binary=$paned
export XDG_CONFIG_HOME="$work/config" XDG_DATA_HOME="$work/data" XDG_STATE_HOME="$work/state"
project=$work/project
mkdir -p "$XDG_CONFIG_HOME/zed" "$project"

# Regression 1 & 3: loose file / unpacked tarball (no .git, no .zed) stays restricted even when
# another unrelated project is trusted, and :trust does NOT persist its parent folder.
tarball=$work/tarball
tarball_marker=$work/tarball-lsp
mkdir -p "$tarball/src"
printf '[package]\nname = "tarball"\nversion = "0.1.0"\nedition = "2021"\n' >"$tarball/Cargo.toml"
printf 'fn main() {}\n' >"$tarball/src/main.rs"
cat >"$work/tarball-lsp.sh" <<F
#!/bin/sh
touch "$tarball_marker"
cat >/dev/null
F
chmod +x "$work/tarball-lsp.sh"
cat >"$XDG_CONFIG_HOME/zed/settings.json" <<F
{
  "helix_mode": true,
  "lsp": {
    "rust-analyzer": {
      "binary": {
        "path": "$work/tarball-lsp.sh"
      }
    }
  }
}
F
# Pre-trust an unrelated project in trusted.json.
mkdir -p "$XDG_STATE_HOME/paned"
printf '["%s"]\n' "$project" >"$XDG_STATE_HOME/paned/trusted.json"

stop
tmux_ -f /dev/null new-session -d -x 100 -y 24 -c "$tarball" "$binary '$tarball/src/main.rs' 2>'$work/err'; cat '$work/err'; echo QUIT; sleep 60"
expect 'restricted (:trust)' 'unpacked tarball file opens in restricted mode'
sleep 1.2
[[ ! -e $tarball_marker ]] || fail 'unpacked tarball must not start language server while restricted'
echo 'ok: unpacked tarball does not start LSP while restricted'

keys ':'; type_ 'trust'; keys Enter
expect 'trusted for this session (no project folder to save)' ':trust on loose file does not save parent'
eventually "[[ -e '$tarball_marker' ]]" ':trust on loose file unblocks LSP for this session'
if grep -qF "$tarball" "$XDG_STATE_HOME/paned/trusted.json"; then
  fail ':trust on loose file must not persist its parent folder'
fi
echo 'ok: :trust on loose file does not persist parent folder'
keys ':'; type_ 'q!'; keys Enter; expect QUIT 'quits'

# Reopening the loose file starts restricted again.
rm -f "$tarball_marker"
stop
tmux_ -f /dev/null new-session -d -x 100 -y 24 -c "$tarball" "$binary '$tarball/src/main.rs' 2>'$work/err'; cat '$work/err'; echo QUIT; sleep 60"
expect 'restricted (:trust)' 'loose file reopens restricted'
keys ':'; type_ 'q!'; keys Enter; expect QUIT 'quits'

# Regression 2: nested .zed inside a .git repo does not shrink the project root.
mono=$work/monorepo
mkdir -p "$mono/crate/.zed"
printf 'root\n' >"$mono/root.txt"
printf '{}' >"$mono/crate/.zed/settings.json"
printf 'pub fn f() {}\n' >"$mono/crate/lib.rs"
git -C "$mono" init -q
commit_all "$mono"
echo '{ "helix_mode": true, "enable_language_server": false }' >"$XDG_CONFIG_HOME/zed/settings.json"

stop
tmux_ -f /dev/null new-session -d -x 100 -y 24 -c "$mono/crate" "$binary --trust lib.rs 2>'$work/err'; cat '$work/err'; echo QUIT; sleep 60"
expect 'NORMAL | crate/lib.rs' 'nested .zed keeps repo root path'
keys Space f
expect 'root.txt' 'file picker still sees files at the git repo root'
keys Escape ':'; type_ 'q!'; keys Enter; expect QUIT 'quits'

# Regression 4: project-wide search & replace never touches an open file outside the project.
outside=$work/outside.txt
printf 'unique_token\n' >"$outside"
printf 'unique_token\n' >"$mono/root.txt"
# Open both an inside file and an outside file via a saved session (visible single-file worktree).
session_file="$XDG_STATE_HOME/paned/${mono//\//%}.json"
mkdir -p "$XDG_STATE_HOME/paned"
cat >"$session_file" <<F
{
  "files": [
    { "path": "$mono/root.txt", "row": 0, "column": 0 },
    { "path": "$outside", "row": 0, "column": 0, "unsaved": { "text": "unique_token\n", "written": null } }
  ],
  "active": "$mono/root.txt",
  "comments": []
}
F
stop
tmux_ -f /dev/null new-session -d -x 100 -y 24 -c "$mono" "$binary --trust . 2>'$work/err'; cat '$work/err'; echo QUIT; sleep 60"
expect 'NORMAL | root.txt' 'opens repo with outside file also loaded'
keys Space '/'; type_ 'unique_token'; expect 'match 1 of 1' 'project search only matches inside the project'; keys Enter
expect '[search results]' 'enters search results page'
keys ':'; type_ '%s//changed_token/g'; keys Enter
expect 'replaced on' 'replaces inside project'
keys ':'; type_ 'wa'; keys Enter
expect ' saved' 'saves replaced files'
grep -qF 'changed_token' "$mono/root.txt" || fail 'project file should be updated'
grep -qF 'unique_token' "$outside" || fail 'outside file must not be modified by project replace'
echo 'ok: project-wide replace does not touch open files outside the project'
keys ':'; type_ 'q!'; keys Enter; expect QUIT 'quits'
echo 'all passed'
