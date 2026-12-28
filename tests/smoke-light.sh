#!/usr/bin/env bash
set -euo pipefail
source "$(dirname "$0")/smoke-lib.sh"
export XDG_CONFIG_HOME="$work/config" XDG_DATA_HOME="$work/data" XDG_STATE_HOME="$work/state"
project=$work/project
mkdir -p "$XDG_CONFIG_HOME/zed/themes" "$project"
cat >"$XDG_CONFIG_HOME/zed/themes/smoke.json" <<'T'
{
  "name": "Smoke",
  "author": "t",
  "themes": [
    {
      "name": "DarkSmoke",
      "appearance": "dark",
      "style": { "editor.background": "#101112", "text": "#ddeeff" }
    },
    {
      "name": "LightSmoke",
      "appearance": "light",
      "style": { "editor.background": "#f1f2f3", "text": "#111213" }
    }
  ]
}
T
printf 'fn main() {}\n' >"$project/main.rs"
git -C "$project" init -q

start() {
  stop
  local colorfgbg=$1
  tmux_ -f /dev/null new-session -d -x 80 -y 24 -c "$project" "env COLORFGBG='$colorfgbg' $binary main.rs 2>'$work/err'; cat '$work/err'; echo QUIT; sleep 60"
}

cat >"$XDG_CONFIG_HOME/zed/settings.json" <<'S'
{
  "helix_mode": true,
  "enable_language_server": false,
  "theme": { "mode": "system", "light": "LightSmoke", "dark": "DarkSmoke" }
}
S

# Light terminal via COLORFGBG picks the light system theme.
start '0;15'
expect 'NORMAL | main.rs' 'opens with COLORFGBG light'
expect '48;2;241;242;243m' 'picks light theme on light terminal' '' -e

# Dark terminal via COLORFGBG picks the dark system theme.
start '15;0'
expect 'NORMAL | main.rs' 'opens with COLORFGBG dark'
expect '48;2;16;17;18m' 'picks dark theme on dark terminal' '' -e

# Omitted "theme" (Zed default mode=system) also uses One Light on light terminals.
cat >"$XDG_CONFIG_HOME/zed/settings.json" <<'S'
{
  "helix_mode": true,
  "enable_language_server": false
}
S
start '0;15'
expect 'NORMAL | main.rs' 'opens with default theme on light terminal'
expect '48;2;250;250;250m' 'default system theme uses One Light on light terminal' '' -e

# Explicit dark theme stays dark even on a light terminal.
cat >"$XDG_CONFIG_HOME/zed/settings.json" <<'S'
{
  "helix_mode": true,
  "enable_language_server": false,
  "theme": "DarkSmoke"
}
S
start '0;15'
expect 'NORMAL | main.rs' 'opens with explicit dark theme'
expect '48;2;16;17;18m' 'explicit dark theme is respected on light terminal' '' -e
stop

# Real PTY answering OSC 11 with a light background color (with COLORFGBG unset).
cat >"$XDG_CONFIG_HOME/zed/settings.json" <<'S'
{
  "helix_mode": true,
  "enable_language_server": false,
  "theme": { "mode": "system", "light": "LightSmoke", "dark": "DarkSmoke" }
}
S
printf 'hello world\n' >"$project/hello.txt"

python3 - "${paned:-$binary}" "$project/hello.txt" <<'PY'
import fcntl, os, pty, re, select, shlex, struct, subprocess, sys, termios, time

argv = shlex.split(sys.argv[1])
target = sys.argv[2]

def strip_ansi(data):
    data = re.sub(rb"\x1b\][^\x07\x1b]*(?:\x07|\x1b\\)", b"", data)
    return re.sub(rb"\x1b\[[0-9;?]*[ -/]*[@-~]", b"", data)

def run_pty(delay_s, reply, expected_bg, label):
    master, slave = pty.openpty()
    fcntl.ioctl(master, termios.TIOCSWINSZ, struct.pack("HHHH", 24, 80, 0, 0))
    env = os.environ.copy()
    env.pop("COLORFGBG", None)
    proc = subprocess.Popen(
        argv + [target],
        stdin=slave,
        stdout=slave,
        stderr=slave,
        cwd=os.path.dirname(target),
        env=env,
        close_fds=True,
    )
    os.close(slave)

    buf = b""
    queried_at = None
    replied = False
    found_bg = False
    deadline = time.monotonic() + 10.0
    try:
        while time.monotonic() < deadline:
            r, _, _ = select.select([master], [], [], 0.02)
            if r:
                try:
                    chunk = os.read(master, 4096)
                except OSError:
                    break
                if not chunk:
                    break
                buf += chunk
            if queried_at is None and b"\x1b]11;?" in buf:
                queried_at = time.monotonic()
            if queried_at is not None and not replied and (time.monotonic() - queried_at) >= delay_s:
                os.write(master, reply)
                replied = True
            if replied and expected_bg in buf:
                found_bg = True
                # Give any stray keystrokes a moment to render before checking.
                end = time.monotonic() + 0.3
                while time.monotonic() < end:
                    r, _, _ = select.select([master], [], [], 0.02)
                    if r:
                        try:
                            buf += os.read(master, 4096)
                        except OSError:
                            break
                os.write(master, b":q!\r")
                break
    finally:
        try:
            proc.wait(timeout=3)
        except subprocess.TimeoutExpired:
            proc.kill()
            proc.wait()
        os.close(master)

    plain = strip_ansi(buf)
    if queried_at is None:
        sys.stderr.write(f"FAILED ({label}): paned never sent OSC 11 query\n")
        sys.exit(1)
    if b"\x1b[?996n" in buf:
        sys.stderr.write(f"FAILED ({label}): paned must not send CSI ? 996 n\n")
        sys.exit(1)
    if not found_bg:
        sys.stderr.write(f"FAILED ({label}): OSC 11 response did not select expected theme\n")
        sys.exit(1)
    for leaked in (b"gello world", b"/3434", b":fdfd", b":fcfc", b"11;rgb", b"INSERT"):
        if leaked in plain:
            sys.stderr.write(f"FAILED ({label}): late OSC 11 reply leaked ({leaked!r})\n")
            sys.exit(1)
    if b"hello world" not in plain:
        sys.stderr.write(f"FAILED ({label}): expected untouched 'hello world'\n")
        sys.exit(1)
    print(f"ok: {label}")

LIGHT_BG = b"48;2;241;242;243m"
DARK_BG = b"48;2;16;17;18m"
run_pty(0.0, b"\x1b]11;rgb:fdfd/f6f6/e3e3\x07\x1b[?62;c", LIGHT_BG, "OSC 11 light response selects light theme")
run_pty(0.3, b"\x1b]11;rgb:fcfc/f6f6/e3e3\x07\x1b[?62;c", LIGHT_BG, "late OSC 11 light reply with hex c (300ms) is filtered and applies light theme")
run_pty(0.3, b"\x1b]11;rgb:2828/2c2c/3434\x07\x1b[?62;c", DARK_BG, "late OSC 11 dark reply with hex c (300ms) is filtered without editing")
PY
echo 'all passed'
