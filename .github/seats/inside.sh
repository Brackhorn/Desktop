#!/bin/bash
# Runs inside the virtual PC: two people, one card, two screens, two keyboards. What happened goes to $1; who is where by its marks.
out=$1; repo=$2
mark() { echo "$(cut -d' ' -f1 /proc/uptime) $*" | tee -a "$out/inside.txt"; : > "$out/mark-$1"; sync; }
exec > "$out/console.txt" 2>&1
uname -r; ls /dev/dri /sys/class/drm; modprobe -a virtio_gpu virtio_input; udevadm trigger; udevadm settle
for c in /sys/class/drm/card*-*; do echo "$c $(cat "$c/status")"; done
grep -H . /sys/class/input/event*/device/{name,uniq}
mkdir -p /tmp/.X11-unix /tmp/b /run/seats; chmod 1777 /tmp/.X11-unix
cp "$repo"/target/release/brackhorn{,-notepad,-files,-keeper} /tmp/b/
key() { for d in /sys/class/input/event*/device; do [ "$(cat $d/uniq)" = "$1" ] && echo "$(cat $d/id/vendor):$(cat $d/id/product):$1" && return; done; }
mkdir -p /etc/brackhorn; echo "{\"on\": true, \"people\": [{\"user\": \"robin\", \"screen\": \"Virtual-1\", \"things\": [\"$(key robin-keys)\"]}, {\"user\": \"sam\", \"screen\": \"Virtual-2\", \"things\": [\"$(key sam-keys)\"]}]}" > /run/people.json; cat /run/people.json
/tmp/b/brackhorn-keeper /run/people.json /run/seats > "$out/holder.txt" 2>&1 & holder=$!
sleep 1
person() { # somebody's own desktop, as their own account
  local n=$1 u; u=$(id -u "$n"); mkdir -p "/tmp/home/$n" "/tmp/run/$u"; chown -R "$n:" "/tmp/home/$n" "/tmp/run/$u"; chmod 700 "/tmp/home/$n" "/tmp/run/$u"; rm -f "/tmp/run/$u/up"
  mkdir -p "/tmp/home/$n/.config/brackhorn"; printf '[display.Virtual-1]\nmode = "1280x800"\n[display.Virtual-2]\nmode = "1280x800"\n' > "/tmp/home/$n/.config/brackhorn/config.toml"; chown -R "$n:" "/tmp/home/$n"
  setsid setpriv --reuid "$n" --regid "$n" --init-groups env -i PATH=/tmp/b:/usr/bin:/bin HOME="/tmp/home/$n" USER="$n" XDG_RUNTIME_DIR="/tmp/run/$u" LIBSEAT_BACKEND=seatd SEATD_SOCK="${SOCK:-/run/seats/$n}" \
    LIBGL_ALWAYS_SOFTWARE=1 BRACKHORN_LOG=info,brackhorn=debug BRACKHORN_READY="/tmp/run/$u/up" BRACKHORN_DEV_SPAWN=brackhorn-notepad dbus-run-session brackhorn --tty >> "$out/$n.txt" 2>&1 &
}
up() { for _ in $(seq 90); do [ -e "/tmp/run/$(id -u "$1")/up" ] && return 0; sleep 1; done; mark "late-$1"; return 1; }
drew() { # somebody's desktop as it drew it itself: $1 who, $2 the picture's name
  local r="/tmp/run/$(id -u "$1")"; setpriv --reuid "$1" --regid "$1" --init-groups env XDG_RUNTIME_DIR="$r" WAYLAND_DISPLAY="$(ls "$r" | grep -xE 'wayland-[0-9]+' | head -1)" timeout 15 grim - > "$out/$2.png" || echo "no picture from inside: $1"
}
# what Sam's Notepad has in it, letter by letter (it keeps what isn't saved)
(while sleep 1; do cat /tmp/home/sam/.local/state/brackhorn/notepad/*.json > "$out/sam-text.new" 2>/dev/null && mv "$out/sam-text.new" "$out/sam-text.json"; done) &
pid() { pgrep -u "$1" -x brackhorn; }
person robin; person sam; up robin; up sam
ask() { python3 -c 'import json,socket,sys; s=socket.socket(socket.AF_UNIX); s.connect("/run/seats/control"); s.sendall((sys.argv[1]+"\n").encode()); print(s.makefile().readline().strip())' "$1"; }
ask '{"ask": "who"}' > "$out/who.txt"; ask '{"ask": "things"}' >> "$out/who.txt"; setpriv --reuid robin --regid robin --clear-groups python3 -c 'import socket; s=socket.socket(socket.AF_UNIX); s.connect("/run/seats/control"); s.sendall(b"{\"ask\": \"press\"}\n"); print(s.makefile().readline().strip())' >> "$out/who.txt"
setpriv --reuid robin --regid robin --clear-groups python3 -c 'import socket; s=socket.socket(socket.AF_UNIX); s.connect("/run/seats/sam")' 2>> "$out/who.txt" && echo "ROBIN GOT IN AT SAM'S" >> "$out/who.txt"
for n in robin sam; do p=$(pid $n); echo "$n: $(id -u $n), $p, $(grep -E '^(Pss|Rss):' /proc/"$p"/smaps_rollup | tr -s ' \n' ' ')" >> "$out/memory.txt"; done
before=$(pid sam); sleep 12; mark both; sleep 60; drew robin inside-robin; drew sam inside-sam
kill -9 "$(pid robin)"; mark fell; sleep 45
[ "$(pid sam)" = "$before" ] && mark sam-stayed
person robin; up robin && sleep 12 && mark back; sleep 70
p=$(pid robin); kill -TERM "$p"; for _ in $(seq 20); do kill -0 "$p" 2>/dev/null || { mark out; break; }; sleep .5; done; sleep 50   # (signing out ends the desktop this way)
[ "$(pid sam)" = "$before" ] && kill -0 $holder && mark all-there
for n in robin sam; do cp "/tmp/home/$n/.local/state/brackhorn/brackhorn.log" "$out/$n.log"; done
# The same desktop the ordinary way, alone with the whole card, to compare with.
kill "$(pid sam)" $holder; sleep 3; seatd -g robin > "$out/seatd.txt" 2>&1 & sleep 1
rm -f "/tmp/run/$(id -u robin)/up"
SOCK=/run/seatd.sock person robin; up robin && sleep 15 && drew robin inside-plain && mark plain; sleep 25
dmesg | grep -i 'drm\|virtio' | tail -40 > "$out/kernel.txt"; mark end
