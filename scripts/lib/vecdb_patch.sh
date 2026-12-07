#!/bin/bash
# scripts/lib/vecdb_patch.sh — the ONE place that writes or removes the vecdb
# [patch] block in a .cargo/config.toml (RELEASE.md §1b handshake).
#
# Sourced by scripts/vecdb_dev.sh, scripts/vecdb_verify.sh, scripts/vecdb_pin.sh.
# Nothing else edits that block; nobody hand-edits it.

VECDB_GIT_URL="https://github.com/daryltucker/vecdb"
VECDB_PATCH_BEGIN="# BEGIN vecdb dev-loop patch (managed by scripts/lib/vecdb_patch.sh)"
VECDB_PATCH_END="# END vecdb dev-loop patch"

# vecdb_patch_strip FILE — remove a managed block (and any unmanaged
# [patch."…/vecdb"] table left over from hand edits). Leaves other content.
vecdb_patch_strip() {
    local file=$1
    [ -f "$file" ] || return 0
    local tmp
    tmp=$(mktemp)
    awk -v begin="$VECDB_PATCH_BEGIN" -v end="$VECDB_PATCH_END" -v url="$VECDB_GIT_URL" '
        $0 == begin { skipping = 1; next }
        $0 == end { skipping = 0; next }
        skipping { next }
        # An unmanaged table header for the vecdb patch: drop it and its keys
        # (until the next table header or a blank line).
        index($0, "[patch.\"" url "\"]") == 1 { unmanaged = 1; next }
        unmanaged && (/^\[/ || /^[[:space:]]*$/) { unmanaged = 0 }
        unmanaged { next }
        { print }
    ' "$file" > "$tmp"
    mv "$tmp" "$file"
}

# vecdb_patch_append FILE VECDB_DIR — append the managed block pointing at a
# local vecdb checkout. Call vecdb_patch_strip first for idempotence.
vecdb_patch_append() {
    local file=$1 vecdb=$2
    mkdir -p "$(dirname "$file")"
    # Decide before opening the file for append: a non-empty file whose last
    # byte is not a newline needs one so the block starts on its own line.
    local needs_newline=0
    if [ -s "$file" ] && [ -n "$(tail -c1 "$file")" ]; then needs_newline=1; fi
    {
        [ "$needs_newline" -eq 1 ] && echo
        echo "$VECDB_PATCH_BEGIN"
        echo "# Dev loop against a local vecdb checkout (planning/RELEASE.md §1b)."
        echo "# Removed by scripts/vecdb_pin.sh; scripts/sanity_check.sh refuses a release with it."
        echo "[patch.\"$VECDB_GIT_URL\"]"
        echo "vecq = { path = \"$vecdb/vecq\" }"
        echo "vecdb-common = { path = \"$vecdb/vecdb-common\" }"
        echo "$VECDB_PATCH_END"
    } >> "$file"
}

# vecdb_patch_present FILE — exit 0 when a vecdb patch table is in FILE.
vecdb_patch_present() {
    [ -f "$1" ] && grep -Fq "[patch.\"$VECDB_GIT_URL\"]" "$1"
}

# vecdb_sha DIR — short sha of a vecdb checkout, "-dirty" when its tree is not clean.
vecdb_sha() {
    local dir=$1 sha
    sha=$(git -C "$dir" rev-parse --short HEAD)
    if [ -n "$(git -C "$dir" status --porcelain)" ]; then
        sha="$sha-dirty"
    fi
    echo "$sha"
}

# vecdb_lock_check LOGFILE — fail when cargo reported the patch unused (the
# trap: a patch that is not in the crate graph silently builds the pinned tag).
vecdb_lock_check() {
    if grep -q 'warning: patch' "$1"; then
        echo "❌ cargo ignored the vecdb patch (see '$1'): the run proved nothing" >&2
        return 1
    fi
}
