#!/bin/bash
# scripts/vecdb_pin.sh — PIN state of the vecdb handshake (RELEASE.md §1b):
# vecdb has tagged; point Cargo.toml at that public tag, drop the dev-loop
# [patch], re-resolve the lock to the git source, run the full gate.
#
#   make vecdb-pin TAG=v1.2.0
#
# This is the ONE legitimate change to the vecdb pin per vecdb release; commit
# it as `chore: pin vecdb vX.Y.Z` (Cargo.toml + Cargo.lock together).
set -euo pipefail
ROOT=$(cd "$(dirname "$0")/.." && pwd)
# shellcheck source=lib/vecdb_patch.sh
. "$ROOT/scripts/lib/vecdb_patch.sh"

TAG=${1:?usage: $0 vX.Y.Z}
case "$TAG" in v[0-9]*.[0-9]*.[0-9]*) ;; *) echo "❌ '$TAG' is not a vX.Y.Z tag" >&2; exit 1 ;; esac

cd "$ROOT"
if ! git ls-remote --exit-code --tags "$VECDB_GIT_URL" "refs/tags/$TAG" >/dev/null 2>&1; then
    echo "❌ tag $TAG does not exist at $VECDB_GIT_URL — vecdb cuts first (RELEASE.md §1b)" >&2
    exit 1
fi

for crate in vecq vecdb-common; do
    sed -i -E "s#^(${crate} = \{ git = \"${VECDB_GIT_URL}\", tag = \")[^\"]+(\" \})#\1${TAG}\2#" Cargo.toml
    grep -Eq "^${crate} = \{ git = \"${VECDB_GIT_URL}\", tag = \"${TAG}\" \}" Cargo.toml \
        || { echo "❌ failed to pin $crate to $TAG in Cargo.toml" >&2; exit 1; }
done

vecdb_patch_strip ".cargo/config.toml"

# Leaving DEV: the lock still names vecq/vecdb-common without a source (path
# packages that are no longer in the crate graph once the [patch] is gone), so
# `cargo update -p vecq` cannot match them. `--workspace` re-resolves only what
# the workspace members need — the two missing sources — and nothing else.
LOG=$(mktemp)
cargo update --workspace 2>&1 | tee "$LOG"
vecdb_lock_check "$LOG"
rm -f "$LOG"

# The only lines allowed to change in the lock are the two vecdb sources.
if git diff -U0 -- Cargo.lock | grep -E '^[-+][^-+]' | grep -vE "^\+source = \"git\+${VECDB_GIT_URL}\?tag=${TAG}#" >/dev/null; then
    echo "❌ Cargo.lock changed beyond the two vecdb source lines — inspect 'git diff Cargo.lock'" >&2
    git diff --stat -- Cargo.lock >&2
    exit 1
fi

./scripts/sanity_check.sh
make check
make test
./tests/scripts/audit_code_health.sh
./tests/scripts/verify_middleware.sh

echo
echo "✅ PIN: vecq + vecdb-common pinned to $TAG, gate green."
echo "   commit: g add Cargo.toml Cargo.lock && g commit -m 'chore: pin vecdb $TAG'"
