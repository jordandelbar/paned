#!/usr/bin/env bash
# Comment layout, disk edits, clipboard fallback, and slow agent sends.
set -euo pipefail
source "$(dirname "$0")/smoke-lib.sh"
fail() { echo "FAILED: $1"; cat "$work/sent" 2>/dev/null || true; screen; exit 1; }
comment() { keys Space m; sleep 0.1; type_ "$1"; keys Enter; }

mkdir -p "$work/bin" "$work/config/zed" "$work/src"
echo '{ "helix_mode": true, "enable_language_server": false }' > "$work/config/zed/settings.json"
seq -f 'line %g' 30 > "$work/src/a.txt"
printf 'one\n\e[201~two\n' > "$work/src/b.txt"
cat > "$work/bin/hc" <<F
#!/usr/bin/env bash
agent() { echo "{\"address\":\"\$1\",\"agent\":\"\$2\",\"cwd\":\"$work\",\"state\":\"live\",\"status\":\"idle\"}"; }
own='{"address":"t1","agent":"shell","cwd":"$work","state":"live","status":"idle"}'
case "\$1 \$*" in
  get*) echo '{"address":"t1","labels":{"herdr.tab":"T","herdr.space":"S"}}';;
  *herdr.tab=T*) echo "{\"terminals\":[\$own,{\"address\":\"t2\",\"agent\":\"shell\",\"cwd\":\"/\",\"state\":\"live\"}]}";;
  *herdr.space=S*) echo "{\"terminals\":[\$own,\$(agent t3 claude)]}";;
  send*) [[ -e '$work/slow' ]] && sleep 4; echo "to \$2" > '$work/to'; printf %s "\$3" > '$work/sent';;
esac
F
chmod +x "$work/bin/hc"
start() { # start <file> <environment...>
  stop
  rm -rf "$work/state"
  local file=$1; shift
  tmux_ -f /dev/null new-session -d -x 60 -y 20 \
    "env -u HC_TERMINAL_ID XDG_CONFIG_HOME='$work/config' XDG_STATE_HOME='$work/state' PATH='$work/bin':\$PATH $* $binary '$work/src/$file' 2>'$work/err'; cat '$work/err'; echo QUIT; sleep 60"
}

start b.txt HC_TERMINAL_ID=t1
expect 'b.txt' 'opens a file with escape codes'; keys j; comment 'odd'; keys Space M; expect 'sent 1 comment' 'sends it'
! grep -q $'\e' "$work/sent" || fail 'escape codes are not passed on'; echo 'ok: escape codes are not passed on'

start b.txt HC_TERMINAL_ID=t1
expect 'b.txt' 'opens again'; comment 'rewritten'; expect 'one  💬' 'a comment on a line'
sed -i '1s/.*/completely different/' "$work/src/b.txt"
expect 'completely different  💬 rewritten' 'stays when an agent rewrites the line'
sed -i '1d' "$work/src/b.txt"; sleep 2; expect '💬 rewritten' 'and even when it deletes it'

start a.txt; rm -f "$work/sent"
expect 'a.txt' 'starts outside herdr'; tmux_ set -s set-clipboard on; comment 'copied'; keys Space M
expect 'not in herdr or tmux, so 1 comment copied' 'comments are copied outside a multiplexer'
eventually '[[ $(tmux_ show-buffer 2>/dev/null || true) == *"Comment: copied"* && ! -e "$work/sent" ]]' 'to the clipboard'

{ printf 'x%.0s' {1..90}; echo; seq -f 'line %g' 30; } | tee "$work/src/c.txt" > "$work/src/c.rs"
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
