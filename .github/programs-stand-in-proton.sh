#!/bin/sh
# Stands in for what the system has to run a program with Proton: hearth-winapps (open FILE, run ID), and hearth-proton-run when it's called that.
root="$HOME/Games/Windows apps"
case "$0" in *proton-run) [ "$1" = reg ] && cp "$(printf %s "$3" | sed 's/^Z://; s/\\/\//g')" "$WINEPREFIX/imported.reg"; exit ;; esac
case "$1" in
  open) d="$root/Sketcher"; mkdir -p "$d/prefix/drive_c"; printf '{"id": "sketcher", "exe": "%s"}' "$2" > "$d/hearth-app.json" ;;
  run) d="$(dirname "$(grep -l "\"id\": \"$2\"" "$root"/*/hearth-app.json | head -1)")" ;;
esac
echo proton >> "$d/ways.txt"; a="$d/prefix/drive_c/users/steamuser/AppData/Roaming/Northfield"; mkdir -p "$a"
[ -e "$a/last.txt" ] && cp "$a/last.txt" "$d/found.txt"
sleep 1; echo "drawn with Proton" > "$a/last.txt"
printf 'WINE REGISTRY Version 2\n\n[Software\\\\Northfield] 17\n"Zoom"="5"\n' > "$d/prefix/user.reg"
echo '{"crashed": false}'
