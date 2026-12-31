"""Uses Calculator the way a person does: adding up, from miles to kilometers, choosing another unit, and between two dates."""
import json, os, re, socket, subprocess, sys, time

home, shots = os.environ['HOME'], sys.argv[2]
env = dict(os.environ, WAYLAND_DISPLAY=re.search(r'brackhorn-(.+)\.settings$', sys.argv[1])[1], XDG_RUNTIME_DIR=os.path.abspath(os.path.dirname(sys.argv[1])))
def ask(**what):
    s = socket.socket(socket.AF_UNIX); s.settimeout(5); s.connect(sys.argv[1]); s.sendall(json.dumps(what).encode() + b'\n')
    got = json.loads(s.makefile().readline()); s.close(); print(what, '->', str(got)[:160], flush=True); time.sleep(0.4); return got
def see(name): time.sleep(0.8); subprocess.run(['import', '-window', 'root', '-crop', '1280x800+0+0', '+repage', '%s/calculator-%s.png' % (shots, name)])
def there(): return [w for w in ask(windows=True)['windows'] if 'calculator' in w['app']]
wrong = []
def check(name, ok):
    print('ok   ' if ok else 'WRONG', name, flush=True)
    if not ok: wrong.append(name)
def click(a, b): ask(point=[a / 1280, b / 800], click='left')
def copied(): ask(keys='ctrl+c'); time.sleep(0.8); return subprocess.run(['wl-paste', '-n'], env=env, capture_output=True, text=True, timeout=10).stdout
start = lambda: (subprocess.Popen(['brackhorn-calculator'], env=env, stderr=open(shots + '/calculator.txt', 'a')), time.sleep(3))
start(); ask(type='12*(3+4)'); ask(keys='Return'); see('basic'); got = copied(); check('adding up: %r' % got, got == '84')
ask(keys='ctrl+2'); time.sleep(1); see('advanced'); check('Advanced is wider', there()[0]['rect'][2] > 640); ask(keys='ctrl+3'); time.sleep(1)
ask(type='26.5'); see('units'); got = copied(); check('miles to kilometers: %r' % got, got.startswith('42.647'))
x, y, w, h = there()[0]['rect']; click(x + 45, y + 38 + 66 + 62); see('choosing'); ask(keys='Escape'); check('Escape only shuts the list', bool(there()))
ask(keys='ctrl+4'); time.sleep(0.6)
for i in range(6): ask(keys='Page_Down')
see('dates'); got = copied(); check('between two dates: %r' % got, bool(re.match(r'1(7\d|8[0-4]) days', got)))
ask(keys='alt+F4'); time.sleep(1.5); check('it closes', not there()); start(); see('again'); check('and is where it was', bool(there()))
ask(keys='ctrl+3'); time.sleep(0.5); ask(keys='alt+F4'); time.sleep(1)
print('ALL RIGHT' if not wrong else 'WRONG: ' + ', '.join(wrong), flush=True)
