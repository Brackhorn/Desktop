#!/bin/sh
# Run through: python3 tools/test-nested.py -- sh tools/test-wallpaper.sh
set -eu
cd "$(dirname "$0")/.."
case "${XDG_CONFIG_HOME:-}" in /tmp/brackhorn-test-*/config) ;; *) echo "Use tools/test-nested.py" >&2; exit 1;; esac
log="$XDG_STATE_HOME/wallpaper-test.log"
BRACKHORN_LOG='info,smithay=warn' BRACKHORN_TEST_WALLPAPER=1 BRACKHORN_DEV_SPAWN='' \
    timeout 30s "${BRACKHORN_BUILD_DIR:-target/release}/brackhorn" --nested >"$log" 2>&1
grep -q 'wallpaper regression: completed passed=true' "$log"
echo "PASS photo switching, persisted selection, automatic accent, generated recolour and dark-mode refresh ($log)"
