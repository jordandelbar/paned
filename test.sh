#!/usr/bin/env bash
# Builds, then runs every test at the same time.
set -euo pipefail
cd "$(dirname "$0")"
cargo build --quiet
logs=$(mktemp -d)
run() { "$@" >"$logs/${1#./}.log" 2>&1 || { echo "FAILED: $*"; tail -40 "$logs/${1#./}.log"; touch "$logs/failed"; }; }
run cargo test --quiet &
for suite in smoke.sh smoke-*.sh screens.sh; do
  [[ $suite == smoke-lib.sh ]] || run "./$suite" &
done
wait
if [[ -e $logs/failed ]]; then echo "logs are in $logs"; exit 1; fi
echo "all passed: $(cat "$logs"/smoke*.log | grep -c '^ok') checks, $(tail -1 "$logs/screens.sh.log")"
rm -rf "$logs"
