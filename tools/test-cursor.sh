#!/bin/sh
# Test compositor cursor ownership using a real Files window in nested Brackhorn.
# Build first: toolbox run -c brackhorn-dev cargo build --release --workspace
set -eu
cd "$(dirname "$0")/.."
BUILD_DIR="${BRACKHORN_BUILD_DIR:-target/release}"
LOG_DIR=$(mktemp -d "${TMPDIR:-/tmp}/brackhorn-cursor-test.XXXXXX")
if ! BRACKHORN_LOG='info,smithay=warn' BRACKHORN_TEST_CURSOR=1 \
    BRACKHORN_DEV_SPAWN="'$BUILD_DIR/brackhorn-files'" \
    timeout 15s "$BUILD_DIR/brackhorn" --nested >"$LOG_DIR/cursor.log" 2>&1; then
    echo "FAIL cursor test (see $LOG_DIR/cursor.log)" >&2
    exit 1
fi
if ! grep -q 'cursor regression: completed passed=true' "$LOG_DIR/cursor.log" \
    || grep -Eq 'ProtocolError|panicked' "$LOG_DIR/cursor.log"; then
    echo "FAIL cursor assertions (see $LOG_DIR/cursor.log)" >&2
    exit 1
fi
echo "PASS cursor ownership, stationary window entry and client cursor preservation"
echo "Cursor test log: $LOG_DIR/cursor.log"
