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
click(1243, 778); see('calendar'); click(1243, 778)
click(1200, 778); see('sound')
