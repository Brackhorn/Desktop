#!/bin/sh
# Build: toolbox run -c brackhorn-dev cargo build -p brackhorn --bin brackhorn --examples
# Run only through: python3 tools/test-nested.py -- sh tools/test-anim.sh
set -eu
cd "$(dirname "$0")/.."
BUILD_DIR="${BRACKHORN_BUILD_DIR:-target/debug}"
LOG_DIR=$(mktemp -d "${TMPDIR:-/tmp}/brackhorn-anim-test.XXXXXX")
for fixture in ${BRACKHORN_ANIM_CASES:-native native-late x11 x11-margins}; do
    delay=0
    spawn="'$BUILD_DIR/examples/anim-client'"
    case "$fixture" in
        native-late) delay=450 ;;
        x11|x11-margins) spawn="env BRACKHORN_TEST_RESIZE=1 BRACKHORN_X11_FIXTURE=nosync-slow '$BUILD_DIR/examples/x11-resize-client'" ;;
    esac
    if [ "$fixture" = x11-margins ]; then
        spawn="env BRACKHORN_TEST_RESIZE=1 BRACKHORN_X11_FIXTURE=nosync-slow-margins '$BUILD_DIR/examples/x11-resize-client'"
    fi
    log="$LOG_DIR/$fixture.log"
    if ! BRACKHORN_LOG='info,smithay=warn' BRACKHORN_TEST_ANIM=1 BRACKHORN_ANIM_DELAY_MS="$delay" \
        BRACKHORN_DEV_SPAWN="$spawn" timeout 40s "$BUILD_DIR/brackhorn" --nested >"$log" 2>&1; then
        echo "FAIL $fixture (see $log)" >&2
        exit 1
    fi
    if ! grep -q 'animation regression: completed.*passed=true' "$log" \
        || grep -Eq 'ProtocolError|panicked' "$log"; then
        echo "FAIL $fixture (see $log)" >&2
        exit 1
    fi
    echo "PASS $fixture"
done
echo "Animation logs: $LOG_DIR"
