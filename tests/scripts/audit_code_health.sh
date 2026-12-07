#!/bin/bash
set -e

# Colors
GREEN='\033[0;32m'
BLUE='\033[0;34m'
YELLOW='\033[1;33m'
RED='\033[0;31m'
PURPLE='\033[0;35m'
NC='\033[0m'

echo -e "${BLUE}=== Ivaldi Code Health Audit ===${NC}"

# Thresholds
INFO_LIMIT=200
WARN_LIMIT=300
ERROR_LIMIT=400
CRITICAL_LIMIT=500

STATUS=0

# Find all .rs files, ignoring target and other artifacts
# Using fd if available, else find
if command -v fd &> /dev/null; then
    FILES=$(fd -e rs -E target -E .git -E .ivaldi)
else
    FILES=$(find . -name "*.rs" -not -path "*/target/*" -not -path "*/.git/*" -not -path "*/.ivaldi/*")
fi

echo -e "Scanning $(echo "$FILES" | wc -l) files..."
echo ""

while IFS= read -r file; do
    LINES=$(wc -l < "$file")
    
    if [ "$LINES" -gt "$CRITICAL_LIMIT" ]; then
        echo -e "${PURPLE}[CRITICAL]${NC} $file: $LINES lines (> $CRITICAL_LIMIT)"
        STATUS=1
    elif [ "$LINES" -gt "$ERROR_LIMIT" ]; then
        echo -e "${RED}[ERROR]   ${NC} $file: $LINES lines (> $ERROR_LIMIT)"
        STATUS=1
    elif [ "$LINES" -gt "$WARN_LIMIT" ]; then
        echo -e "${YELLOW}[WARNING] ${NC} $file: $LINES lines (> $WARN_LIMIT)"
    elif [ "$LINES" -gt "$INFO_LIMIT" ]; then
        echo -e "${BLUE}[INFO]    ${NC} $file: $LINES lines (> $INFO_LIMIT)"
    fi
done <<< "$FILES"

echo ""
# Lens-system cheat check: analyze.rs must not contain re_fn.*pub.*fn regex cheat
if grep -rq "re_fn.*pub.*fn" ivaldi-core/src/observe/analyze/; then
    echo -e "${RED}[CHEAT] ivaldi-core/src/observe/analyze/ still contains re_fn.*pub.*fn regex cheat${NC}"
    STATUS=1
else
    echo -e "${GREEN}[OK] No re_fn.*pub.*fn cheat in analyze.rs${NC}"
fi

echo ""
# Panic audit: no bare .unwrap() in production paths.
# Scans each src file up to its test-module marker — #[cfg(test)] or a
# compound gate such as #[cfg(all(test, unix))]; tests are exempt.
# Use .expect("reason") for invariants, or propagate the error.
UNWRAP_HITS=$(find ivaldi-core/src ivaldi-server/src ivaldi-cli/src -name '*.rs' -not -path '*/tests/*' -not -name 'tests.rs' -print0 \
    | while IFS= read -r -d '' f; do
    awk -v F="$f" '/#\[cfg\((all\()?test[,)]/{exit} /\.unwrap\(\)/ && !/unwrap\(\)`/ {print F": "FNR": "$0}' "$f"
done)
if [ -n "$UNWRAP_HITS" ]; then
    echo -e "${RED}[PANIC-AUDIT] bare .unwrap() in production paths:${NC}"
    echo "$UNWRAP_HITS"
    STATUS=1
else
    echo -e "${GREEN}[OK] No bare .unwrap() in production paths${NC}"
fi

echo ""
# Docs-parity: MAN_HUMAN.md is hand-written
# (only CONFIGURATION.md/MAN_AGENT.json/runtime_manual.json/ivaldi.schema.json
# are build-generated), so parity must be gated. Every CLI subcommand and
# every edit selector flag must appear in the human man page.
DOC_MISSES=""
for cmd in find read list write edit undo; do
    grep -qi "ivaldi ${cmd}" docs/MAN_HUMAN.md || DOC_MISSES="$DOC_MISSES cli:${cmd}"
done
for flag in --query --section --anchor --grep --from --to --replacement; do
    grep -q -- "$flag" docs/MAN_HUMAN.md || DOC_MISSES="$DOC_MISSES edit:${flag}"
done
if [ -n "$DOC_MISSES" ]; then
    echo -e "${RED}[DOC-PARITY] MAN_HUMAN.md missing:${NC}$DOC_MISSES"
    STATUS=1
else
    echo -e "${GREEN}[OK] MAN_HUMAN.md covers all CLI subcommands and edit selectors${NC}"
fi

echo ""
if [ $STATUS -eq 0 ]; then
    echo -e "${GREEN}Code health check passed.${NC}"
else
    echo -e "${RED}Code health check failed. Files exceed absolute limits.${NC}"
fi

exit $STATUS
