#!/usr/bin/env bash
# A stand-in for herdr's hc, so that no real agent gets the comments.
set -euo pipefail
source "$(dirname "$0")/smoke-lib.sh"
fail() { echo "FAILED: $1"; cat "$work/sent" 2>/dev/null || true; screen; exit 1; }
comment() { keys Space m; sleep 0.1; type_ "$1"; keys Enter; }

mkdir -p "$work/bin" "$work/config/zed" "$work/src"
echo '{ "helix_mode": true, "enable_language_server": false }' > "$work/config/zed/settings.json"
seq -f 'line %g' 30 > "$work/src/a.txt"
cat > "$work/bin/hc" <<F
#!/usr/bin/env bash
agent() { echo "{\"address\":\"\$1\",\"agent\":\"\$2\",\"cwd\":\"$work\",\"state\":\"live\",\"status\":\"idle\"}"; }
own='{"address":"t1","agent":"shell","cwd":"$work","state":"live","status":"idle"}'
case "\$1 \$*" in
  get*) echo '{"address":"t1","labels":{"herdr.tab":"T","herdr.space":"S"}}';;
  *herdr.tab=T*) echo "{\"terminals\":[\$own,{\"address\":\"t2\",\"agent\":\"shell\",\"cwd\":\"/\",\"state\":\"live\"}]}";;
  *herdr.space=S*) [[ -e '$work/two' ]] && more=",\$(agent t4 codex)"; echo "{\"terminals\":[\$own,\$(agent t3 claude)\$more]}";;
  send*) [[ -e '$work/blocked' ]] && { echo 'it is asking a question' >&2; exit 1; }
    echo "to \$2" > '$work/to'; printf %s "\$3" > '$work/sent';;
esac
F
chmod +x "$work/bin/hc"
start() { # start <file> <environment...>
  stop
  [[ -n ${keep:-} ]] || rm -rf "$work/state"
  local file=$1; shift
  tmux_ -f /dev/null new-session -d -x 60 -y 20 \
    "env -u HC_TERMINAL_ID XDG_CONFIG_HOME='$work/config' XDG_STATE_HOME='$work/state' PATH='$work/bin':\$PATH $* $binary '$work/src/$file' 2>'$work/err'; cat '$work/err'; echo QUIT; sleep 60"
}
start a.txt HC_TERMINAL_ID=t1
expect 'NORMAL | a.txt' 'opens'
keys Space M; expect 'no comments to send' 'nothing to send yet'
comment 'handle zero'
expect 'line 1  💬 handle zero' 'the comment shows after its line'
expect '1 comment to send' 'and is counted'
keys j j x x; comment 'merge these'
expect 'line 4   💬 merge these' 'a comment on several lines shows on the last'
keys g g O; type_ 'new top'; keys Escape
expect '    2 line 1  💬 handle zero' 'comments move with their lines'
keys j Space m; expect '💬 handle zero' 'the prompt opens with the existing comment'
type_ ' too'; keys Enter; expect 'line 1  💬 handle zero too' 'which can be changed'
keys g e; comment 'oops'; expect '3 comments' 'a third comment'
keys Space m C-u Enter; expect '2 comments' 'emptying a comment removes it'
keys k; expect ' 💬 2' 'the bottom bar keeps counting them'
keys ':' w Enter; expect ' saved' 'saves'
! grep -q '💬' "$work/src/a.txt" || fail 'comments stay out of the file'; echo 'ok: comments stay out of the file'
keys ':' q Enter; expect 'QUIT' 'quits with comments left'
keep=1 start a.txt HC_TERMINAL_ID=t1
expect 'a.txt | 31:1' 'the cursor comes back'; keys g g; expect '💬 handle zero too' 'and the comments'; expect ' 💬 2' 'all of them'
touch "$work/blocked"; keys Space M; expect 'comments not sent: it is asking a question' 'a refusal is reported'
keys g g; expect 'handle zero too' 'and the comments are kept'
rm "$work/blocked"; keys Space M; expect 'sent 2 comments to claude' 'they go to the only agent in the space'
[[ $(screen) != *💬* ]] || fail 'sent comments disappear'; echo 'ok: sent comments disappear'
[[ $(cat "$work/to") == 'to t3' ]] || fail 'the right terminal'
diff <(cat "$work/sent"; echo) - <<'T' || fail 'the message'
Comments on the code:

src/a.txt:2
```
line 1
```
Comment: handle zero too

src/a.txt:4-5
```
line 3
line 4
```
Comment: merge these
T
echo 'ok: with file, lines, code and comment'
touch "$work/two"; comment 'for codex'; keys Space M
expect '2 agents, choose' 'with several agents it asks'
type_ codex; keys Enter; expect 'sent 1 comment to codex' 'and sends to the chosen one'
[[ $(cat "$work/to") == 'to t4' ]] || fail 'the chosen terminal'; echo 'ok: the chosen terminal'
keys Space m; type_ "$(printf 'word %.0s' $(seq 20))end"; expect 'word end' 'a long comment shows its end while typing'
keys Enter; sleep 0.2; [[ $(screen | wc -l) == 20 && $(screen) == '    1 new top'* || $(screen) == *'line 30'* ]] || fail 'and does not break the screen'; echo 'ok: and does not break the screen'
keys ':' q '!' Enter; expect 'QUIT' 'quits'
echo 'all good'
