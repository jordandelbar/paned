#!/usr/bin/env bash
# The lsp screens hold messages from rustc and rust-analyzer, so record them again after an update.
set -euo pipefail
groups=(edit vim welcome follow lsp lists-wide lists-narrow boxes-wide boxes-narrow)
if [[ $# -lt 2 ]]; then
  mode=${1:-compare}
  [[ $mode == compare || $mode == record ]] || { echo "usage: $0 [record]"; exit 2; }
  cd "$(dirname "$0")"; mkdir -p screens
  new=$(mktemp -d); export new
  for group in "${groups[@]}"; do ./screens.sh "$mode" "$group" >"$new/$group.log" 2>&1 & done
  wait
  failed=0
  for group in "${groups[@]}"; do
    [[ $(tail -1 "$new/$group.log") == done ]] || { failed=1; echo "$group stopped early:"; tail -40 "$new/$group.log"; }
    grep -A30 '^DIFFERS' "$new/$group.log" && failed=1
  done
  # A screen that no group takes any more would never be compared again.
  for old in screens/*.ansi; do
    [[ $mode == record || -e $new/$(basename "$old") ]] || { failed=1; echo "not taken: $old"; }
  done
  (( failed )) && { echo "new screens are in $new"; exit 1; }
  if [[ $mode == record ]]; then rm -f screens/*.ansi; cp "$new"/*.ansi screens/; fi
  echo "$(ls "$new"/*.ansi | wc -l) screens: $mode ok"; rm -rf "$new"; exit
fi

mode=$1 group=$2
source "$(dirname "$0")/smoke-lib.sh"
own_new=0
if [[ -z ${new:-} ]]; then
  new=$(mktemp -d)
  own_new=1
  # Screens of a failed run are kept to look at, as a difference can be in color only.
  trap 'code=$?; tmux_ kill-server 2>/dev/null || true; rm -rf "$work" "$work.home" "$work.runtime"
    if (( code )); then echo "new screens are in $new"; else rm -rf "$new"; fi' EXIT
fi
differs=0
unset ZED_FILE_WATCHER_MODE
# Reference screens were recorded in One Light; pin a light terminal for deterministic compares.
export COLORFGBG="0;15"
export XDG_CONFIG_HOME="$work/config" XDG_DATA_HOME="$work/data" XDG_STATE_HOME="$work/state"
project=$work/project
mkdir -p "$work/bin" "$work/config/zed" "$project/src/deep"
export PATH="$work/bin:$PATH" HC_TERMINAL_ID=t1
cat >"$work/bin/hc" <<'F'
#!/usr/bin/env bash
agent() { echo "{\"address\":\"$1\",\"agent\":\"$2\",\"cwd\":\"/srv/project\",\"status\":\"$3\"}"; }
case $1 in
  get) echo '{"address":"t1","labels":{}}';;
  ls) echo "{\"terminals\":[$(agent t3 claude idle),$(agent t4 codex working)]}";;
esac
F
chmod +x "$work/bin/hc"

case $group in *narrow) columns=44 rows=12;; *) columns=100 rows=24;; esac
start() { # start <settings> <argument...>
  stop; rm -rf "$work/state"
  echo "$1" >"$work/config/zed/settings.json"; shift
  tmux_ -f /dev/null new-session -d -x $columns -y $rows -c "$project" "$binary $* 2>'$work/err'; cat '$work/err'; echo QUIT; sleep 60"
}
# The folder on the welcome screen has another name each time.
capture() { screen -eN | sed "s#$work#/tmp/tmp.0123456789#"; tmux_ display -p 'cursor #{cursor_x},#{cursor_y} #{cursor_shape} visible:#{cursor_flag}'; }
plain() { sed 's/\x1b\[[0-9;:]*m//g' "$1"; }
# shot <name> <text that must be on it>
shot() {
  local name=$1 at now before='' same=0
  case $group in *-*) name+=-${group#*-};; esac
  at=$new/$name.ansi
  [[ ! -e $at ]] || { echo "two screens named $name"; exit 1; }
  expect "$2" "$name" 300
  if [[ $mode == record ]]; then
    for _ in $(seq 200); do
      now=$(capture)
      if [[ $now == "$before" ]]; then same=$((same + 1)); else same=0; fi
      (( same == 10 )) && break
      before=$now; sleep 0.1
    done
    (( same == 10 )) || fail "$name never stops changing"
    echo "$now" >"$at"; return
  fi
  for _ in $(seq 270); do
    capture >"$at"
    cmp -s "$at" "screens/$name.ansi" && return
    sleep 0.03
  done
  differs=1
  echo "DIFFERS: $name"
  diff <(plain "screens/$name.ansi") <(plain "$at") && echo 'only in color or style'
  echo
}
plain_settings='"enable_language_server": false'
helix="{ \"helix_mode\": true, $plain_settings }"

cat >"$project/src/main.rs" <<'R'
//! A small program with *many* kinds of syntax.
use std::collections::HashMap;

/// Counts things.
#[derive(Debug, Default)]
struct Counter {
    counts: HashMap<String, usize>,
    limit: Option<usize>,
}

impl Counter {
    fn add(&mut self, word: &str) -> usize {
        let count = self.counts.entry(word.to_string()).or_insert(0);
        *count += 1;

        if let Some(limit) = self.limit {
            // Never more than the limit.
            *count = (*count).min(limit);
        }
        *count
    }
}

fn main() {
    let mut counter = Counter::default();
    for word in "one two two 日本語 é three three three".split(' ') {
        counter.add(word);
    }
    let long = "a line that is much longer than any pane in these tests, so that it has to be cut or scrolled somewhere near the end";
    println!("{long} {:?}", counter);
}
R
cp "$project/src/main.rs" "$project/src/deep/copy.rs"
seq -f 'line %g' 60 >"$project/a.txt"
seq -f 'other %g' 40 >"$project/b.txt"
printf '\tone tab\n\e[31mescape\nend\n' >"$project/odd.txt"
echo gone >"$project/gone.txt"
echo 'two spaces' >"$project/my  notes.txt"

changes() {
  sed -i 's/^use std.*/use std::collections::BTreeMap;/; s/limit: Option<usize>/limit: Option<u32>/' "$project/src/main.rs"
  git -C "$project" add src/main.rs
  sed -i 's/HashMap<String/BTreeMap<String/; /Never more/d; s/^fn main.*/&\n    \/\/ New here.\n    let new = 1;/' "$project/src/main.rs"
  echo more >>"$project/my  notes.txt"; rm "$project/gone.txt"; echo new >"$project/new.txt"
}

case $group in
edit)
  git init -q "$project"; commit_all "$project"; changes
  start "$helix" src/main.rs
  shot open '┆'
  keys x x; shot line-selection '| 2:'
  keys Escape ';' g g w; shot word-selection 'NORMAL'
  keys v e e; shot select-mode 'SELECT'
  keys Escape ';' g g j j j j j j C C; shot many-cursors 'NORMAL'
  keys , i; type_ 'new '; shot insert 'INSERT'
  keys Escape u ':' 30 Enter g l; shot scrolled-sideways '30:'
  keys g g Space D; shot all-changes 'HashMap<String'
  keys Space D ']' g ']' g; shot one-change 'HashMap<String'
  keys Escape Space G; shot overview ' src/main.rs ─'; keys ':' b c Enter; expect 'NORMAL | src/main.rs' 'closes it'
  keys Escape g g '/'; type_ 'count'; shot search-typing '/count'
  keys Enter n; shot search-found 'match '
  keys Escape '/'; type_ 'nowhere'; keys Enter; shot search-none 'not found'
  keys '?'; type_ '(('; keys Enter; shot search-bad 'bad pattern'
  keys Escape ':'; type_ 'nonsense'; shot command ':nonsense'
  keys Enter; shot command-unknown 'not a paned command'
  keys ':'; type_ '%s/count/total/g'; keys Enter; shot substituted 'replaced on'
  keys j; shot unsaved '[+]'
  keys ':' q Enter; shot quit-refused 'unsaved changes'
  keys u; keys ':'; type_ 'w'; keys Enter; shot saved 'saved'
  start "$helix" odd.txt; shot odd-text 'escape'
  start '{ "helix_mode": true, "theme": "One Light", "enable_language_server": false }' src/main.rs; shot light '┆'
  start "{ $plain_settings }" src/main.rs; shot default-settings '┆';;
vim)
  git init -q "$project"; commit_all "$project"; changes
  start "{ \"vim_mode\": true, $plain_settings }" src/main.rs
  shot vim-open '┆'
  keys v e e; shot vim-visual 'VISUAL'
  keys Escape j V j; shot vim-visual-line 'VISUAL'
  keys Escape C-v j j l l; shot vim-visual-block 'VISUAL'
  keys Escape g g d; shot vim-operator 'main.rs'
  keys Escape ']' c; shot vim-next-change 'main.rs |'
  keys ']' c; shot vim-second-change 'main.rs |'
  keys '[' c; shot vim-previous-change 'main.rs |'
  keys Escape Escape g g '*'; shot vim-word-under-cursor 'no word'
  keys j '*'; shot vim-star 'match ';;
welcome)
  git init -q "$project"; commit_all "$project"
  start "$helix"; shot welcome 'Find a file'
  columns=44 rows=12; start "$helix"; shot welcome-narrow 'Find a file'
  columns=80 rows=24; start "{ $plain_settings }"; shot welcome-plain 'Find a file';;
follow)
  git init -q "$project"; commit_all "$project"
  start "$helix" a.txt; expect 'a.txt | 1:1' 'opens'; sleep 1
  keys Space F; shot follow-waiting 'waiting for changes'
  sed -i 's/^line 40$/agent was here/' "$project/a.txt"; shot follow-edit '    line 40'
  sed -i 's/^other 20$/and here/; /^other 21$/d' "$project/b.txt"; shot follow-other-file '    other 21'
  keys Escape; shot follow-stopped 'stopped following';;
lists-*)
  git init -q "$project"; commit_all "$project"; changes
  start "$helix" src/main.rs; expect '┆' 'opens'
  keys Space f; expect '7 files' 'lists'; shot files 'files'
  type_ 'srcp'; shot files-filtered 'copy.rs'
  type_ 'zzz'; shot files-none '0 files'
  keys Escape Space f; type_ 'copy'; expect '> src/deep/copy.rs' 'finds'; keys Enter
  expect 'src/deep/copy.rs | ' 'opens a second file'
  keys Space f; type_ 'a.txt'; expect '> a.txt' 'finds'; keys Enter
  shot buffer-line 'NORMAL | a.txt'
  keys Space s; shot symbols-none 'no symbols'
  keys Space b; shot buffers 'results'
  keys Down Down; shot buffers-moved 'results'
  keys Escape Space g; expect 'my  notes' 'lists'; shot changes 'changed files'
  type_ 'main'; shot changes-filtered '1 changed'
  keys Escape Space /; type_ 'limit'; expect 'match 1 of' 'finds'; shot project-search-typing 'limit'
  keys Enter; shot project-search '[search results]'
  keys Enter; shot project-search-opened 'NORMAL | src'
  keys C-o; expect '[search results] |' 'returns'; keys ':' b c Enter; expect 'NORMAL | a.txt' 'closes it'
  keys Space b; type_ 'copy.rs'; expect '> src/deep/copy.rs' 'finds'; keys Enter; expect 'NORMAL | src/deep/copy.rs' 'shows it'
  keys Escape Space s; shot symbols-at-cursor 'symbols'
  keys Escape Space b; type_ 'main.rs'; expect '> src/main.rs' 'finds'; keys Enter
  expect 'NORMAL | src/main.rs' 'back'; keys g g Space s; shot symbols 'symbols'
  keys Down Down Down; shot symbols-moved 'symbols'
  type_ 'ma'; shot symbols-filtered 'symbols'
  keys C-u Escape; shot symbols-closed 'NORMAL'
  keys Space s; expect 'symbols' 'opens again'
  row=$(screen | grep -n '│.*struct Counter' | head -1 | cut -d: -f1)
  column=$(screen | sed -n "${row}p" | sed 's/struct Counter.*//' | wc -m)
  click "$column" $((row - 1)); shot symbols-clicked 'NORMAL';;
boxes-*)
  git init -q "$project"; commit_all "$project"
  start "$helix" src/main.rs; expect 'NORMAL | src/main.rs' 'opens'
  keys Space; expect '╭' 'after a pause'; shot hints-space '╭'
  keys Escape g; expect '╭' 'after a pause'; shot hints-g '╭'
  keys Escape ']'; expect '╭' 'after a pause'; shot hints-bracket '╭'
  keys Escape ':' 5 Enter Space m; type_ 'why this?'; shot comment-typing 'why this?'
  keys Enter; shot comment-short '💬 why this?'
  keys ':' 11 Enter Space m
  type_ 'a comment that is far too long to fit after the line in any of these panes, so it needs a box to be read to its end'
  shot comment-long-typing 'its end'
  keys Enter; expect 'to send' 'counts'; shot comment-box '╭'
  keys j; shot comment-cut '…'
  keys Space M; expect '2 agents' 'asks'; shot agents 'agents'
  keys Escape; shot agents-closed 'NORMAL'
  keys Space r; shot rename 'rename';;
lsp)
  printf '[package]\nname = "screens"\nversion = "0.1.0"\nedition = "2021"\n' >"$project/Cargo.toml"
  printf 'target\n' >"$project/.gitignore"; rm -r "$project/src/deep"
  cat >"$project/src/helper.rs" <<'R'
/// Doubles its **input**, as `value * 2`.
///
/// # Examples
///
/// ```
/// let four = double_it(2);
/// ```
///
/// 1. first
/// 2. second
///    - nested
///
/// More text, to make this longer than a box can show at once.
///
/// - point 1
/// - point 2
/// - point 3
/// - point 4
/// - point 5
/// - point 6
pub fn double_it(value: u32) -> u32 {
    value * 2
}
R
  cat >"$project/src/main.rs" <<'R'
mod helper;
use std::fmt;
fn main() {
    // An answer.
    let answer = helper::double_it(21);
    println!("{answer}");
    let wrong: u32 = "text";
}
R
  git init -q "$project"; commit_all "$project"
  start '{ "helix_mode": true }' src/main.rs
  expect '✘ 1 ▲ 1' 'finds the problems' 600
  for _ in $(seq 100); do keys ':' 5 Enter / ; type_ 'double_it'; keys Enter Space k; sleep 0.4; [[ $(screen) == *'Doubles its'* ]] && break; done
  shot hover 'Doubles its'
  keys C-d; shot hover-scrolled '↑'
  keys Escape Escape ':' 7 Enter; shot error-inline 'expected'
  keys Space d; shot error-box '╭'
  keys Escape ':' 2 Enter Space d; shot warning-box '╭'
  keys Escape Space e; expect 'error: ' 'lists'; shot problems 'errors and warnings'
  type_ 'unused'; shot problems-filtered '1 errors'
  keys Escape ':' 5 Enter / ; type_ 'double_it'; keys Enter Escape g r; shot references '[references] |'; keys ':' b c Enter; expect 'NORMAL | src/main.rs' 'closes it'
  keys Escape Space S; type_ 'doub'; shot project-symbols 'fn double_it'
  keys Escape Space a; shot code-actions 'Inline'
  keys Escape Space r; shot rename-word 'rename to: double_it'
  keys Escape ':' 6 Enter o; type_ 'helper::dou'; shot completion 'double_it('
  keys Escape;;
esac
if (( own_new && differs )); then exit 1; fi
echo done
