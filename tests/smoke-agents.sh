#!/usr/bin/env bash
# Pi, Antigravity and Vibe answer next to the code too, from a new chat or a copy of their own.
# The ones here are stand-ins, but what they have open is found as it is for the real ones.
set -euo pipefail
source "$(dirname "$0")/smoke-lib.sh"
export XDG_RUNTIME_DIR="$work" XDG_CONFIG_HOME="$work/config" XDG_DATA_HOME="$work/data" XDG_STATE_HOME="$work/state"
export COLORFGBG="0;15" HOME="$work.home" PATH="$work/bin:$PATH" HC_TERMINAL_ID=t1
export PI_CODING_AGENT_DIR="$work/pi"
unset PI_CODING_AGENT_SESSION_DIR
# What somebody has in their own settings must not win.
export VIBE_SESSION_LOGGING__SAVE_DIR="$work/vibe" vibe_session_logging__save_dir="$work/vibe"
mkdir -p "$work/bin" "$work/config/zed" "$work/elsewhere"
echo '{ "helix_mode": true, "enable_language_server": false }' > "$work/config/zed/settings.json"
printf 'one();\ntwo();\nthree();\nfour();\nfive();\nsix();\nseven();\neight();\nnine();\nten();\neleven();\ntwelve();\n' > "$work/lines.rs"
cat > "$work/bin/hc" <<'F'
#!/bin/sh
cd "$XDG_RUNTIME_DIR"
case "$1" in
  get) echo "{\"labels\":{\"herdr.tab\":\"T\"},\"title\":\"$(cat title)\",\"status\":{},\"foreground\":{\"pid\":$(cat pid)}}";;
  ls) echo "{\"terminals\":[{\"address\":\"t2\",\"agent\":\"$(cat agent)\",\"status\":\"idle\",\"cwd\":\"$PWD\"}]}";;
  read) cat screen;;
  send) echo "$2" >> sends;;
esac
F
# Each of these only answers to what keeps it from writing anything.
cat > "$work/bin/pi" <<'F'
#!/bin/sh
set -eu
if [ "${1-}" = open ]; then sleep 300 & trap "kill $!" TERM; wait; exit; fi
echo "$*" > "$XDG_RUNTIME_DIR/asked"
[ -z "${HC_TERMINAL_ID-}" ] && [ "$PWD" = "$XDG_RUNTIME_DIR" ]
options='--print --no-mcp --tools read,grep,find,ls'
case "$*" in
  "$options --no-session") echo 'New pi.';;
  "$options --fork $XDG_RUNTIME_DIR/pi/sessions/"*.jsonl" --session-dir "*) [ -d "$8" ] && [ "$(ls -ld "$8" | cut -c1-10)" = drwx------ ]; echo "$8" > "$XDG_RUNTIME_DIR/temporary"; echo 'Pi remembers.';;
  *) exit 1;;
esac
cat > "$XDG_RUNTIME_DIR/prompt"
F
cat > "$work/bin/agy" <<'F'
#!/bin/sh
set -eu
case "$1" in
  acp)
    read -r line; case "$line" in *'"initialize"'*) ;; *) exit 1;; esac
    echo 'not json'; echo '{"jsonrpc":"2.0","id":1,"result":{}}'
    read -r line
    case "$line" in
      *'"session/fork"'*'"sessionId":"a91-1"'*) id=a91-copy;;
      *'"session/new"'*) id=a91-new;;
      *) exit 1;;
    esac
    echo '{"jsonrpc":"2.0","method":"session/update","params":{}}'
    if [ -e "$XDG_RUNTIME_DIR/refuse" ]; then
      echo '{"jsonrpc":"2.0","id":2,"error":{"code":1,"message":"no copies today"}}'; exit
    fi
    echo "{\"jsonrpc\":\"2.0\",\"id\":2,\"result\":{\"sessionId\":\"$id\"}}"; cat > /dev/null; exit;;
  conversations) echo "$*" >> "$XDG_RUNTIME_DIR/cleaned"; exit;;
esac
echo "$*" > "$XDG_RUNTIME_DIR/asked"
[ -z "${HC_TERMINAL_ID-}" ] && [ "$PWD" = "$XDG_RUNTIME_DIR" ]
case "$*" in
  *'--settings {"permissions":'*'"deny":["read_file(/secret)","write_file(*)","command(*)","mcp(*)"'*"} --add-dir $XDG_RUNTIME_DIR") ;;
  *) exit 1;;
esac
cat > "$XDG_RUNTIME_DIR/prompt"
case "$*" in
  "--conversation a91-copy --disable-slash-commands --output-format json "*) id=a91-copy text='Agy remembers.';;
  "--conversation a91-new --disable-slash-commands --output-format json "*) id=a91-new text='New agy.';;
  *) exit 1;;
esac
case "$(cat "$XDG_RUNTIME_DIR/prompt")" in *'Question: Broken?'*)
  echo "{\"conversation_id\":\"$id\",\"status\":\"ERROR\",\"response\":\"\",\"error\":\"over quota\"}"; exit 1;;
  *'Question: Slow?'*) echo $$ > "$XDG_RUNTIME_DIR/slow"; exec sleep 60;;
esac
# Not with echo, as some shells make a new line of the \n.
printf '{"conversation_id":"%s","status":"SUCCESS","response":"%s\\n"}\n' "$id" "$text"
F
cat > "$work/bin/vibe" <<'F'
#!/bin/sh
set -eu
echo "$*" > "$XDG_RUNTIME_DIR/asked"
[ -z "${HC_TERMINAL_ID-}" ]
options="--prompt --output text --enabled-tools read_file --add-dir $XDG_RUNTIME_DIR"
[ -z "${vibe_session_logging__save_dir-}" ]
store=$VIBE_SESSION_LOGGING__SAVE_DIR
[ -d "$store" ] && [ "$store" != "$XDG_RUNTIME_DIR/vibe" ]
echo "$store" > "$XDG_RUNTIME_DIR/temporary"
mkdir -p "$store/plugins/locked"; touch "$store/plugins/locked/file"; chmod a-w "$store/plugins/locked"
case "$*" in
  "$options") [ "$PWD" = "$XDG_RUNTIME_DIR" ]; echo 'New vibe.';;
  "--resume v1b-1 $options")
    [ "$PWD" = "$XDG_RUNTIME_DIR/elsewhere" ] && [ -e "$store/unified/v1b-1/meta.json" ] && [ -e "$store/plugins/one" ]
    echo 'Vibe remembers.';;
  *) exit 1;;
esac
cat > "$XDG_RUNTIME_DIR/prompt"
F
chmod +x "$work/bin/"*

# What the agents have open.
mkdir -p "$HOME/.gemini/antigravity-cli/presence" "$work/vibe/active" "$work/vibe/unified/v1b-1" "$work/vibe/plugins"
echo '{"permissions":{"deny":["read_file(/secret)"]}}' > "$HOME/.gemini/antigravity-cli/settings.json"
echo '{"display":"Tidy the icons","conversationId":"a91-1"}' > "$HOME/.gemini/antigravity-cli/history.jsonl"
echo "{\"title\":\"Tune the cache\",\"environment\":{\"working_directory\":\"$work/elsewhere\"}}" > "$work/vibe/unified/v1b-1/meta.json"
touch "$work/vibe/plugins/one"
chats=$work/pi/sessions/--$(echo "${work#/}" | tr / -)--
mkdir -p "$chats"
chat() { # chat <file> <folder> <first question> [name]
  echo "{\"type\":\"session\",\"id\":\"$1\",\"cwd\":\"$2\"}"
  echo "{\"type\":\"message\",\"message\":{\"role\":\"user\",\"content\":[{\"type\":\"text\",\"text\":\"$3\"}]}}"
  if [[ -n ${4:-} ]]; then echo "{\"type\":\"session_info\",\"name\":\"$4\"}"; fi
} > "$chats/$1.jsonl"
chat old "$work" 'From last week'; touch -t 202001010000 "$chats/old.jsonl"
chat named "$work" 'Something' 'Fix it'; touch -t 202001010000 "$chats/named.jsonl"
# They let go of the output, or whoever reads it would wait for them.
running=()
trap 'kill "${running[@]}" 2>/dev/null || true; cleanup' EXIT
# Antigravity is behind a script here.
(cd "$work"; exec "$work/bin/pi" open) > /dev/null 2>&1 & pi=$!; running+=($pi)
(exec 9> "$HOME/.gemini/antigravity-cli/presence/a91-1.lock"; sleep 300 & echo $! > "$work/behind"; exec 9>&-; wait) > /dev/null 2>&1 & agy=$!; running+=($agy)
# The server of vibe is its child.
(sleep 300 9> "$work/vibe/active/v1b-1.lock" & echo $! > "$work/server"; wait) > /dev/null 2>&1 & vibe=$!; running+=($vibe)
eventually '[[ -s $work/server && -s $work/behind ]]' 'the stand-ins run'; running+=("$(cat "$work/server")" "$(cat "$work/behind")")
now() { echo "$1" > "$work/agent"; echo "$2" > "$work/pid"; echo "$3" > "$work/title"; }
ask() { keys Space q; sleep 0.1; if [[ ${2:-} == with ]]; then keys Tab; fi; type_ "$1"; keys Enter; }
gone() { eventually '[[ ! -e $(cat "$work/temporary") ]]' "$1"; }

now pi "$pi" "π - $(basename "$work")"
tmux_ -f /dev/null new-session -d -x 110 -y 40 -c "$work" \
  "$binary lines.rs 2>'$work/err'; cat '$work/err'; echo QUIT; sleep 60"
expect 'NORMAL | lines.rs' 'opens'
ask 'Why one?'; expect 'New pi.' 'pi answers from a new chat'
expect '│ Pi (new chat) ' 'which the box says'
[[ $(cat "$work/prompt") == *'one();'*'Question: Why one?'* ]] || fail 'the prompt of pi'
printf ' New session started\n' > "$work/screen"
keys j; ask 'Just opened?' with
expect 'question not sent: cannot tell which chat is open' 'an empty screen has none of its chats'
keys Space q C-u Enter; expect 'unsent question removed' 'the question can be removed'
# This one was opened again, and another one was written to later.
chat new "$work" 'Rename the parser to something that says what it does'; touch -t 202001010000 "$chats/new.jsonl"
chat later "$work" 'Something else that nobody has on their screen'
printf ' > Rename the parser to\n   something that says what it does\n' > "$work/screen"
ask 'With chat?' with; expect 'Pi remembers.' 'pi answers from a copy of the chat on its screen'
expect '│ Pi (Rename the parser to something that …) ' 'named after what was asked first'
[[ $(cat "$work/asked") == *"--fork $chats/new.jsonl"* ]] || fail 'another chat of pi'
gone 'the copy is removed'
# A copy went on with too little to be sure of, and the original must not answer for it.
answer() { echo "{\"type\":\"message\",\"message\":{\"role\":\"assistant\",\"content\":[{\"type\":\"text\",\"text\":\"$1\"}]}}" >> "$chats/clone.jsonl"; }
cp "$chats/new.jsonl" "$chats/clone.jsonl"; answer 'Done.'; printf '\n Done.\n' >> "$work/screen"
rm "$work/asked"; keys j; ask 'Which one?' with
expect 'question not sent: cannot tell which chat is open' 'the original does not answer for its copy'
[[ ! -e $work/asked ]] || fail 'asked one of them anyway'
answer 'The parser is now called what it does'; printf '\n The parser is now called\n what it does\n' >> "$work/screen"
keys Space q Enter; expect '│ Pi (Rename the parser to something that …) ' 'until the copy said enough of its own'
[[ $(cat "$work/asked") == *"--fork $chats/clone.jsonl"* ]] || fail 'not the copy'
keys j
# Without a title of pi itself, a chat with a name can be the one that is open too.
echo '{"type":"session_info","name":"Copied"}' >> "$chats/clone.jsonl"; rm "$work/asked"
head -n 2 "$work/screen" > "$work/short"; echo ' Done.' >> "$work/short"
cp "$work/screen" "$work/long"; cp "$work/short" "$work/screen"; now pi "$pi" 'renamed by somebody'
ask 'Renamed?' with
expect 'question not sent: cannot tell which chat is open' 'the original does not answer for a copy with a name'
[[ ! -e $work/asked ]] || fail 'asked the original'
cp "$work/long" "$work/screen"; keys Space q Enter
expect '│ Pi (Copied) ' 'which is found by its screen'
keys j
now pi "$pi" "π - Fix it - $(basename "$work")"
ask 'Named?' with; expect '│ Pi (Fix it) ' 'a name in the title is enough'
[[ $(cat "$work/asked") == *"--fork $chats/named.jsonl"* ]] || fail 'not the named chat of pi'

now agy "$agy" fedora
keys j; ask 'Why agy?'; expect 'New agy.' 'Antigravity answers from a new chat'
expect '│ Antigravity (new chat) ' 'which the box says'
eventually '[[ $(cat "$work/cleaned") == "conversations clean --yes a91-new" ]]' 'only that chat is removed again'
keys j; ask 'With chat?' with; expect 'Agy remembers.' 'and from a copy of its chat'
expect '│ Antigravity (Tidy the icons) ' 'named after what was asked first'
eventually '[[ $(tail -n 1 "$work/cleaned") == "conversations clean --yes a91-copy" ]]' 'only the copy is removed again'
keys j; ask 'Broken?'; expect 'over quota' 'its error is shown'
keys Space q C-u Enter; expect 'unsent question removed' 'and the question can be removed'
ask 'Slow?'; eventually '[[ -s $work/slow ]]' 'a slow answer'
count=$(wc -l < "$work/cleaned"); keys ':'; type_ resolve; keys Enter
eventually '[[ $(wc -l < "$work/cleaned") -eq $((count + 1)) ]]' 'the chat of a cancelled question is removed too'
eventually '! kill -0 "$(cat "$work/slow")" 2>/dev/null' 'and its process is stopped'
keys j; touch "$work/refuse"; ask 'Refused?' with; expect 'no copies today' 'and so is one about the copy'
keys Space q C-u Enter; expect 'unsent question removed' 'which can be removed too'
eventually '[[ $(wc -l < "$work/cleaned") -eq 4 ]]' 'nothing else is removed'
! grep -Eqv 'clean --yes a91-(new|copy)$' "$work/cleaned" || fail 'removed another chat'

now vibe "$vibe" 'Vibe - Task Complete'
ask 'Why vibe?'; expect 'New vibe.' 'Vibe answers from a new chat'
expect '│ Vibe (new chat) ' 'which the box says'; gone 'that is not kept'
keys j; ask 'With chat?' with; expect 'Vibe remembers.' 'and from a copy of its chat'
expect '│ Vibe (Tune the cache) ' 'under its title'; gone 'the copy is removed'
echo "{\"environment\":{\"working_directory\":\"$work/elsewhere\"}}" > "$work/vibe/unified/v1b-1/meta.json"
echo '{"entry":{"session":{"preview":"Cache it"}}}' > "$work/vibe/unified/v1b-1/listing-summary.json"
keys j; ask 'Untitled?' with; expect '│ Vibe (Cache it) ' 'or what was asked first, without one'
# A restart keeps which chat each of them answered from.
tmux_ kill-server; rm "$work/screen" "$work/refuse"
tmux_ -f /dev/null new-session -d -x 110 -y 40 -c "$work" \
  "$binary lines.rs 2>'$work/err'; cat '$work/err'; echo QUIT; sleep 60"
expect '│ Vibe (Cache it) ' 'the discussions are back after a restart'
again() { # again <line> <agent> <what it was asked with>
  rm "$work/asked"; keys g g; for ((line = 1; line < $1; line++)); do keys j; done
  keys Space q Tab; expect "💭 $2 with its chat" "a follow-up for $2"; type_ 'Still there?'; keys Enter
  eventually "grep -qsF -- '$3' '$work/asked'" 'goes to the same chat'; expect "$2 replied" 'which answers'
}
again 5 Pi "--fork $chats/named.jsonl"
again 7 Antigravity '--conversation a91-copy'
again 10 Vibe '--resume v1b-1'
[[ ! -e $work/sends ]] || fail 'a question reached a terminal'
echo 'all good'
