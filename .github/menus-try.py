"""The bar's right-click menus and what's set in them, used the way a person does: says what's wrong, and pictures them."""
import json, os, re, socket, subprocess, sys, time

line, shots = sys.argv[1:3]; wrong = []
def check(name, ok, more=''):
    print('ok   ' if ok else 'WRONG', name, '' if ok else '· %s' % str(more)[:300], flush=True)
    if not ok: wrong.append(name)
def ask(**what):
    s = socket.socket(socket.AF_UNIX); s.settimeout(5); s.connect(line); s.sendall(json.dumps(what).encode() + b'\n')
    got = json.loads(s.makefile().readline()); s.close(); time.sleep(0.45); return got
def desk():
    s = socket.socket(socket.AF_UNIX); s.settimeout(5); s.connect(line); s.sendall(b'{"watch":true}\n'); v = json.loads(s.makefile().readline()); s.close(); return v
def see(name): time.sleep(0.7); subprocess.run(['import', '-window', 'root', '-crop', '1280x800+0+0', '+repage', '%s/menu-%s.png' % (shots, name)])
def click(x, y, b='left'): ask(point=[x / 1280, y / 800], click=b)
def bar(what, value):
    s = socket.socket(socket.AF_UNIX); s.connect(line); s.sendall(json.dumps({'set': what, 'value': value}).encode() + b'\n'); time.sleep(0.5); s.close(); return desk()['bar']
env = dict(os.environ, WAYLAND_DISPLAY=re.search(r'brackhorn-(.+)\.settings$', line)[1], XDG_RUNTIME_DIR=os.path.abspath(os.path.dirname(line)))

ask(keys='Escape')
click(24, 778, 'right'); see('start'); ask(keys='Escape')
EMPTY = (760, 778)
click(*EMPTY, 'right'); see('empty')
ask(keys='Down'); ask(keys='Right'); see('on-the-bar')
# (the first line of what opened beside it: the search box)
ask(keys='Enter'); b = desk()['bar']; check('the search box goes with its line', b['search'] is False, b); see('no-search')
check('and it comes back', bar('bar-search', True)['search'] is True)
click(*EMPTY, 'right')
for _ in range(4): ask(keys='Down')
ask(keys='Enter'); b = desk()['bar']; check('the third line puts the icons in the middle', b['middle'] is True, b); see('middle'); bar('bar-middle', False)
click(1162, 778, 'right'); time.sleep(1.2); see('sound'); ask(keys='Escape')
click(1205, 778, 'right'); see('clock'); ask(keys='Escape')
more = [subprocess.Popen([a], env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL) for a in ('brackhorn-files', 'brackhorn-files', 'brackhorn-calculator')]
time.sleep(4)
click(401, 778, 'right'); see('app')
ask(keys='Escape')
bar('bar-names', 'open'); see('names')
bar('bar-together', False); see('each'); bar('bar-together', True); bar('bar-names', 'never')
bar('bar-size', 'small'); see('small'); bar('bar-size', 'big'); see('big'); bar('bar-size', 'normal')
bar('bar-seconds', True); see('seconds'); bar('bar-seconds', False)
ask(keys='super+d'); see('desktop'); ask(keys='super+d'); see('desktop-back')
click(*EMPTY, 'right')
for _ in range(10): ask(keys='Down')
see('side-by-side-line'); ask(keys='Enter'); time.sleep(1); see('side-by-side')
bar('bar-edge', 'left'); click(34, 500, 'right'); ask(keys='Down'); ask(keys='Right'); see('left'); ask(keys='Escape'); ask(keys='Escape'); bar('bar-edge', 'bottom')
for bad in (('bar-size', 'huge'), ('bar-names', 3), ('bar-end', 'yes')): before = desk()['bar']; check('%s can\'t be %r' % bad, bar(*bad) == before)
bar('bar-meters', False); bar('bar-end', False); see('bare'); bar('bar-meters', True); bar('bar-end', True)
for p in more: p.terminate()
print('ALL RIGHT' if not wrong else 'WRONG: ' + ', '.join(wrong), flush=True)
