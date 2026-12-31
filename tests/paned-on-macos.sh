#!/usr/bin/env bash
# Zed ignores the XDG folders on macOS, so this moves them into a home folder of their own there.
set -euo pipefail
# Next to the test's folder, which can be a project of its own.
home=$PANED_TEST_WORK.home
into() { # into <folder that a test made> <where Zed looks for it>
  mkdir -p "$(dirname "$2")"
  if [[ -L $1 ]]; then return; fi
  mkdir -p "$1"
  # Not the other way around, as file events come with the real path.
  mv "$1" "$2"
  ln -s "$2" "$1"
}
into "${XDG_CONFIG_HOME:-$home/no-config}" "$home/.config"
into "${XDG_DATA_HOME:-$home/no-data}/zed" "$home/Library/Application Support/Zed"
export RUSTUP_HOME=${RUSTUP_HOME:-$HOME/.rustup} CARGO_HOME=${CARGO_HOME:-$HOME/.cargo} HOME=$home
# After what the test brings along, and before the real clipboard.
mkdir -p "$home/bin"
printf '#!/bin/sh\nexit 1\n' | tee "$home/bin/pbcopy" >"$home/bin/pbpaste"
chmod +x "$home/bin/"*
case $PATH in
  "$PANED_TEST_WORK/bin:"*) PATH="$PANED_TEST_WORK/bin:$home/bin:${PATH#*:}" ;;
  *) PATH="$home/bin:$PATH" ;;
esac
exec "$PANED_TEST_BINARY" "$@"
