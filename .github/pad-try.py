"""The desktop with a controller that's made up (uinput), used the way a person does. Says what's wrong, and pictures it."""
import fcntl, json, os, re, socket, struct, subprocess, sys, time

line, shots = sys.argv[1:3]; wrong = []
def check(name, ok, more=''):
    print('ok   ' if ok else 'WRONG', name, '' if ok else '· %s' % str(more)[:300], flush=True)
    if not ok: wrong.append(name)
def ask(answer=True, **what):
    s = socket.socket(socket.AF_UNIX); s.settimeout(5); s.connect(line); s.sendall(json.dumps(what).encode() + b'\n')
    got = json.loads(s.makefile().readline()) if answer else time.sleep(0.4); s.close(); return got
def now(): return ask(pad=True)
def put(x, y): return ask(pad=[x, y])
def windows(): return ask(windows=True)['windows']
def front(): return next((w for w in windows() if w['front']), {'title': '', 'rect': [0, 0, 0, 0]})
def settings(): return ask(watch=True)['input']
def until(what, secs=8):
    t = time.time()
    while time.time() - t < secs:
        v = what()
        if v: return v
        time.sleep(0.1)
def says(name, word): return bool(subprocess.run([sys.executable, '.github/find-word.py', '%s/pad-%s.png' % (shots, name), word], capture_output=True, text=True).stdout.strip())
def see(name): time.sleep(0.7); subprocess.run(['import', '-window', 'root', '-crop', '1280x800+0+0', '+repage', '%s/pad-%s.png' % (shots, name)])

# ---- the controller
U = ord('U'); W = lambda n, size: 1 << 30 | size << 16 | U << 8 | n
KEYS = dict(A=0x130, B=0x131, X=0x133, Y=0x134, LB=0x136, RB=0x137, VIEW=0x13a, MENU=0x13b, GUIDE=0x13c, L3=0x13d, R3=0x13e)
LX, LY, LT, RX, RY, RT, HX, HY = 0, 1, 2, 3, 4, 5, 16, 17
def make(name=b'Handheld Daemon Controller', vendor=0x045E, product=0x028F):   # (a handheld's own, as its helper makes it up)
    u = os.open('/dev/uinput', os.O_RDWR | os.O_NONBLOCK)
    for e in (1, 3): fcntl.ioctl(u, W(100, 4), e)
    for k in KEYS.values(): fcntl.ioctl(u, W(101, 4), k)
    for c, lo, hi in ((LX, -32768, 32767), (LY, -32768, 32767), (LT, 0, 255), (RX, -32768, 32767), (RY, -32768, 32767), (RT, 0, 255), (HX, -1, 1), (HY, -1, 1)):
        fcntl.ioctl(u, W(103, 4), c); fcntl.ioctl(u, W(4, 28), struct.pack('Hxx6i', c, 0, lo, hi, 0, 0, 0))
    fcntl.ioctl(u, W(3, 92), struct.pack('4H80sI', 3, vendor, product, 0x110, name, 0)); fcntl.ioctl(u, U << 8 | 1)
    return u
def may(): subprocess.run('sudo chmod a+r /dev/input/event*', shell=True)   # (what udev does for who sits at the PC)
def unplug(u): fcntl.ioctl(u, U << 8 | 2); os.close(u)
def do(*all, pad=None): os.write(pad or u, b''.join(struct.pack('16xHHi', *e) for e in all) + struct.pack('16xHHi', 0, 0, 0))
def press(k, pad=None): do((1, KEYS[k], 1), pad=pad)
def lift(k, pad=None): do((1, KEYS[k], 0), pad=pad)
def tap(k, wait=0.5): press(k); time.sleep(0.05); lift(k); time.sleep(wait)
def hat(axis, to, wait=0.4): do((3, axis, to)); time.sleep(0.05); do((3, axis, 0)); time.sleep(wait)
def stick(x, y, secs, axes=(RX, RY)): do((3, axes[0], x), (3, axes[1], y)); time.sleep(secs); do((3, axes[0], 0), (3, axes[1], 0)); time.sleep(0.15)
def moved(secs=0.2, x=32767): a = put(640, 250)['pointer']; stick(x, 0, secs); b = now()['pointer']; return b[0] - a[0], b[1] - a[1]
FULL = 32767
HERE = dict(os.environ, WAYLAND_DISPLAY=re.search(r'brackhorn-(.+)\.settings$', line)[1], XDG_RUNTIME_DIR=os.path.abspath(os.path.dirname(line)))

# ---- a program that says what it gets
PROGRAM = '''
import sys, gi
gi.require_version("Gtk", "3.0")
from gi.repository import Gtk, Gdk, GLib
GLib.set_prgname(sys.argv[1]); say = lambda *a: print(*a, flush=True)
w = Gtk.Window(title=sys.argv[2]); w.set_default_size(560, 380); E = Gdk.EventMask; w.add_events(E.BUTTON_PRESS_MASK | E.BUTTON_RELEASE_MASK | E.SCROLL_MASK | E.SMOOTH_SCROLL_MASK | E.KEY_PRESS_MASK)
def scrolls(w, e):
    smooth, x, y = e.get_scroll_deltas(); y = y if smooth else {Gdk.ScrollDirection.UP: -1, Gdk.ScrollDirection.DOWN: 1}.get(e.direction, 0)
    if y: say("wheel", "down" if y > 0 else "up", round(y, 3))
w.connect("scroll-event", scrolls); w.connect("key-press-event", lambda w, e: say("key", Gdk.keyval_name(e.keyval)) or True)
b = Gtk.Button(label="Press here", halign=Gtk.Align.CENTER, valign=Gtk.Align.CENTER, can_focus=False); b.set_size_request(160, 70); b.connect("clicked", lambda b: say("pressed here")); w.add(b)
w.connect("destroy", lambda w: Gtk.main_quit()); w.show_all(); Gtk.main()
'''
open('/tmp/pad-program.py', 'w').write(PROGRAM)
class Program:
    def __init__(self, kind, title):
        self.title, self.file = title, '/tmp/pad-%s.txt' % title.replace(' ', '-')
        self.p = subprocess.Popen([sys.executable, '/tmp/pad-program.py', kind, title], stdout=open(self.file, 'w'), stderr=subprocess.STDOUT, env=dict(HERE, GDK_BACKEND='wayland', WAYLAND_DEBUG='client'))
        self.there = until(lambda: next((w for w in windows() if w['title'] == title), None), 20); time.sleep(1)
    def said(self):
        # (the clicks as they come over the wire: GTK tells a window about each of them twice)
        out = []
        for l in open(self.file).read().split('\n'):
            m = re.search(r'wl_pointer[#@]\d+\.button\(\d+, \d+, (\d+), (\d)\)', l)
            if m: out.append('%s %d' % ('button' if m[2] == '1' else 'up', {272: 1, 274: 2, 273: 3}[int(m[1])]))
            elif l and not l.lstrip().startswith('['): out.append(l)
        return out
    def fresh(self): self.seen = len(self.said())
    def new(self): time.sleep(0.3); return [l for l in self.said()[self.seen:]]
    def rect(self): return next(w['rect'] for w in windows() if w['title'] == self.title)
    def end(self): self.p.terminate(); self.p.wait(); until(lambda: all(w['title'] != self.title for w in windows())); time.sleep(0.6)

# Plugged in while it runs, and the rights come a moment later.
check('none is connected at first', not now()['here'] and settings()['pad'] is False, now())
u = make(); time.sleep(1); may()
check('one that is plugged in is found', until(lambda: now()['here']), now()); check('and Settings knows', settings()['pad'] is True)
steams = make(b'Microsoft X-Box 360 pad 0', 0x28DE, 0x11FF); time.sleep(0.5); may(); time.sleep(0.5)
a = put(640, 250)['pointer']; do((3, RX, FULL), pad=steams); time.sleep(0.3); check("the one Steam makes up isn't heard", now()['pointer'] == a and not now()['ticks'], now()); unplug(steams); time.sleep(0.5)
check('the real one is still there', now()['here'])

x, y = moved(0.25); check('the right stick moves the pointer', 240 < x < 620 and abs(y) < 2, (x, y))
half, _ = moved(0.25, FULL * 57 // 100); check('tilted half way it is slow', 20 < half < x / 2, (half, x))
check('resting a thumb on it does nothing', moved(0.25, 3500)[0] == 0)
check('at rest nothing runs', not now()['ticks'])
tap('R3'); slow, _ = moved(0.25); tap('R3'); check('R3 makes it slower', 60 < slow < x * 0.6, (slow, x))

p = Program('padtry', 'pad program'); check('the program is open', p.there, windows()); (print(open(p.file).read()), sys.exit('no program')) if not p.there else None; r = p.rect(); mid = (r[0] + r[2] / 2, r[1] + r[3] - 60)
put(*mid); tap('A'); p.fresh(); tap('A'); check('A clicks', p.new()[:2] == ['button 1', 'up 1'], p.new())
p.fresh(); tap('X'); tap('L3'); n = p.new(); check('X is the right button and L3 the middle one', [l for l in n if l != 'motion'] == ['button 3', 'up 3', 'button 2', 'up 2'], n)
p.fresh(); do((3, RT, 255)); time.sleep(0.1); do((3, RT, 0)); time.sleep(0.2); do((3, LT, 255)); time.sleep(0.1); do((3, LT, 0)); n = [l for l in p.new() if l != 'motion']; check('so do the triggers', n == ['button 1', 'up 1', 'button 3', 'up 3'], n)
p.fresh(); stick(0, FULL, 0.5, (LX, LY)); n = p.new(); check('the left stick scrolls down', 3 <= sum('down' in l for l in n) and not any('up' in l for l in n), n)
p.fresh(); stick(0, -FULL, 0.5, (LX, LY)); n = p.new(); check('and up', 3 <= sum('up' in l for l in n) and not any('down' in l for l in n), n)
p.fresh(); hat(HY, 1); hat(HX, -1); tap('A'); n = [l for l in p.new() if l != 'motion']; check('arrows, and then A is Enter', n == ['key Down', 'key Left', 'key Return'], n)
stick(0, -FULL // 2, 0.1); p.fresh(); tap('A'); tap('B'); n = [l for l in p.new() if l != 'motion']; check('after the stick A clicks again, and B is Esc', n == ['button 1', 'up 1', 'key Escape'], n)
a = now()['pointer']; press('A'); do((3, RX, FULL)); time.sleep(0.12); b = now()['pointer']; time.sleep(0.25); c = now()['pointer']; do((3, RX, 0)); lift('A'); check('a click stays where it went down, then it drags', a == b and c[0] > b[0] + 20, (a, b, c))
# A button in the window, reached with the stick alone.
def go(x, y):
    for _ in range(60):
        at = now()['pointer']; dx, dy = x - at[0], y - at[1]
        if abs(dx) < 9 and abs(dy) < 9: return True
        far = max(abs(dx), abs(dy)); k = 0.62 if far > 60 else 0.38
        stick(int(FULL * k * dx / far), int(FULL * k * dy / far), 0.09 if far > 60 else 0.05)
r = p.rect(); button = (r[0] + r[2] / 2, r[1] + r[3] / 2 + 14); put(60, 500); check('the stick gets to a button', go(*button), now()['pointer']); p.fresh(); tap('A'); n = p.new(); check('and presses it', 'pressed here' in n, n); see('button')

# The desktop's own things.
tap('MENU', 0.8); check('Menu opens Start', now()['start']); see('start'); tap('B', 0.8); check('B closes it', not now()['start'])
tap('VIEW', 0.9); check('View shows every window', now()['overview']); see('overview'); tap('B', 0.9); check('B goes back', not now()['overview'])
tap('GUIDE', 0.9); check('Guide opens the quick controls', now()['quick']); see('quick'); tap('B', 0.6); check('B closes them', not now()['quick'])
tap('Y', 0.9); check('Y brings the keyboard', now()['keyboard']); see('keyboard'); tap('Y', 0.9); check('and takes it away', not now()['keyboard'])
q = Program('padtry', 'second program'); check('the second one is in front', front()['title'] == 'second program', front())
tap('RB', 0.2); check('RB shows the switcher', now()['switcher']); see('switcher'); time.sleep(0.8); check('and a moment later the other window is in front', front()['title'] == 'pad program' and not now()['switcher'], front())
def view(f): press('VIEW'); time.sleep(0.05); f(); lift('VIEW'); time.sleep(0.8)
view(lambda: hat(HX, 1)); r = front()['rect']; check('View and right: the right half', r[0] > 500 and 560 < r[2] < 660, r); see('snapped')
view(lambda: hat(HX, -1)); r = front()['rect']; check('View and left: the left half', r[0] < 20 and 560 < r[2] < 660, r)
view(lambda: hat(HY, -1)); check('View and up: the whole screen', front().get('maximized'), front())
view(lambda: hat(HY, 1)); w = [w for w in windows() if w['title'] == 'pad program']; check('View and down: put away', w and w[0]['minimized'], w)
check('none of that was View alone', not now()['overview'])
check('the next one is in front', front()['title'] == 'second program', front()); view(lambda: tap('B')); check('View and B close it', until(lambda: all(w['title'] != 'second program' for w in windows()), 4), windows())
p.end()

# A game has the controller to itself.
g = Program('steam_app_70', 'a game'); check('the game is in front and has it', front()['title'] == 'a game' and now()['place'] == 'Theirs', (front(), now())); put(*mid); time.sleep(0.3); g.fresh(); a = now()['pointer']
stick(FULL, 0, 0.3); stick(0, FULL, 0.3, (LX, LY)); [tap(k, 0.1) for k in ('A', 'B', 'X', 'Y', 'LB', 'RB', 'MENU', 'VIEW', 'GUIDE', 'L3', 'R3')]; hat(HY, 1); time.sleep(0.8); v = now()
check('nothing of it reaches the game twice', g.new() == [] and v['pointer'] == a, (g.new(), v)); check('or the desktop', not (v['start'] or v['overview'] or v['quick'] or v['keyboard'] or v['switcher'] or v['ticks']), v)
press('GUIDE'); tap('R3', 0.1); lift('GUIDE'); time.sleep(0.3); stick(-FULL, 0, 0.15); b = now(); check('Guide and R3 take the pointer back', b['has_it'] and b['pointer'][0] < a[0] - 60 and not b['quick'], b)
put(*mid); g.fresh(); tap('A'); check('and it clicks', 'button 1' in g.new(), g.new()); see('game')
press('GUIDE'); tap('R3', 0.1); lift('GUIDE'); time.sleep(0.3); a = now()['pointer']; stick(-FULL, 0, 0.15); check('again gives it back', now()['pointer'] == a and not now()['has_it'] and not now()['quick'], now())
press('A'); g.end(); check('with the game gone it is ours again', now()['place'] == 'Desk', now()); lift('A'); time.sleep(0.2); check('the stick moves the pointer again', moved()[0] > 100)

# Settings: with one connected, switched off, faster, and with none.
app = subprocess.Popen(['brackhorn-settings', 'input'], env=HERE, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
s = until(lambda: next((w for w in windows() if 'settings' in w['app']), None), 15); time.sleep(2); ask(keys='super+Up'); time.sleep(1.2); see('settings')
put(640, 500); stick(0, FULL, 0.8, (LX, LY)); see('settings-down'); check('the page has it', says('settings-down', 'controller') or says('settings', 'controller'))
before, _ = moved(0.15); ask(False, set='controller-speed', value=2.0); fast, _ = moved(0.15); check('twice the speed is twice as far', fast > before * 1.5 and settings()['controller_speed'] == 2.0, (before, fast)); ask(False, set='controller-speed', value=1.0)
ask(False, set='controller', value=False); a = put(640, 300)['pointer']; stick(FULL, 0, 0.2); tap('MENU'); check('switched off it does nothing', now()['pointer'] == a and not now()['start'] and settings()['controller'] is False, now()); ask(False, set='controller', value=True)
kept = open(os.path.join(os.environ.get('XDG_CONFIG_HOME') or os.path.expanduser('~/.config'), 'brackhorn/config.toml')).read(); check('the switch is remembered', 'controller = true' in kept and 'controller_speed = 1.0' in kept, kept[-300:])
# Unplugged while the stick is tilted and a button is down: everything is let go.
put(300, 300); do((3, RX, FULL)); press('B'); time.sleep(0.3); unplug(u); time.sleep(0.5); a = now(); time.sleep(0.3); check('unplugged it lets go of everything', not a['here'] and not a['ticks'] and now()['pointer'] == a['pointer'], a); check('and Settings says so', settings()['pad'] is False); put(640, 300); see('settings-none'); check('and the page says why it is gray', says('settings-none', 'connected.') or says('settings-none', 'connected')); app.terminate(); app.wait()

# Locked: the pointer and the keyboard, and nothing else.
u = make(); time.sleep(0.5); may(); check('plugged in again', until(lambda: now()['here'])); time.sleep(0.3); print('lock:', ask(keys='super+l')); time.sleep(1)
if not now()['locked']: subprocess.run('xdotool windowfocus $(xdotool search --onlyvisible --name . | tail -1); sleep 0.5; xdotool key super+l', shell=True); time.sleep(1.5)
if now()['locked']:
    check('locked, the stick moves the pointer', moved()[0] > 100); tap('MENU'); tap('VIEW'); tap('GUIDE'); tap('RB', 1.1); v = now(); check('and nothing else opens', not (v['start'] or v['overview'] or v['quick'] or v['switcher']), v); tap('Y', 0.8); check('but the keyboard does', now()['keyboard']); see('locked')
else: print("(this PC can't lock its screen: that part isn't tried here)", flush=True)
unplug(u)
print('ALL RIGHT' if not wrong else 'WRONG: ' + ', '.join(wrong), flush=True)
