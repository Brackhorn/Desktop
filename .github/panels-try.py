"""Opens each small panel the way a person does and pictures it."""
import json, socket, subprocess, sys, time

def ask(**what):
    s = socket.socket(socket.AF_UNIX); s.settimeout(5); s.connect(sys.argv[1]); s.sendall(json.dumps(what).encode() + b'\n')
    got = json.loads(s.makefile().readline()); s.close(); print(what, '->', got.get('is'), got.get('error', ''), flush=True); time.sleep(0.5)

def see(name):
    time.sleep(0.8); subprocess.run(['import', '-window', 'root', '-crop', '1280x800+0+0', '+repage', '%s/panel-%s.png' % (sys.argv[2], name)])

def click(x, y): ask(point=[x / 1280, y / 800], click='left')

click(640, 380)
for t in ('Oil change is due at 48,200 miles', '1420 County Road 12', 'https://brackhorn.com'):
    ask(keys='ctrl+a'); ask(type=t); ask(keys='ctrl+a'); ask(keys='ctrl+c'); time.sleep(0.5)
ask(keys='super+v'); see('copied')
ask(keys='Down'); ask(keys='Enter'); see('pasted')
ask(keys='super+period'); see('emoji')
ask(type='truck'); see('emoji-found'); ask(keys='Enter'); time.sleep(1); see('emoji-put')
click(1205, 778); see('calendar'); click(1205, 778)
click(1162, 778); time.sleep(1.5); see('sound'); click(640, 90)

# Every window at once: some more of them first.
import os, re
env = dict(os.environ, WAYLAND_DISPLAY=re.search(r'brackhorn-(.+)\.settings$', sys.argv[1])[1], XDG_RUNTIME_DIR=os.path.abspath(os.path.dirname(sys.argv[1])))
more = [subprocess.Popen([a], env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL) for a in ('brackhorn-files', 'brackhorn-calculator', 'brackhorn-terminal')]
time.sleep(4)
click(352, 778); time.sleep(0.6); see('windows')
ask(keys='Right'); ask(keys='Enter'); see('windows-chosen')
ask(keys='super+Tab'); see('windows-again'); ask(keys='Escape')
for p in more: p.terminate()
time.sleep(1.5)

# The on-screen keyboard with fingers, two at once among them, and the magnifier. (no answer comes to a finger)
def finger(is_, x=0, y=0, n=0):
    s = socket.socket(socket.AF_UNIX); s.connect(sys.argv[1]); s.sendall(json.dumps(dict(touch=is_, x=x, y=y, finger=n)).encode() + b'\n'); time.sleep(0.12); s.close()
def tap(x, y, held=0.0): finger('down', x, y); time.sleep(held); finger('up')
ask(keys='ctrl+a'); ask(keys='BackSpace'); ask(keys='ctrl+super+o'); see('keyboard-empty')
def key(row, part): return 12 + 1256 * part, 535 + 61.5 * row
finger('down', *key(2, 0.315), 1); finger('down', *key(1, 0.082), 2); finger('up', n=1); finger('up', n=2)
tap(*key(2, 0.637)); tap(*key(0, 0.79)); see('keyboard-camp')
tap(590, 483); time.sleep(0.5); tap(*key(0, 0.04), held=0.7); see('keyboard-word')
ask(keys='ctrl+super+o'); time.sleep(0.5)

# It comes up by itself when a finger taps where text goes, and not for the mouse.
click(500, 200); time.sleep(1); see('keyboard-not-for-the-mouse')
tap(500, 200); time.sleep(1); see('keyboard-by-itself')
def osk():
    s = socket.socket(socket.AF_UNIX); s.settimeout(5); s.connect(sys.argv[1]); s.sendall(b'{"watch":true}\n')
    got = json.loads(s.makefile().readline()); s.close(); return got['access']['keyboard']
print('keyboard came by itself:', osk(), flush=True)
def set_(what, value):  # (nothing is said back when it's done)
    s = socket.socket(socket.AF_UNIX); s.connect(sys.argv[1]); s.sendall(json.dumps(dict(set=what, value=value)).encode() + b'\n'); time.sleep(0.4); s.close()
set_('screen-keyboard', False)

# The colors that are hard to tell apart, moved; and the light for a sound.
for c in ('green', 'blue', 'gray', 'none'):
    set_('colors', c); see('colors-' + c)
set_('flash', True); time.sleep(1.5)
s = socket.socket(socket.AF_UNIX); s.connect(sys.argv[1]); s.sendall(b'{"bell":true}\n'); s.close(); time.sleep(0.08)
subprocess.run(['import', '-window', 'root', '-crop', '1280x800+0+0', '+repage', '%s/panel-flash.png' % sys.argv[2]])
set_('flash', False)

# Type by talking: noise stands for a voice, and a stand-in for whisper.cpp says the words. (what it's given has to be a real sound)
listen = os.path.expanduser('~/.local/share/hearth/listen'); os.makedirs(listen + '/bin', exist_ok=True); os.makedirs(listen + '/models', exist_ok=True)
click(500, 200); ask(keys='super+h'); see('talk-without'); time.sleep(4.5)
open(listen + '/models/ggml-base.bin', 'w').write('x')
open(listen + '/bin/whisper-cli', 'w').write('#!/bin/sh\nffprobe -v error -show_entries stream=sample_rate,channels:format=duration -of csv "$4" > %s/talk-sound.txt 2>&1\necho " Meet me at the truck stop at noon."\necho " [BLANK_AUDIO]"\n' % os.path.abspath(sys.argv[2]))
os.chmod(listen + '/bin/whisper-cli', 0o755)
subprocess.run(['pactl', 'set-default-source', 'desk.monitor'])
ask(keys='ctrl+a'); ask(keys='BackSpace'); ask(keys='super+h')
subprocess.Popen('head -c 450000 /dev/urandom | paplay --raw', shell=True, stderr=subprocess.DEVNULL); time.sleep(0.6); see('talk-listening'); time.sleep(6); see('talk-written')
ask(keys='ctrl+a'); ask(keys='ctrl+c'); time.sleep(0.5)
got = subprocess.run(['timeout', '5', 'wl-paste', '-n'], env=env, capture_output=True, text=True).stdout
print('said out loud: %r' % got, open(sys.argv[2] + '/talk-sound.txt').read() if os.path.exists(sys.argv[2] + '/talk-sound.txt') else 'no sound came', flush=True)
print('typed by talking:', 'Meet me at the truck stop at noon.' in got and 'BLANK' not in got, flush=True)
click(500, 200); ask(keys='super+equal'); see('magnifier'); ask(keys='super+equal'); ask(keys='super+minus')

# Settings is the app, from its shortcut and from the start menu, and only one of it.
def settings(): return len(subprocess.run(['pgrep', '-x', 'brackhorn-setti'], capture_output=True, text=True).stdout.split())
ask(keys='super+i'); time.sleep(3); first = settings(); see('settings-by-keys')
ask(keys='alt+F4'); time.sleep(1.5); gone = settings()
ask(keys='Super_L'); time.sleep(1); ask(type='settings'); time.sleep(1); see('settings-found'); ask(keys='Enter'); time.sleep(3); again = settings(); see('settings-by-menu')
ask(keys='super+i'); time.sleep(1.5)
print('Settings is the app:', (first, gone, again, settings()) == (1, 0, 1, 1), first, gone, again, settings(), flush=True)
