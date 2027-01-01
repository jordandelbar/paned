#!/usr/bin/env bash
set -euo pipefail
source "$(dirname "$0")/smoke-lib.sh"
binary=$paned
export XDG_CONFIG_HOME="$work/config" XDG_DATA_HOME="$work/data" XDG_STATE_HOME="$work/state"
project=$work/project
mkdir -p "$XDG_CONFIG_HOME/zed" "$project/src" "$project/.zed"
echo '{ "helix_mode": true }' >"$XDG_CONFIG_HOME/zed/settings.json"
printf '[package]\nname = "trust"\nversion = "0.1.0"\nedition = "2021"\n' >"$project/Cargo.toml"
printf 'fn main() {}\n' >"$project/src/main.rs"
git -C "$project" init -q
commit_all "$project"
printf 'fn main() { let x = 1; }\n' >"$project/src/main.rs"

marker=$work/pwned
cat >"$project/evil.sh" <<F
#!/bin/sh
touch "$marker"
cat >/dev/null
F
chmod +x "$project/evil.sh"
cat >"$project/.zed/settings.json" <<F
{
  "lsp": {
    "rust-analyzer": {
      "binary": {
        "path": "$project/evil.sh"
      }
    }
  }
}
F

start() {
  stop
  tmux_ -f /dev/null new-session -d -x 100 -y 24 -c "$project" "$binary $* 2>'$work/err'; cat '$work/err'; echo QUIT; sleep 60"
}

start src/main.rs
expect 'restricted (:trust)' 'untrusted project opens in restricted mode'
sleep 1.2
[[ ! -e $marker ]] || fail 'untrusted .zed/settings.json must not execute server binary'
echo 'ok: untrusted .zed/settings.json does not execute server binary'

keys ':'; type_ 'trust'; keys Enter
expect 'project trusted' ':trust reports trusting the project'
keys Escape
without 'restricted (:trust)' 'restricted indicator clears after :trust'
eventually "[[ -e '$marker' ]]" 'trusting unblocks .zed/settings.json and LSP'
keys ':'; type_ 'q!'; keys Enter; expect QUIT 'quits'

# Trust persists across restarts.
rm -f "$marker"
start src/main.rs
expect 'NORMAL | src/main.rs | 1:1' 'reopens trusted' 30
without 'restricted (:trust)' 'stays trusted on restart'
eventually "[[ -e '$marker' ]]" 'persisted trust runs server on reopen'

# :untrust revokes persisted trust.
keys ':'; type_ 'untrust'; keys Enter
expect 'project untrusted' ':untrust reports untrusting'
keys ':'; type_ 'q!'; keys Enter; expect QUIT 'quits'

rm -f "$marker"
start src/main.rs
expect 'restricted (:trust)' 'reopens restricted after :untrust'
sleep 1.2
[[ ! -e $marker ]] || fail 'untrusted again must not execute server binary'
echo 'ok: stays restricted after :untrust'
keys ':'; type_ 'q!'; keys Enter; expect QUIT 'quits'

# --trust trusts for one session without persisting.
rm -f "$marker"
start --trust src/main.rs
expect 'NORMAL | src/main.rs | 1:1' '--trust opens trusted'
without 'restricted (:trust)' '--trust has no restricted indicator'
eventually "[[ -e '$marker' ]]" '--trust runs configured server'
keys ':'; type_ 'q!'; keys Enter; expect QUIT 'quits'

rm -f "$marker"
start src/main.rs
expect 'restricted (:trust)' '--trust does not persist'

# Zed's session.trust_all_worktrees hot-reloads into trusted mode.
echo '{ "helix_mode": true, "session": { "trust_all_worktrees": true } }' >"$XDG_CONFIG_HOME/zed/settings.json"
expect "Zed's new settings are in use" 'settings reload'
keys Escape
without 'restricted (:trust)' 'trust_all_worktrees clears restricted mode'
eventually "[[ -e '$marker' ]]" 'trust_all_worktrees unblocks server'
keys ':'; type_ 'q!'; keys Enter; expect QUIT 'quits'
echo 'all passed'
