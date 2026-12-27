#!/usr/bin/env bash
# A stand-in for herdr's hc, so that no real agent gets the comments.
set -euo pipefail
source "$(dirname "$0")/smoke-lib.sh"
fail() { echo "FAILED: $1"; cat "$work/sent" 2>/dev/null || true; screen; exit 1; }
comment() { keys Space m; sleep 0.2; type_ "$1"; keys Enter; }
git() { command git -C "$work/src" -c user.name=t -c user.email=t@t "$@"; }
export XDG_CONFIG_HOME="$work/config" XDG_DATA_HOME="$work/data" XDG_STATE_HOME="$work/state"
mkdir -p "$work/bin" "$work/config/zed" "$work/src"
echo '{ "helix_mode": true, "enable_language_server": false }' >"$work/config/zed/settings.json"
cat >"$work/bin/hc" <<F
#!/usr/bin/env bash
case "\$1 \$*" in
  get*) echo '{"address":"t1","labels":{"herdr.tab":"T"}}';;
  ls*) echo '{"terminals":[{"address":"t3","agent":"claude","cwd":"$work/src","state":"live","status":"idle"}]}';;
  send*) printf %s "\$3" >'$work/sent';;
esac
F
chmod +x "$work/bin/hc"
start() {
  stop
  tmux_ -f /dev/null new-session -d -x 80 -y 40 -c "$work/src" \
    "HC_TERMINAL_ID=t1 PATH='$work/bin':\$PATH $binary $1 2>'$work/err'; cat '$work/err'; echo QUIT; sleep 60"
}
git init -q
for file in a b; do seq -f "$file %g" 60 >"$work/src/$file.txt"; done
long=$(printf 'wrap%.0s ' $(seq 18)); printf 'one\n%s\n' "$long" >"$work/src/c.txt"
git add . && git commit -qm one
sed -i '5s/.*/new five/; 50s/.*/new fifty/' "$work/src/a.txt"
sed -i '5s/.*/other five/' "$work/src/b.txt"; sed -i '1s/.*/uno/' "$work/src/c.txt"; printf 'gone 1\ngone 2\n' >"$work/src/d.txt"; git add d.txt; git commit -qm two d.txt; rm "$work/src/d.txt"

start a.txt; expect 'NORMAL | a.txt' 'opens'; sleep 1
keys Space G; expect ' b.txt ───' 'the page with all changes'
keys ']' g; comment 'why five?'
expect 'new five  💬 why five?' 'a comment on the page'
[[ $(screen | grep -c '💬 why') == 1 ]] || fail 'only in its own file'; echo 'ok: only in its own file, though both have a line 5'
keys ']' g ']' g; expect 'b.txt | 5:' 'moves to the other file'
comment 'and this?'; expect 'other five  💬 and this?' 'a comment there'
expect ' 💬 2' 'both are counted'
keys Space m; expect '💬 and this?' 'opens again to be changed'; type_ ' really'; keys Enter
expect '💬 and this? really' 'and is'; expect ' 💬 2' 'without adding one'
keys g g j j j j j j x; comment 'last before the gap'
expect 'a 8   💬 last before the gap' 'on a whole line before a gap'
keys Escape g e k k; comment 'why remove it?'; expect '💬 why remove it?' 'on a removed line'
keys g g ']' g ']' g ']' g ']' g; expect 'c.txt | 1:' 'moves on'; keys j; comment 'long one'; expect '💬 long one' 'on a line that wraps'
keys g Space; expect 'NORMAL | c.txt | 2:' 'g space opens the file on that line in helix mode'
expect '💬 long one' 'with its comment'; without 'why five' 'and no others'
keys C-o; expect 'NORMAL | [all changes] | c.txt | 2:' 'ctrl-o goes back'
keys g g v; for _ in $(seq 25); do keys j; done; keys Space m
expect 'select lines of one file to comment on' 'not across files'
keys Escape Escape ':' q Enter; expect QUIT 'quits with comments left'
start a.txt; expect 'NORMAL | a.txt' 'starts again'; keys ':' q Enter; expect QUIT 'and quits'
start ''; expect ' 💬 5' 'the comments come back'; sleep 1
keys Space G; expect '💬 and this? really' 'on the page too'
keys Space M; expect 'sent 5 comments to claude' 'all go at once'
without '💬' 'and are gone from the page'
diff <(cat "$work/sent"; echo) - <<T || fail 'the message'
Comments on the code:

a.txt:5
\`\`\`
new five
\`\`\`
Comment: why five?

b.txt:5
\`\`\`
other five
\`\`\`
Comment: and this? really

a.txt:8
\`\`\`
a 8
\`\`\`
Comment: last before the gap

d.txt:1, removed here:
\`\`\`
gone 1
\`\`\`
Comment: why remove it?

c.txt:2
\`\`\`
$long
\`\`\`
Comment: long one
T
echo 'ok: with the right files and lines, and no icons'
echo 'all good'
