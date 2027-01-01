# Leaves the real clipboard, herdr and terminal color hint alone.
unset WAYLAND_DISPLAY DISPLAY HC_TERMINAL_ID TMUX TMUX_PANE COLORFGBG
# Colors are part of what is checked.
unset NO_COLOR
# tmux runs commands in this shell, and fish expands $PATH in its own way.
export SHELL=/bin/sh
cd "$(dirname "${BASH_SOURCE[0]}")"
paned=${BINARY:-$PWD/../target/debug/paned}
# The temporary folder of macOS is behind a symlink.
work=$(cd "$(mktemp -d)" && pwd -P)
export XDG_RUNTIME_DIR="$work.runtime"
if [[ $(uname) == Darwin ]]; then
  export PANED_TEST_BINARY=$paned PANED_TEST_WORK=$work
  paned=$PWD/paned-on-macos.sh
fi
# The tmux here is only a screen, and not where paned should look for agents.
binary="env -u TMUX $paned --trust"
session=paned-$(basename "$0" .sh)-$$
tmux_() { tmux -L "$session" "$@"; }
cleanup() {
  stop || true
  # Tmux leaves its socket behind.
  rm -f "${TMUX_TMPDIR:-/tmp}/tmux-$(id -u)/$session"
  # Some tests take away the right to write.
  chmod -R u+w "$work" 2>/dev/null || true
  rm -rf "$work" "$work.home" "$work.runtime"
}
trap cleanup EXIT
# Waits until it is gone, as a new session could still reach the old server.
stop() {
  local pid; pid=$(tmux_ display -p '#{pid}' 2>/dev/null) || return 0
  tmux_ kill-server; while kill -0 "$pid" 2>/dev/null; do sleep 0.02; done
}
folder_of() { # folder_of <pid>
  if [[ -d /proc ]]; then readlink "/proc/$1/cwd"; else lsof -a -p "$1" -d cwd -Fn | sed -n 's/^n//p'; fi
}
# Tmux only hides a half-drawn frame from people: a capture can have the text without the box on it.
screen() { # screen [capture-pane flag]
  local shown
  while shown=$(tmux_ display -p '#{synchronized_output_flag}' \; capture-pane -p "$@" && echo .); do
    [[ $shown == 1$'\n'* ]] && continue
    shown=${shown#*$'\n'}; printf %s "${shown%.}"; return
  done
  return 1
}
keys() { for key in "$@"; do tmux_ send-keys "$key"; sleep 0.03; done; }
type_() { tmux_ send-keys -l "$1"; }
fail() { echo "FAILED: $1"; screen; cat "$work/err" 2>/dev/null || true; exit 1; }
# expect <text> <what it shows> [tenths of a second] [capture-pane flag]
expect() {
  for _ in $(seq $(( ${3:-100} * 5 ))); do
    # Compared in the shell: `grep -q` can close the pipe early, which pipefail reports as failure.
    [[ $(screen ${4:-}) == *"$1"* ]] && { echo "ok: $2"; return; }
    sleep 0.02
  done
  fail "$2 (no '$1')"
}
# eventually <command that has to succeed within 10 seconds> <what it shows>
eventually() {
  for _ in $(seq 500); do eval "$1" && { echo "ok: $2"; return; }; sleep 0.02; done
  fail "$2"
}
without() { sleep 0.25; [[ $(screen) != *"$1"* ]] || fail "$2"; echo "ok: $2"; }
# Cells count from 0 here: mouse <button> <column> <row> <M for down, m for up>
mouse_event() { printf '\e[<%s;%s;%s%s' "$1" "$(($2 + 1))" "$(($3 + 1))" "$4"; }
mouse() { type_ "$(mouse_event "$@")"; sleep 0.03; }
click_event() { mouse_event 0 "$1" "$2" M; mouse_event 0 "$1" "$2" m; }
click() { mouse 0 "$1" "$2" M; mouse 0 "$1" "$2" m; }
commit_all() { # commit_all <repository>
  git -C "$1" add .
  git -C "$1" -c user.name=t -c user.email=t@t -c commit.gpgsign=false commit -qm init
}
