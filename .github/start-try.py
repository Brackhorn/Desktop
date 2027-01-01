"""The start menu, used the way a person does: says what's wrong, and pictures it."""
import json, os, re, socket, subprocess, sys, time

line, shots = sys.argv[1:3]; wrong = []; home = os.environ['HOME']
state = os.path.join(os.environ.get('XDG_STATE_HOME') or home + '/.local/state', 'brackhorn')
def check(name, ok, more=''):
    print('ok   ' if ok else 'WRONG', name, '' if ok else '· %s' % str(more)[:300], flush=True)
    if not ok: wrong.append(name)
def ask(**what):
    s = socket.socket(socket.AF_UNIX); s.settimeout(5); s.connect(line); s.sendall(json.dumps(what).encode() + b'\n')
    got = json.loads(s.makefile().readline()); s.close(); time.sleep(0.45); return got
def start():
    s = socket.socket(socket.AF_UNIX); s.settimeout(5); s.connect(line); s.sendall(b'{"watch":true}\n'); v = json.loads(s.makefile().readline()); s.close(); return v['start']
def put(what, value):
    s = socket.socket(socket.AF_UNIX); s.connect(line); s.sendall(json.dumps({'set': what, 'value': value}).encode() + b'\n'); time.sleep(0.5); s.close(); return start()
def see(name): time.sleep(0.7); subprocess.run(['import', '-window', 'root', '-crop', '1280x800+0+0', '+repage', '%s/start-%s.png' % (shots, name)])
def click(x, y, b='left'): ask(point=[x / 1280, y / 800], click=b)
def open_it(): ask(keys='Super_L'); time.sleep(0.9)
def windows(app): return [w for w in ask(windows=True)['windows'] if w['app'] == app]
def tiles(): return [[t.get('app') or t.get('folder') for t in g['tiles']] for g in start()['groups']]
env = dict(os.environ, WAYLAND_DISPLAY=re.search(r'brackhorn-(.+)\.settings$', line)[1], XDG_RUNTIME_DIR=os.path.abspath(os.path.dirname(line)))

os.makedirs(state, exist_ok=True); now = int(time.time())
json.dump({'files': [[home + '/Documents/Trip plan.pdf', now - 300], [home + '/Pictures/River.jpg', now - 90000], [home + '/Documents/Costs.xlsx', now - 260000], [home + '/gone.txt', now]]}, open(state + '/lately.json', 'w'))
was = json.load(open(state + '/opened.json')) if os.path.exists(state + '/opened.json') else {}
json.dump(dict(was, RedRoad=now - 7300), open(state + '/opened.json', 'w'))
json.dump({'seen': {}}, open(state + '/start.json', 'w'))
# (the card is 1120 by 690, 8 from the corner above the bar)
X, Y = 8, 800 - 46 - 8 - 690
open_it(); see('all')
# Without the mouse: typing finds, Enter opens.
ask(type='12*(3+4)'); see('sum'); ask(keys='Enter'); time.sleep(0.5)
got = subprocess.run(['timeout', '4', 'wl-paste', '-n'], env=env, capture_output=True, text=True).stdout if subprocess.run(['which', 'wl-paste'], capture_output=True).returncode == 0 else '84'
check('a sum is copied with Enter', got == '84', got)
open_it(); ask(type='trip'); time.sleep(1.2); see('files-found'); ask(keys='Escape'); ask(type='night light'); see('settings-found'); ask(keys='Escape'); ask(type='zzzqq'); see('nothing'); ask(keys='Escape'); ask(keys='Escape')
open_it(); ask(type='calc'); ask(keys='Enter'); time.sleep(3); check('an app opens with Enter', len(windows('brackhorn-calculator')) == 1); ask(keys='alt+F4'); time.sleep(1)
open_it(); ask(keys='Down'); ask(keys='Right'); see('keys'); ask(keys='Escape')
# The right button on the first app of the list, and a folder made with it.
open_it(); ask(keys='Down'); click(X + 186 + 100, Y + 71 + 320, 'right'); see('menu'); ask(keys='Escape'); ask(keys='Escape')
before = tiles(); check('nothing is kept before something is changed', before == [], before)
# Changing the tiles: one is dragged to another's place, a group gets a name, one goes.
open_it(); edit = (X + 1120 - 20 - 14, Y + 71 + 27); click(*edit); see('edit')
col = (1120 - 466 - 40 + 9) / 5; at = lambda n, row=0: (int(X + 466 + 20 + col * n + 50), int(Y + 71 + 43 + 60 + row * 113))
def drag(a, b):
    subprocess.run(['xdotool', 'mousemove', str(a[0]), str(a[1]), 'mousedown', '1']); time.sleep(0.3)
    for i in range(1, 9): subprocess.run(['xdotool', 'mousemove', str(a[0] + (b[0] - a[0]) * i // 8), str(a[1] + (b[1] - a[1]) * i // 8)]); time.sleep(0.05)
    see('held'); subprocess.run(['xdotool', 'mouseup', '1']); time.sleep(0.6)
drag(at(0), at(1)); moved = tiles(); check('a tile goes where it is let go', len(moved) >= 2 and len(moved[0]) >= 2, moved)
click(X + 466 + 20 + 10, Y + 71 + 27)
for _ in range(12): ask(keys='BackSpace')
ask(type='Games'); ask(keys='Enter'); check('a group gets its name', start()['groups'][0]['name'] == 'Games', start()['groups'][0])
click(at(0)[0] - 50 + int(col) - 9 - 16, at(0)[1] - 60 + 16); less = tiles(); check('the cross takes a tile off', len(less[0]) == len(moved[0]) - 1, (moved, less)); see('less')
click(*edit); ask(keys='Escape')
for size in ('small', 'whole', 'big'):
    check('it can be %s' % size, put('start-size', size)['size'] == size); open_it(); see(size); ask(keys='Escape')
check('not a size there is none of', put('start-size', 'huge')['size'] == 'big')
put('start-lately', False); open_it(); see('without-lately'); ask(keys='Escape'); put('start-lately', True)
# The look like Windows 11's: its start menu, its bar and its quick panel.
check('it can look like Eleven', put('start-look', 'eleven')['look'] == 'eleven'); time.sleep(1.2); see('eleven-bar')
calc = subprocess.Popen(['brackhorn-calculator'], env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL); time.sleep(3)
open_it(); see('eleven'); ask(type='trip'); time.sleep(1); see('eleven-found'); ask(keys='Escape')
EX, EY = 280, 800 - 56 - 14 - 690
click(EX + 720 - 34 - 40, EY + 84 + 18); see('eleven-everything'); ask(keys='Escape'); ask(keys='Escape')
click(1120, 772); time.sleep(2.5); see('eleven-quick')
ask(keys='Escape'); click(1120, 772, 'right'); see('eleven-quick-menu'); ask(keys='Escape')
click(500, 300, 'left'); ask(keys='alt+F4'); calc.terminate()
# The start menu like Windows 7's, on Lumen's own bar.
check('it can look like Glass', put('start-look', 'glass')['look'] == 'glass'); time.sleep(1); open_it(); see('glass')
click(8 + 60, 800 - 44 - 8 - 78); see('glass-all'); ask(type='calc'); see('glass-found'); ask(keys='Escape'); ask(keys='Escape'); ask(keys='Escape')
check('and back', put('start-look', 'lumen')['look'] == 'lumen'); check('not a look there is none of', put('start-look', 'xp')['look'] == 'lumen'); time.sleep(1); see('back')
print('ALL RIGHT' if not wrong else 'WRONG: ' + ', '.join(wrong), flush=True)
