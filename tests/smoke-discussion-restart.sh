#!/usr/bin/env bash
# Discussions are saved with the session.
set -euo pipefail
source "$(dirname "$0")/smoke-lib.sh"
export XDG_RUNTIME_DIR="$work" XDG_CONFIG_HOME="$work/config" XDG_DATA_HOME="$work/data" XDG_STATE_HOME="$work/state"
mkdir -p "$work/config/zed"
echo '{ "vim_mode": true, "enable_language_server": false }' > "$work/config/zed/settings.json"
seq -f 'line %g' 40 > "$work/a.txt"; seq -f 'other %g' 9 > "$work/b.txt"
start() { # start <argument...>
  stop
  tmux_ -f /dev/null new-session -d -x 90 -y 24 -c "$work" \
    "env -u HC_TERMINAL_ID $binary $* 2>'$work/err'; cat '$work/err'; echo QUIT; sleep 60"
  tmux_ set -s set-clipboard on
}
open() { start a.txt; expect 'NORMAL | a.txt' 'opens'; }
bar() { screen | tail -1; }
tmux_buffer() { tmux_ show-buffer 2>/dev/null; }
ask() { # ask <question> [answer]
  keys Space q; type_ "$1"; keys Enter; expect 'question copied' "asks $1"
  eventually "[[ \$(tmux_buffer) == *'Question: $1'* ]]" 'it is on the clipboard'
  [[ -z ${2:-} ]] || {
    "${PANED_TEST_BINARY:-$paned}" reply "$(tmux_buffer | sed -n '1s/^\[Paned question \(.*\)\]$/\1/p')" "$2"
    expect "│ ${2//\*/}" 'the answer is shown'
  }
}
open
keys 3 G; ask 'Why three?' 'It was **free**.'
keys 6 G; ask 'Why six?' 'No idea.'; keys Space Q; expect '✓ resolved' 'one is resolved'
keys 9 G; ask 'Why nine?' 'For luck.'; keys Space A; expect '✓ archived' 'and one archived'
# The terminal is closed without quitting.
eventually "grep -q 'For luck' '$work'/state/paned/*.json" 'saved right away'
stop; sed -i '1i new line' "$work/a.txt"; open
expect 'line 3  💭 Agent answered' 'back on the line, which has moved'
expect 'line 6  ✓ resolved' 'with the resolved one'; expect 'line 9  ✓ archived' 'and the archived one'
[[ $(bar) == *'💭 1'* ]] || fail 'counts only the open one'
keys 4 G; expect '│ It was ' 'with the answer'; without '**free**' 'in Markdown'
# A comment from before a restart still resolves its discussion.
keys Space m; expect 'with discussion' 'a comment takes it along'; type_ 'change it'; keys Enter
expect '1 comment to send' 'to be sent later'
keys ':' q Enter; expect QUIT 'quits without a warning'
open
expect 'change it' 'the comment is back'; keys Space M; expect '1 comment copied' 'and sent'
expect 'line 3  ✓ resolved' 'which resolves the discussion'
# No answer can arrive after quitting.
keys 2 0 G; ask 'Waiting?'
keys ':' q Enter; expect 'waiting for 1 answer (:q! quits and keeps the question)' 'quitting warns'
keys ':' q '!' Enter; expect QUIT 'quits anyway'
open; expect '💭 unsent' 'the question is unsent'
keys 2 0 G Space q; eventually '[[ $(bar) == "💭 Waiting?"* ]]' 'and can be sent again'; keys C-u Enter
expect 'unsent question removed' 'or removed'
# A file that is gone for now, as on another branch.
keys ':'; type_ 'e b.txt'; keys Enter; expect 'other 1' 'another file'
keys 2 G; ask 'Why other?' 'It differs.'; keys ':' q Enter; expect QUIT 'quits'
mv "$work/b.txt" "$work/away"; start a.txt
expect '1 open discussion not shown, as the file is gone' 'says what is missing'
keys 1 5 G; ask 'Here?' 'Here.'; keys ':' q Enter; expect QUIT 'and saves another one'
mv "$work/away" "$work/b.txt"; start b.txt
expect 'other 2  💭 Agent answered' 'it is back with the file'
# Deleting one.
keys 2 G; expect '│ It differs.' 'its box'
keys ':'; type_ forget; keys Enter; expect 'still open (:forget! deletes it anyway)' 'an open one is not deleted by accident'
expect '│ It differs.' 'and is still there'
keys Space A; expect '✓ archived' 'once archived'; keys ':'; type_ forget; keys Enter
expect 'discussion deleted' 'it can be deleted'; without 'archived' 'with its marker'
eventually "! grep -q 'It differs' '$work'/state/paned/*.json" 'also from disk'
grep -q 'It was' "$work"/state/paned/*.json || fail 'the other ones stay'
keys ':'; type_ forget; keys Enter; expect 'no discussion here' 'nothing is left to delete'
keys 7 G; ask 'Open?' 'Still.'; keys ':'; type_ 'forget!'; keys Enter
expect 'discussion deleted' 'an open one too, with !'
eventually "! grep -q 'Still\.' '$work'/state/paned/*.json" 'from disk as well'
# What cannot be saved is not lost without a warning.
keys 5 G; ask 'Unsaved?' 'Yes.'; chmod -w "$work/state/paned"; keys Space Q
keys ':' q Enter; expect 'session not saved' 'quitting fails'; expect ':q! quits anyway' 'and says how to'
chmod +w "$work/state/paned"; keys ':' q Enter; expect QUIT 'quits once it is saved'
printf -- '--- a/b.txt\n+++ b/b.txt\n@@ -1,2 +1,2 @@\n-old\n+other 1\n other 2\n' > "$work/file.patch"
start --diff file.patch
expect 'other 1' 'a patch'; keys g g j; ask 'Patch?'
keys ':' q Enter; expect '1 open discussion would be lost' 'has no session to save them in'
echo 'all good'
