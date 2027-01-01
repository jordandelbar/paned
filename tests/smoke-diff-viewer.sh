#!/usr/bin/env bash
set -euo pipefail
source "$(dirname "$0")/smoke-lib.sh"
export XDG_CONFIG_HOME="$work/config" XDG_DATA_HOME="$work/data" XDG_STATE_HOME="$work/state"
export XDG_RUNTIME_DIR="$work/runtime"
project=$work/project
mkdir -p "$XDG_CONFIG_HOME/zed/themes" "$XDG_RUNTIME_DIR" "$project"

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

# Create a repo with two historic commits to inspect.
printf 'fn alpha() {\n    let x = old_name + 1;\n}\n' >"$project/alpha.rs"
printf 'fn beta() {\n    let y = 1;\n}\n' >"$project/beta.rs"
git -C "$project" init -q
commit_all "$project"

printf 'fn alpha() {\n    let x = new_name + 1;\n}\n' >"$project/alpha.rs"
git -C "$project" add alpha.rs
git -C "$project" -c user.name=t -c user.email=t@t -c commit.gpgsign=false commit -qm "feat: rename alpha variable"
commit1=$(git -C "$project" rev-parse HEAD)

printf 'fn beta() {\n    let y = 42;\n}\n' >"$project/beta.rs"
git -C "$project" add beta.rs
git -C "$project" -c user.name=t -c user.email=t@t -c commit.gpgsign=false commit -qm "fix: update beta constant"
commit2=$(git -C "$project" rev-parse HEAD)

# 1. Piped standalone `--diff` mode (`git show ... | paned --diff`).
tmux_ -f /dev/null new-session -d -x 100 -y 24 -c "$project" \
  "git show '$commit1' | '$paned' --diff 2>'$work/err'; cat '$work/err'; echo QUIT; sleep 60"
expect 'alpha.rs ─' 'piped --diff shows file header'
expect 'old_name' 'piped --diff shows deleted line'
expect 'new_name' 'piped --diff shows added line'
expect 'read-only' 'piped --diff shows read-only status'
expect 'feat: rename alpha' 'piped --diff infers commit title'

# Word-level highlights work inside the read-only diff view.
deleted_row=$(screen -e | grep 'old_name' | sed -n 1p)
added_row=$(screen -e | grep 'new_name' | sed -n 1p)
[[ $deleted_row == *'48;2;255;0;0m'*'old'* ]] || fail "diff viewer highlights deleted word (got: $deleted_row)"
[[ $added_row == *'48;2;0;255;0m'*'new'* ]] || fail "diff viewer highlights added word (got: $added_row)"
echo 'ok: read-only diff viewer highlights changed words'

# Read-only protection: `:w` and `:%s` refuse edits, and typing does not mutate text.
keys ':' w Enter
expect 'buffer is read-only' ':w refused on read-only diff'
keys ':' '%' s '/' new_name '/' hacked '/' g Enter
expect 'buffer is read-only' ':%s refused on read-only diff'
keys i X Y Z Escape
without 'XYZ' 'typing does not mutate read-only diff'

# Pressing Enter jumps to the live file on disk.
keys j j Enter
expect 'NORMAL | alpha.rs' 'Enter opens live file on disk from diff view'
keys ':' q Enter
expect QUIT 'quits standalone --diff'

# 2. Live sibling pane (`--send-diff`) updates a single `[diff]` tab in place.
stop
rm -rf "$XDG_STATE_HOME"
mkdir -p "$work/bin"
cat >"$work/bin/wl-copy" <<'C'
#!/usr/bin/env bash
cat >"$CLIP_FILE"
C
chmod +x "$work/bin/wl-copy"; cp "$work/bin/wl-copy" "$work/bin/pbcopy"
tmux_ -f /dev/null new-session -d -x 100 -y 24 -c "$project" \
  "PATH='$work/bin':\$PATH WAYLAND_DISPLAY=1 CLIP_FILE='$work/clip' $binary alpha.rs 2>'$work/err'; cat '$work/err'; echo QUIT; sleep 60"
expect 'NORMAL | alpha.rs' 'opens normal paned instance'

# Wait for IPC socket to appear.
for _ in $(seq 50); do
  ls "$XDG_RUNTIME_DIR/paned/"*.sock >/dev/null 2>&1 && break
  sleep 0.1
done

(cd "$project" && git show "$commit1" | "$paned" --send-diff)
expect 'old_name' '--send-diff opens commit 1 in running paned'
expect 'read-only' '--send-diff tab is read-only'

# Sending commit 2 replaces the same [diff] tab in place (no duplicate diff tabs).
(cd "$project" && git show "$commit2" | "$paned" --send-diff --title "second commit")
expect '[diff: second commit]' '--send-diff updates tab title in place'
expect 'let y = 42;' '--send-diff shows commit 2 content'
without 'old_name' 'commit 1 content replaced in place'
tab_bar=$(screen | sed -n 1p)
[[ $tab_bar == *'alpha.rs'* && $tab_bar == *'[diff: second commit]'* ]] || fail "tab bar keeps alpha.rs and one diff tab (got: $tab_bar)"
echo 'ok: tab bar preserves open file and single replaced diff tab'

# Commenting on a read-only diff includes the diff title when copied/sent.
keys Space m
type_ 'explain this change'
keys Enter
expect '1 comment to send' 'creates comment on read-only diff'
keys Space M
expect 'copied instead' 'copies comment with diff context'
grep -Fq '(in diff: second commit)' "$work/clip" || fail "comment includes diff title (got: $(cat "$work/clip" 2>/dev/null || true))"
echo 'ok: comment on read-only diff includes diff title'

# Closing the diff tab returns to the original file untouched.
keys ':' b c Enter
expect 'NORMAL | alpha.rs' ':bc closes diff tab and returns to alpha.rs'

# 3. Regression: malformed UTF-8 commit ID over `--send-diff` must not crash paned.
printf 'commit aaaaaaaé note\n\n    utf8 id\n\ndiff --git a/alpha.rs b/alpha.rs\n--- a/alpha.rs\n+++ b/alpha.rs\n@@ -1 +1 @@\n-old\n+new\n' \
  | (cd "$project" && "$paned" --send-diff)
expect 'aaaaaaaé' 'multibyte UTF-8 commit ID does not crash running paned'

# Leaving an unsent comment on a diff warns on :q and discards on :q!.
keys Space m
type_ 'unsent diff note'
keys Enter
expect '1 comment to send' 'creates unsent comment on diff'
keys ':' q Enter
expect 'unsent 1 comment on diff' ':q warns about unsent diff comment'
keys ':' b c Enter
keys ':' q '!' Enter
expect QUIT 'quits after discarding unsent diff comment'

# 4. Regression: standalone `--diff` must not erase saved project comments.
stop
rm -rf "$XDG_STATE_HOME"
tmux_ -f /dev/null new-session -d -x 100 -y 24 -c "$project" \
  "$binary alpha.rs 2>'$work/err'; cat '$work/err'; echo QUIT; sleep 60"
expect 'NORMAL | alpha.rs' 'opens project to save a comment'
keys Space m
type_ 'keep me'
keys Enter
expect '1 comment to send' 'saves project comment'
keys ':' q Enter
expect QUIT 'quits project with saved comment'

stop
tmux_ -f /dev/null new-session -d -x 100 -y 24 -c "$project" \
  "git show '$commit1' | '$paned' --diff 2>'$work/err'; cat '$work/err'; echo QUIT; sleep 60"
expect 'alpha.rs ─' 'opens standalone --diff in same project'
keys ':' q Enter
expect QUIT 'quits standalone --diff cleanly'

stop
tmux_ -f /dev/null new-session -d -x 100 -y 24 -c "$project" \
  "$binary 2>'$work/err'; cat '$work/err'; echo QUIT; sleep 60"
expect 'keep me' 'saved comment survives standalone --diff'
keys ':' q Enter
expect QUIT 'quits after verifying saved comment'

# 5. Regression: Git octal-escaped non-ASCII filename decodes and Enter opens the live file.
printf 'bonjour\n' >"$project/café.txt"
git -C "$project" add 'café.txt'
git -C "$project" -c user.name=t -c user.email=t@t -c commit.gpgsign=false commit -qm "add cafe"
printf 'bonsoir\n' >"$project/café.txt"
git -C "$project" add 'café.txt'
git -C "$project" -c user.name=t -c user.email=t@t -c commit.gpgsign=false commit -qm "edit cafe"
cafe_commit=$(git -C "$project" rev-parse HEAD)

stop
tmux_ -f /dev/null new-session -d -x 100 -y 24 -c "$project" \
  "git -c core.quotepath=true show '$cafe_commit' | '$paned' --diff 2>'$work/err'; cat '$work/err'; echo QUIT; sleep 60"
expect 'café.txt ─' 'decodes Git octal-escaped non-ASCII filename'
expect 'bonsoir' 'shows non-ASCII file diff content'
keys j Enter
expect 'NORMAL | café.txt' 'Enter opens live non-ASCII file on disk'
keys ':' q Enter
expect QUIT 'quits after opening non-ASCII file'

# 6. Regression: merge commit with resolved conflict reports merge diff unsupported.
git -C "$project" checkout -qb side HEAD~1
printf 'side version\n' >"$project/conflict.txt"
git -C "$project" add conflict.txt
git -C "$project" -c user.name=t -c user.email=t@t -c commit.gpgsign=false commit -qm "side change"
git -C "$project" checkout -q -
printf 'main version\n' >"$project/conflict.txt"
git -C "$project" add conflict.txt
git -C "$project" -c user.name=t -c user.email=t@t -c commit.gpgsign=false commit -qm "main change"
git -C "$project" -c user.name=t -c user.email=t@t -c commit.gpgsign=false merge --no-commit side 2>/dev/null || true
printf 'resolved version\n' >"$project/conflict.txt"
git -C "$project" add conflict.txt
git -C "$project" -c user.name=t -c user.email=t@t -c commit.gpgsign=false commit -qm "merge side"
merge_commit=$(git -C "$project" rev-parse HEAD)

stop
tmux_ -f /dev/null new-session -d -x 100 -y 24 -c "$project" \
  "git show '$merge_commit' | '$paned' --diff 2>'$work/err'; cat '$work/err'; echo QUIT; sleep 60"
expect 'conflict.txt ─' 'shows conflicted file header for merge commit'
expect 'merge diff not supported' 'reports combined merge diff as unsupported'
without 'no text changes' 'does not claim merge conflict has no text changes'
keys ':' q Enter
expect QUIT 'quits merge diff view'

echo 'all passed'
