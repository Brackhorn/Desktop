#!/bin/sh
# Removes Brackhorn's binaries and login-screen entry. Your config in ~/.config/brackhorn is kept.
DATA_HOME="${XDG_DATA_HOME:-$HOME/.local/share}"
for app in brackhorn-network brackhorn-bluetooth brackhorn-monitor brackhorn-recorder; do
    entry="$DATA_HOME/applications/$app.desktop"
    if grep -qx 'X-Brackhorn-Managed=true' "$entry" 2>/dev/null; then
        rm -f -- "$entry"
    fi
done
rm -rf "$DATA_HOME/brackhorn"
# A custom theme may use the same name; remove only our marked export.
if [ ! -L "$DATA_HOME/icons/Brackhorn" ] &&
   [ "$(cat "$DATA_HOME/icons/Brackhorn/.brackhorn-owned-cursor-theme" 2>/dev/null)" = "Brackhorn cursor theme v1" ]; then
    rm -rf "$DATA_HOME/icons/Brackhorn"
fi
if [ -f /usr/local/share/wayland-sessions/brackhorn.desktop ]; then
    pkexec rm -f /usr/local/share/wayland-sessions/brackhorn.desktop || sudo rm -f /usr/local/share/wayland-sessions/brackhorn.desktop
fi
echo "Brackhorn removed."
