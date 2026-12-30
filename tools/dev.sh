#!/bin/sh
# Rebuild Brackhorn and (re)start it as a window on the current desktop.
# PROFILE=release for timing work; BRACKHORN_DEV_SPAWN picks the app opened inside.
cd "$(dirname "$0")/.." || exit 1
PROFILE="${PROFILE:-debug}"
FLAG=""
[ "$PROFILE" = release ] && FLAG="--release"
toolbox run -c brackhorn-dev cargo build --workspace $FLAG || exit 1
pkill -f 'target/(debug|release)/brackhorn --nested' && sleep 0.5
mkdir -p shots
PATH="$PWD/target/$PROFILE:$PATH" \
BRACKHORN_DEV_SPAWN="${BRACKHORN_DEV_SPAWN-target/$PROFILE/brackhorn-terminal}" BRACKHORN_LOG="${BRACKHORN_LOG:-info,brackhorn=debug}" \
    setsid "target/$PROFILE/brackhorn" --nested >shots/nested.log 2>&1 </dev/null &
echo "Brackhorn running (log: shots/nested.log)"
