#!/bin/bash
# scripts/vecdb_verify.sh — VERIFY state of the vecdb handshake (RELEASE.md §1b):
# prove ivaldi's full gate is green against a vecdb checkout WITHOUT touching
# this working tree's pin, lock, or config.
#
#   make vecdb-verify VECDB=../vecdb-mcp
#
# Method: rsync this tree (minus target/ and .git/) to a scratch dir, write the
# managed [patch] block THERE, re-resolve the lock THERE, run the full gate
# THERE, print `verified vecdb <sha>`. The sha printed is what the operator
# records and what vecdb waits for before cutting a tag.
set -euo pipefail
ROOT=$(cd "$(dirname "$0")/.." && pwd)
# shellcheck source=lib/vecdb_patch.sh
. "$ROOT/scripts/lib/vecdb_patch.sh"

VECDB=${1:?usage: $0 <path-to-vecdb-checkout> [scratch-dir]}
VECDB=$(cd "$VECDB" && pwd)
[ -f "$VECDB/vecq/Cargo.toml" ] || { echo "❌ $VECDB is not a vecdb checkout (no vecq/Cargo.toml)" >&2; exit 1; }
SCRATCH=${2:-${IVALDI_VERIFY_DIR:-${TMPDIR:-/tmp}/ivaldi-vecdb-verify}}

SHA=$(vecdb_sha "$VECDB")
echo "▶ verifying ivaldi against vecdb $SHA in $SCRATCH"

mkdir -p "$SCRATCH"
rsync -a --delete --exclude target/ --exclude .git/ --exclude .cargo/config.toml "$ROOT/" "$SCRATCH/"

# Scratch config: this tree's config minus any vecdb patch, with the build
# output redirected to a sibling of this tree's target dir (never shared — the
# two trees resolve vecq to different sources).
CONFIG="$SCRATCH/.cargo/config.toml"
mkdir -p "$SCRATCH/.cargo"
if [ -f "$ROOT/.cargo/config.toml" ]; then
    cp "$ROOT/.cargo/config.toml" "$CONFIG"
    vecdb_patch_strip "$CONFIG"
    sed -i -E 's#^(build\.target-dir = ")([^"]+)"#\1\2-verify"#' "$CONFIG"
fi
if ! grep -q '^build.target-dir' "$CONFIG" 2>/dev/null; then
    printf 'build.target-dir = "%s/target"\n' "$SCRATCH" >> "$CONFIG"
fi
vecdb_patch_append "$CONFIG" "$VECDB"

cd "$SCRATCH"
LOG="$SCRATCH/verify.log"
: > "$LOG"
run() {
    echo "▶ $*" | tee -a "$LOG"
    "$@" 2>&1 | tee -a "$LOG"
    return "${PIPESTATUS[0]}"
}

run cargo update -p vecq -p vecdb-common
vecdb_lock_check "$LOG"
run make check
run make test
run ./tests/scripts/audit_code_health.sh
run ./tests/scripts/verify_middleware.sh
vecdb_lock_check "$LOG"

echo
echo "verified vecdb $SHA"
echo "(log: $LOG; working tree untouched: $(cd "$ROOT" && git status --porcelain | wc -l) modified entries before and after)"
