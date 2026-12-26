#!/usr/bin/env bash
# Comments for the agent, with a stand-in for herdr's hc so that no real agent gets them.
set -euo pipefail
unset WAYLAND_DISPLAY DISPLAY
cd "$(dirname "$0")"
binary=$PWD/target/debug/zedlib
work=$(mktemp -d)
session=zedlib-comments-$$
tmux_() { tmux -L "$session" "$@"; }
trap 'tmux_ kill-server 2>/dev/null || true; rm -rf "$work"' EXIT
screen() { tmux_ capture-pane -p; }
keys() { for key in "$@"; do tmux_ send-keys "$key"; sleep 0.05; done; }
fail() { echo "FAILED: $1"; cat "$work/sent" 2>/dev/null || true; screen; exit 1; }
expect() {
  for _ in $(seq 50); do [[ $(screen) == *"$1"* ]] && { echo "ok: $2"; return; }; sleep 0.1; done
  fail "$2 (no '$1')"
}
comment() { keys Space m; sleep 0.2; tmux_ send-keys -l "$1"; keys Enter; }

mkdir -p "$work/bin" "$work/config/zed" "$work/src"
echo '{ "helix_mode": true }' > "$work/config/zed/settings.json"
seq -f 'line %g' 30 > "$work/src/a.txt"
printf 'one\n\e[201~two\n' > "$work/src/b.txt"
cat > "$work/bin/hc" <<F
#!/usr/bin/env bash
agent() { echo "{\"address\":\"\$1\",\"agent\":\"\$2\",\"cwd\":\"$work\",\"state\":\"live\",\"status\":\"idle\"}"; }
own='{"address":"t1","agent":"shell","cwd":"$work","state":"live","status":"idle"}'
case "\$1 \$*" in
  get*) echo '{"address":"t1","labels":{"herdr.tab":"T","herdr.space":"S"}}';;
  *herdr.tab=T*) echo "{\"terminals\":[\$own,{\"address\":\"t2\",\"agent\":\"shell\",\"cwd\":\"/\",\"state\":\"live\"}]}";;
  *herdr.space=S*) [[ -e '$work/two' ]] && more=",\$(agent t4 codex)"; echo "{\"terminals\":[\$own,\$(agent t3 claude)\$more]}";;
  send*) [[ -e '$work/blocked' ]] && { echo 'it is asking a question' >&2; exit 1; }
    [[ -e '$work/slow' ]] && sleep 4; echo "to \$2" > '$work/to'; printf %s "\$3" > '$work/sent';;
esac
F
chmod +x "$work/bin/hc"
start() { # start <file> <environment...>
  tmux_ kill-server 2>/dev/null || true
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
keys g g O; tmux_ send-keys -l 'new top'; keys Escape; sleep 0.7
expect '    2 line 1  💬 handle zero' 'comments move with their lines'
keys j Space m; expect '💬 handle zero' 'the prompt opens with the existing comment'
tmux_ send-keys -l ' too'; keys Enter; expect 'line 1  💬 handle zero too' 'which can be changed'
keys g e; comment 'oops'; expect '3 comments' 'a third comment'
keys Space m C-u Enter; expect '2 comments' 'emptying a comment removes it'
keys k; expect ' 💬 2' 'the bottom bar keeps counting them'
keys ':' w Enter; expect 'saved' 'saves'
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
tmux_ send-keys -l codex; keys Enter; expect 'sent 1 comment to codex' 'and sends to the chosen one'
[[ $(cat "$work/to") == 'to t4' ]] || fail 'the chosen terminal'; echo 'ok: the chosen terminal'
keys Space m; tmux_ send-keys -l "$(printf 'word %.0s' $(seq 20))end"; expect 'word end' 'a long comment shows its end while typing'
keys Enter; sleep 0.3; [[ $(screen | wc -l) == 20 && $(screen) == '    1 new top'* || $(screen) == *'line 30'* ]] || fail 'and does not break the screen'; echo 'ok: and does not break the screen'
keys ':' q '!' Enter; expect 'QUIT' 'quits'

start b.txt HC_TERMINAL_ID=t1; rm "$work/two"
expect 'b.txt' 'opens a file with escape codes'; keys j; comment 'odd'; keys Space M; expect 'sent 1 comment' 'sends it'
! grep -q $'\e' "$work/sent" || fail 'escape codes are not passed on'; echo 'ok: escape codes are not passed on'

start b.txt HC_TERMINAL_ID=t1
expect 'b.txt' 'opens again'; comment 'rewritten'; expect 'one  💬' 'a comment on a line'
sed -i '1s/.*/completely different/' "$work/src/b.txt"
expect 'completely different  💬 rewritten' 'stays when an agent rewrites the line'
sed -i '1d' "$work/src/b.txt"; sleep 3; expect '💬 rewritten' 'and even when it deletes it'

start a.txt; rm "$work/sent"
expect 'a.txt' 'starts outside herdr'; tmux_ set -s set-clipboard on; comment 'copied'; keys Space M
expect 'not in herdr, so 1 comment copied' 'comments are copied outside herdr'
sleep 0.3; [[ $(tmux_ show-buffer) == *'Comment: copied' && ! -e "$work/sent" ]] || fail 'to the clipboard'; echo 'ok: to the clipboard'

# Long comments and long lines, which wrap in text files but not in code.
{ printf 'x%.0s' {1..100}; echo; seq -f 'line %g' 30; } | tee "$work/src/c.txt" > "$work/src/c.rs"
start c.txt HC_TERMINAL_ID=t1
expect 'c.txt' 'opens a file with a wrapped line'; comment 'first words and then many more of them until the very last'
expect $'xxx  💬 first' 'the comment follows the last part of the line'
expect $'…\n    2 ╭─' 'and the box goes under it'
keys ':' q '!' Enter; expect QUIT 'quits'
start c.rs HC_TERMINAL_ID=t1
expect 'c.rs' 'opens a file with a cut line'; comment 'first words and then many more of them until the very last'
expect $'\n    3 │ 💬 first words and then many more of them until' 'the box shows a comment that has no room'
expect $'\n    4 │ the very last' 'to its end, beside the line numbers'
keys j; expect 'xxx  💬…' 'the icon stays visible after a long line'
[[ $(screen) != *'very last'* ]] || fail 'the box closes on other lines'; echo 'ok: the box closes on other lines'
comment "$(printf 'y%.0s' {1..70})end"; expect 'yyyend' 'the box breaks a word longer than a line'
expect 'yyy…' 'and the line shows that more follows'
keys j; comment 'short'; expect 'line 2  💬 short' 'a short comment'
[[ $(screen | grep -c short) == 1 ]] || fail 'needs no box'; echo 'ok: needs no box'
touch "$work/slow"; keys Space M; expect 'sending 3 comments' 'starts sending'
expect "waiting: a draft in claude's prompt?" 'a slow send says what it may be waiting for'
expect 'sent 3 comments to claude' 'and still arrives'
echo 'all good'
