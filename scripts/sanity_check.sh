#!/bin/bash
# Release sanity check (RELEASE.md §1) — MANDATORY before any release.
#
# Verifies:
#   1. vecq/vecdb-common pin to a git TAG in Cargo.toml (never branch/rev).
#   2. Cargo.lock resolves both to that git source — NOT a local path.
#      (The dev-loop [patch] in untracked .cargo/config.toml must be
#      removed and the lock re-pinned before release; a patched lock
#      breaks `cargo install --locked` for everyone but this machine.)
#   3. No active [patch] override for vecdb in .cargo/config.toml.
#   4. Workspace version consistency: all member crates inherit
#      version.workspace and the generated runtime manual matches.
set -u
STATUS=0
fail() { echo "❌ $1"; STATUS=1; }
ok()   { echo "✅ $1"; }

# 1. Tag pins in Cargo.toml
for crate in vecq vecdb-common; do
    line=$(grep -E "^${crate} = \{ git" Cargo.toml || true)
    if [ -z "$line" ]; then
        fail "$crate: no git dependency line in Cargo.toml"
    elif echo "$line" | grep -q 'tag = "v'; then
        ok "$crate pinned by tag: $(echo "$line" | grep -oE 'tag = "[^"]+"')"
    else
        fail "$crate: git dep is not pinned by tag: $line"
    fi
done

# 2. Cargo.lock resolves to the git source, not a local path
for crate in vecq vecdb-common; do
    src=$(awk -v c="$crate" '$0=="name = \""c"\"" {found=1} found && /^source = / {print; exit} found && /^\[\[package\]\]/ && NR>1 {exit}' Cargo.lock)
    if echo "$src" | grep -q 'git+https://github.com/daryltucker/vecdb'; then
        ok "$crate lock source is the vecdb git repo"
    elif [ -z "$src" ]; then
        fail "$crate: Cargo.lock has NO source (resolved to a local path — remove the [patch] override and 'cargo update -p vecq -p vecdb-common')"
    else
        fail "$crate: unexpected lock source: $src"
    fi
done

# 3. No active [patch] override
if [ -f .cargo/config.toml ] && grep -Eq '^\s*\[patch\."https://github.com/daryltucker/vecdb"\]' .cargo/config.toml; then
    fail "active [patch] override for vecdb in .cargo/config.toml — remove before release"
else
    ok "no active vecdb [patch] override"
fi

# 4. Version consistency
WS_VERSION=$(grep -A2 '^\[workspace.package\]' Cargo.toml | grep -oE 'version = "[^"]+"' | head -1 | cut -d'"' -f2)
[ -n "$WS_VERSION" ] || fail "cannot read workspace version"
for member in ivaldi-core ivaldi-server ivaldi-cli; do
    if grep -q '^version.workspace = true' "$member/Cargo.toml"; then
        ok "$member inherits workspace version ($WS_VERSION)"
    else
        fail "$member does not inherit version.workspace"
    fi
done
if [ -f ivaldi-server/runtime_manual.json ]; then
    MANUAL_VERSION=$(grep -oE '"version": "[^"]+"' ivaldi-server/runtime_manual.json | head -1 | cut -d'"' -f4)
    if [ "$MANUAL_VERSION" = "$WS_VERSION" ]; then
        ok "runtime_manual.json version matches ($MANUAL_VERSION)"
    else
        fail "runtime_manual.json version $MANUAL_VERSION != workspace $WS_VERSION (rebuild)"
    fi
fi

echo
if [ $STATUS -eq 0 ]; then echo "Sanity check PASSED."; else echo "Sanity check FAILED."; fi
exit $STATUS
