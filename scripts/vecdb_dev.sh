#!/bin/bash
# scripts/vecdb_dev.sh — DEV state of the vecdb handshake (RELEASE.md §1b):
# point THIS working tree at a local vecdb checkout so features can be built
# against vecdb's uncut release branch.
#
#   make vecdb-dev VECDB=../vecdb-mcp
#
# What it does: writes the managed [patch] block into the untracked
# .cargo/config.toml and re-resolves Cargo.lock to the local path. The lock is
# then path-resolved and MUST NOT be committed (scripts/sanity_check.sh refuses
# a release in this state). `make vecdb-pin TAG=` is the only way out.
set -euo pipefail
ROOT=$(cd "$(dirname "$0")/.." && pwd)
# shellcheck source=lib/vecdb_patch.sh
. "$ROOT/scripts/lib/vecdb_patch.sh"

VECDB=${1:?usage: $0 <path-to-vecdb-checkout>}
VECDB=$(cd "$VECDB" && pwd)
[ -f "$VECDB/vecq/Cargo.toml" ] || { echo "❌ $VECDB is not a vecdb checkout (no vecq/Cargo.toml)" >&2; exit 1; }

CONFIG="$ROOT/.cargo/config.toml"
vecdb_patch_strip "$CONFIG"
vecdb_patch_append "$CONFIG" "$VECDB"

LOG=$(mktemp)
(cd "$ROOT" && cargo update -p vecq -p vecdb-common 2>&1 | tee "$LOG")
vecdb_lock_check "$LOG"
rm -f "$LOG"

echo
echo "✅ DEV: working tree patched to vecdb $(vecdb_sha "$VECDB") at $VECDB"
echo "⚠  Cargo.lock is now path-resolved — never commit it in this state."
echo "   Leave DEV with: make vecdb-pin TAG=vX.Y.Z"
