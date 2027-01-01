#!/usr/bin/env bash
set -euo pipefail
source "$(dirname "$0")/smoke-lib.sh"
export XDG_CONFIG_HOME="$work/.config" XDG_DATA_HOME="$work/.data" XDG_STATE_HOME="$work/.data/state"

mkdir -p "$work/src" "$XDG_CONFIG_HOME/zed"
echo '{ "helix_mode": true }' >"$XDG_CONFIG_HOME/zed/settings.json"
printf 'target\n.config\n.data\n' >"$work/.gitignore"
printf '[package]\nname = "smoke"\nversion = "0.1.0"\nedition = "2021"\n' >"$work/Cargo.toml"
cat >"$work/src/helper.rs" <<'R'
/// Doubles its input.
///
/// - point 1
/// - point 2
/// - point 3
/// - point 4
/// - point 5
/// - point 6
/// - point 7
/// - point 8
/// - point 9
/// - point 10
/// - point 11
/// - point 12
/// - point 13
/// - point 14
/// - point 15
/// - point 16
/// - point 17
/// - the last point
pub fn double_it(value: u32) -> u32 {
    value * 2
}
R
cat >"$work/src/main.rs" <<'R'
mod helper;

fn main() {
    let answer = helper::double_it(21);
    println!("{answer}");
    let wrong: u32 = "text";
}
R
git -C "$work" init -q
# Opened through `..` and a symlink, as cargo reports errors under the real path.
mkdir "$work/elsewhere"; ln -s "$work" "$work/link"; echo link >>"$work/.gitignore"

tmux_ -f /dev/null new-session -d -x 110 -y 24 -c "$work/elsewhere" "$binary ../link/src/main.rs 2>'$work/err'; cat '$work/err'; sleep 60"

expect 'NORMAL | src/main.rs' 'opens'
expect '✘ 1' 'the bottom bar counts errors' 600
if [[ $(folder_of "$(pgrep -P "$(tmux_ display -p '#{pane_pid}')" paned)") == "$work" ]]; then
  echo 'ok: runs in the project folder'
else
  echo 'FAILED: runs in the project folder'; exit 1
fi
keys ':' 6 Enter
expect 'expected u32' 'the cursor line shows its diagnostic'
keys ':' 4 Enter / ; type_ 'double_it'; keys Enter
expect '4:34' 'the cursor is on the call'
# Hover stays empty until the server has indexed the project.
for _ in $(seq 120); do
  keys Space k
  sleep 0.15
  if [[ $(screen) == *'Doubles its input.'* ]]; then break; fi
done
expect 'Doubles its input.' 'space k shows hover docs'
expect 'ctrl-d ↓' 'long docs say how to see the rest'
[[ $(screen) != *'the last point'* ]] || { echo 'FAILED: they do not fit'; screen; exit 1; }
keys C-d C-d; expect 'the last point' 'ctrl-d scrolls them'
expect 'ctrl-u ↑' 'and shows the way back'
keys C-u C-u; expect 'Doubles its input.' 'ctrl-u goes back'
expect 'src/main.rs | 4:34' 'and the cursor stays'
keys Escape g d
expect 'src/helper.rs | 21:8' 'g d opens the definition in another file'
keys C-o
expect 'src/main.rs | 4:34' 'ctrl-o returns'
keys Space i; expect 'let answer: u32 =' 'space i shows inlay hints'
keys Space i; expect 'let answer = ' 'and hides them again'
keys g r
expect '[references] | src/helper.rs | 21:16 | match 1 of 2' 'g r shows the references on one page'
expect ' src/main.rs ─' 'from every file'; expect 'let answer = helper' 'with the lines around them'
keys n; expect '[references] | src/main.rs | 4:34 | match 2 of 2' 'n goes to the next one'
keys Enter; expect 'NORMAL | src/main.rs | 4:34' 'enter opens the file there'
keys C-o; expect '[references] | src/main.rs' 'ctrl-o returns to the page'
keys g r; expect 'match 1 of 2' 'g r works on the page too'
[[ $(screen | head -1 | grep -o '\[references\]' | wc -l) == 1 ]] || fail 'and reuses it'; echo 'ok: and reuses it'
keys C-o ':' b c Enter C-o; expect 'NORMAL | src/main.rs | 4:34' 'and ctrl-o goes back to where it started'
keys Escape Space S
expect 'symbols' 'space S opens the project symbols'
type_ 'doub'
expect 'fn double_it  src/helper.rs:21' 'and finds a function in another file'
keys Enter; expect 'src/helper.rs | 21:8' 'enter goes to it'
keys C-o; expect 'src/main.rs | 4:34' 'and ctrl-o returns'
keys Space r
expect 'rename to: double_it' 'space r asks for a name'
type_ '_twice'; keys Enter
expect 'helper::double_it_twice(21)' 'the rename changes this file'
expect 'changed 2 files' 'and the other one'
keys ':' w a Enter
eventually "grep -q 'fn double_it_twice' '$work/src/helper.rs' && grep -q 'double_it_twice' '$work/src/main.rs'" ':wa saves both'
keys ':' 5 Enter o; type_ 'helper::dou'
expect 'double_it_twice(' 'completion opens while typing'
expect 'double_it_twice(u32) -> u32' 'and shows the signature'
expect '╭─' 'in a round box'
expect 'f double_it_twice' 'with a letter for its kind'
# The menu can be gone for a moment while the server answers.
eventually "row=\$(screen -e | grep '│.*ble_it_twice' | tail -1)" 'in a row of its own'
(( $(grep -o '38;2;[0-9;]*m' <<<"${row#*│}" | sort -u | wc -l) >= 4 )) || { echo 'FAILED: in color'; cat -v <<<"$row"; exit 1; }
echo 'ok: in color'
[[ $row =~ \[1m[^m]*dou || $row =~ \[1\;[0-9\;]*mdou ]] || { echo 'FAILED: typed letters are bold'; cat -v <<<"$row"; exit 1; }
echo 'ok: with the typed letters in bold'
keys Enter Escape
expect 'helper::double_it_twice(value)' 'enter accepts it'
keys u ':' 4 Enter /; type_ 'double_it'; keys Enter Space a
expect 'Inline `helper::double_it_twice`' 'space a lists code actions'
keys Enter
expect 'changed 1 file' 'enter applies one'
keys ':' 1 Enter o; type_ 'wwoeur'; keys Escape
for _ in $(seq 300); do
  if [[ $(screen -e) =~ 58\;2\;[0-9\;]+mwwoeu ]]; then break; fi
  sleep 0.03
done
if [[ ! $(screen -e) =~ 58\;2\;[0-9\;]+mwwoeu ]]; then echo 'FAILED: a point error marks its word'; screen -e; exit 1; fi
echo 'ok: an error at a single point marks its whole word'
keys u
if [[ $(screen) == *wwoeur* ]]; then echo 'FAILED: undo'; screen; exit 1; fi
keys ':' 1 Enter O; type_ 'use missing::x;'; keys Escape ':' w Enter
expect 'unresolved import `missing`' 'errors from cargo check show after saving' 300

keys ':' 1 Enter ']' d
expect 'error: ' 'jumping to an error shows it in full'
expect '(rust' 'with where it comes from'
[[ $(screen -e) =~ 38\;2\;([0-9;]+)m│[^│]{1,20}38\;2\;([0-9;]+)merror: && ${BASH_REMATCH[1]} == "${BASH_REMATCH[2]}" ]] || { echo 'FAILED: a border in the same color'; screen -e; exit 1; }
echo 'ok: and a border in the same color'
before=$(screen); keys l
[[ $(screen) != *'error: '* ]] || { echo 'FAILED: any key closes the box'; screen; exit 1; }
echo 'ok: any key closes the box'
for _ in 1 2 3 4; do
  keys ']' d; sleep 0.15
  [[ $(screen) == *'╭─'* ]] || { echo 'FAILED: ] d only stops where there is something to show'; screen; exit 1; }
done
echo 'ok: ] d only stops where there is something to show'
keys ':' 7 Enter ':' 9 Enter 2 5 l Space d
expect 'expected u32, found &str' 'space d shows the error at the cursor'
keys ':' 9 Enter 8 l Space k
expect 'let wrong: u32' 'space k shows docs on a line with an error'
[[ $(screen) != *'found &str'* ]] || { echo 'FAILED: docs only'; screen; exit 1; }
echo 'ok: and nothing else'
[[ $(screen) == *'╭─'* && $(screen) != *'---'* ]] || { echo 'FAILED: a rule for ---'; screen; exit 1; }
echo 'ok: in a box with its parts divided'

printf 'pub fn broken() -> u32 {\n    let unused = 1;\n    "no"\n}\n#[path = "two  spaces.rs"]\nmod two;\n' >"$work/src/other.rs"
printf 'pub const TWO: u32 = "two";\n' >"$work/src/two  spaces.rs"
sed -i '1i mod other;' "$work/src/main.rs"
sleep 0.3; keys Space e
expect 'src/other.rs:3  error: ' 'space e finds an error in a file changed on disk' 400
expect 'src/two  spaces.rs:1  error: ' 'with the whole name of a file with two spaces'
expect 'errors and warnings' 'and says what it lists'
for _ in $(seq 150); do [[ $(screen) == *'main.rs:10  error: mismatched'* ]] && break; sleep 0.05; done
[[ $(screen | grep -c 'main.rs:10  error') == 1 ]] || { echo 'FAILED: rust-analyzer and cargo count once'; screen; exit 1; }
echo 'ok: rust-analyzer and cargo count once'
[[ $(screen -e) =~ 38\;2\;([0-9;]+)merror:.\[38\;2\;([0-9;]+)m && ${BASH_REMATCH[1]} != "${BASH_REMATCH[2]}" ]] || { echo 'FAILED: colors'; screen -e; exit 1; }
echo 'ok: with errors in their own color'
keys Escape; printf 'pub fn fine() {}\n' >"$work/src/fine.rs"
keys Space f; type_ 'fine.rs'; expect '> src/fine.rs' 'a new file is listed'; keys Enter; expect 'src/fine.rs | 1:1' 'opens a file without errors'
sleep 0.3; [[ $(screen | tail -1) != *'✘'* ]] || { echo 'FAILED: the bar only counts this file'; screen; exit 1; }
echo 'ok: the bar only counts this file'
keys Space e; expect 'src/other.rs:3  error: ' 'the list still has the others'
type_ 'other.rs:3'; expect '> src/other.rs:3' 'filters error'
# Opening the list runs cargo check again, which can empty it for a moment. Enter does nothing then.
for _ in $(seq 10); do
  keys Enter
  for _ in $(seq 50); do [[ $(screen) != *'errors and warnings'* ]] && break 2; sleep 0.02; done
done
expect 'src/other.rs | 3:' 'enter opens it'
expect 'error: mismatched types' 'and shows the error in full'
keys ':' 'q' '!' Enter
server_stopped() {
  for pid in $(pgrep rust-analyzer || true); do
    [[ $(folder_of "$pid" 2>/dev/null || true) == "$work"* ]] && return 1
  done
  return 0
}
eventually server_stopped 'quitting stops the server'
echo 'all passed'
