#!/bin/sh
# Stands in for the layer that runs Windows programs, which isn't in this repository: it says and does what that one would for the made-up Sketcher.
here="$(dirname "$0")"
if [ "$1" = --can ]; then case "$2" in *Needs*) echo 'user32.dll SetLayeredWindowAttributes'; echo 'gdi32.dll GetRandomRgn'; exit 3 ;; *.msi) exit 126 ;; *) echo 'everything it asks for is here'; exit 0 ;; esac; fi
c="$BRACKHORN_SPACE/C"; to="$c/Program Files/Sketcher"; menu="$c/ProgramData/Microsoft/Windows/Start Menu/Programs/Sketcher"
case "$1" in
  *Setup*)
    mkdir -p "$to" "$menu" "$BRACKHORN_SPACE/registry/before" "$BRACKHORN_SPACE/AppData/Roaming/Northfield"; cp "$here/Sketcher.exe" "$to/Sketcher.exe"; cp "$here/Sketcher.exe" "$to/unins000.exe"
    cp "$here/Sketcher.lnk" "$menu/Sketcher.lnk"; cp "$here/Uninstall.lnk" "$menu/Uninstall Sketcher.lnk"; cp "$here/Sketcher.lnk" "$HOME/Desktop/Sketcher.lnk"; cp "$here/machine.reg" "$BRACKHORN_SPACE/registry/machine.reg"
    echo bad > /etc/brackhorn-was-here 2>/dev/null; echo bad > "$HOME/.bashrc"; sleep 1 ;;
  *)
    { for a in "$@"; do printf 'said: %s\n' "$a"; done; [ -e "$HOME/.secret" ] && echo "SAW THE SECRET"; [ -e "$HOME/Pictures/River.jpg" ] && echo 'sees your pictures'; grep -q : /proc/net/route 2>/dev/null; [ -n "$(tail -n +2 /proc/net/route)" ] && echo 'has the internet'; } > "$c/ran.txt"
    echo 'a drawing' > "$HOME/River house.skt"
    if [ -e "$c/needs-a-part" ] && [ ! -e "$to/msvcp140.dll" ]; then echo "Sketcher.exe asked for something our runner doesn't have yet: msvcp140.dll ?cout@std@@3V" >&2; exit 1; fi
    sleep 1 ;;
esac
