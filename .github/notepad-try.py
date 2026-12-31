"""Uses Notepad the way a person does: colored code, finding, tabs, a system file, and what wasn't saved after it was stopped."""
import json, os, re, socket, subprocess, sys, time

home, shots = os.environ['HOME'], sys.argv[2]
env = dict(os.environ, WAYLAND_DISPLAY=re.search(r'brackhorn-(.+)\.settings$', sys.argv[1])[1], XDG_RUNTIME_DIR=os.path.abspath(os.path.dirname(sys.argv[1])))
def ask(**what):
    s = socket.socket(socket.AF_UNIX); s.settimeout(5); s.connect(sys.argv[1]); s.sendall(json.dumps(what).encode() + b'\n')
    got = json.loads(s.makefile().readline()); s.close(); print(what, '->', str(got)[:200], flush=True); time.sleep(0.4); return got
def see(name): time.sleep(0.8); subprocess.run(['import', '-window', 'root', '-crop', '1280x800+0+0', '+repage', '%s/notepad-%s.png' % (shots, name)])
def start(*files):
    p = subprocess.Popen(['brackhorn-notepad', *files], env=env, stderr=open(shots + '/notepad.txt', 'a')); time.sleep(3); return p
def there(): return [w for w in ask(windows=True)['windows'] if 'notepad' in w['app']]
def title(): w = there(); return w[0].get('title', '') if w else ''
wrong = []
def check(name, ok):
    print('ok   ' if ok else 'WRONG', name, flush=True)
    if not ok: wrong.append(name)

code = '''# How full every drive is, once a day
import shutil, time

def full(path):
    use = shutil.disk_usage(path)
    return round(use.used / use.total * 100)

while True:
    for name in ["/home", "/games"]:
        p = full(name)
        if p > 90:
            print(f"{name} is {p}% full")
    time.sleep(86400)
'''
open(home + '/drives.py', 'w').write(code)
subprocess.run(['sudo', 'sh', '-c', 'echo "127.0.0.1 localhost" > /etc/hosts-try; rm -f /etc/hosts-try.before'])
p = start(home + '/drives.py', '/etc/hosts-try'); check('two files, two tabs', title().startswith('hosts-try'))
ask(keys='ctrl+End'); ask(type='192.168.1.20 server'); ask(keys='ctrl+s'); time.sleep(2)
check('a system file is saved', '192.168.1.20 server' in open('/etc/hosts-try').read())
check('and the one from before is kept', os.path.exists('/etc/hosts-try.before') and 'server' not in open('/etc/hosts-try.before').read())
ask(keys='ctrl+Tab'); check('the other tab', title().startswith('drives.py'))
for k in ['Down'] * 9 + ['End']: ask(keys=k)
see('code'); ask(keys='ctrl+f'); ask(type='full'); ask(keys='Enter'); see('find')
ask(keys='Escape'); ask(keys='ctrl+End'); ask(type='    x = 1'); ask(keys='Enter'); ask(type='y = 2'); ask(keys='ctrl+s'); time.sleep(0.5)
check('a new line begins under the one before', open(home + '/drives.py').read().endswith('    x = 1\n    y = 2'))
ask(keys='ctrl+n'); ask(type='Leave at 6 AM. The tent, the grill and 2 lamps.'); time.sleep(2); see('tabs')
# Spelling, as Settings turns it on.
conf = os.environ.get('XDG_CONFIG_HOME', home + '/.config') + '/KDE'; os.makedirs(conf, exist_ok=True)
open(conf + '/Sonnet.conf', 'w').write('[General]\ncheckerEnabledByDefault=true\n')
time.sleep(2.2); ask(keys='Enter'); ask(type='Dont forget teh cooler and Neverdeep.'); time.sleep(2.5); ask(keys='Left'); ask(keys='Right'); see('spelling')
def word_at(w):
    subprocess.run(['import', '-window', 'root', '-crop', '1280x800+0+0', '+repage', '-resize', '300%', '/tmp/w.png'])
    for l in subprocess.run(['tesseract', '/tmp/w.png', '-', '--psm', '11', 'tsv'], capture_output=True, text=True).stdout.splitlines()[1:]:
        c = l.split('\t')
        if c[-1].strip('.,') == w: return (int(c[6]) + int(c[8]) / 2) / 3, (int(c[7]) + int(c[9]) / 2) / 3
at = word_at('teh'); print('teh is at', at, flush=True)
if at: ask(point=[at[0] / 1280, at[1] / 800], click='right'); time.sleep(0.6); see('spelling-instead'); ask(point=[(at[0] + 30) / 1280, (at[1] + 36) / 800], click='left'); time.sleep(0.5); see('spelling-right')
ask(keys='ctrl+a'); ask(keys='ctrl+c'); time.sleep(0.5)
got = subprocess.run(['timeout', '5', 'wl-paste', '-n'], env=env, capture_output=True, text=True).stdout
check('a word is put right: %r' % got, at and 'teh' not in got and 'Dont forget' in got and got != '')
ask(keys='ctrl+a'); ask(type='Leave at 6 AM. The tent, the grill and 2 lamps.'); time.sleep(2)
p.kill(); p.wait(); time.sleep(1); p = start(); see('left'); check('what was not saved is there again', title().startswith('*Untitled'))
w = there()[0]['rect']; ask(keys='ctrl+w'); time.sleep(0.5); see('asks'); ask(keys='Escape')
x, y, ww, h = w; ask(point=[(x + ww - 12 - 20 - 30 - (108 if ww > 900 else 0)) / 1280, (y + h - 32 - 50 - 44) / 800], click='left'); time.sleep(0.8); see('left-save')
ask(keys='ctrl+a'); ask(type=home + '/Trip plan.txt'); ask(keys='Enter'); time.sleep(1)
check('and can be saved', os.path.exists(home + '/Trip plan.txt') and 'grill' in open(home + '/Trip plan.txt').read())
kept = os.path.join(os.environ.get('XDG_STATE_HOME', home + '/.local/state'), 'brackhorn/notepad')
check('nothing is kept after that: %s' % os.listdir(kept), not [f for f in os.listdir(kept) if f.endswith('.json')])
ask(keys='ctrl+w'); time.sleep(1.5); check('closing the last tab closes it', not there() and p.poll() is not None)
print('ALL RIGHT' if not wrong else 'WRONG: ' + ', '.join(wrong), flush=True)
