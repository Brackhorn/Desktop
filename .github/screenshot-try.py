"""Uses Screenshot the way a person does: a part, marks on it, the words in it, saving, a long page, and leaving with something drawn."""
import glob, json, os, re, socket, subprocess, sys, time

home, shots = os.environ['HOME'], sys.argv[2]
env = dict(os.environ, WAYLAND_DISPLAY=re.search(r'brackhorn-(.+)\.settings$', sys.argv[1])[1], XDG_RUNTIME_DIR=os.path.abspath(os.path.dirname(sys.argv[1])))
def ask(**what):
    s = socket.socket(socket.AF_UNIX); s.settimeout(5); s.connect(sys.argv[1]); s.sendall(json.dumps(what).encode() + b'\n')
    got = json.loads(s.makefile().readline()); s.close(); print(what, '->', str(got)[:160], flush=True); time.sleep(0.4); return got
def see(name): time.sleep(0.8); subprocess.run(['import', '-window', 'root', '-crop', '1280x800+0+0', '+repage', '%s/screenshot-%s.png' % (shots, name)])
def there(name='screenshot'): return [w for w in ask(windows=True)['windows'] if name in w['app']]
def x(*a): subprocess.run(['xdotool', *map(str, a)]); time.sleep(0.12)
def drag(*way):
    x('mousemove', *way[0]); x('mousedown', 1)
    for a, b in zip(way, way[1:]):
        for i in range(1, 9): x('mousemove', round(a[0] + (b[0] - a[0]) * i / 8), round(a[1] + (b[1] - a[1]) * i / 8))
    x('mouseup', 1); time.sleep(0.4)
wrong = []
def check(name, ok):
    print('ok   ' if ok else 'WRONG', name, flush=True)
    if not ok: wrong.append(name)
def size(path): return [int(n) for n in subprocess.run(['identify', '-format', '%w %h', path], capture_output=True, text=True).stdout.split()]
def click(a, b): ask(point=[a / 1280, b / 800], click='left')
def find(name, word): return [int(n) for n in subprocess.run(['python3', os.path.join(os.path.dirname(__file__), 'find-word.py'), '%s/screenshot-%s.png' % (shots, name), word], capture_output=True, text=True).stdout.split()]
def mode(across):    # (what it takes a picture of, by how far from the window's left it's written)
    x0, y0, w0, h0 = there()[0]['rect']; click(x0 + across, y0 + h0 - 186)
pictures = lambda: sorted(glob.glob(home + '/Pictures/Screenshots/Picture of*.png'), key=os.path.getmtime)

for f in pictures(): os.remove(f)
page = home + '/order.txt'
open(page, 'w').write('Order 20418\nTwo floor mats for a 2020 truck, crew cab.\nThey come on Tuesday, January 5.\n\nCard used 5555 4444 3333\nQuestions? Call before Friday at 5 PM.\n' + ''.join('Line %d of the long page, number %d\n' % (i, i * i * 7919 % 100003) for i in range(7, 121)))
subprocess.Popen(['brackhorn-notepad', page], env=env, stderr=subprocess.DEVNULL); time.sleep(4); ask(keys='super+Up'); time.sleep(1)
subprocess.Popen(['brackhorn-screenshot'], env=env, stderr=open(shots + '/screenshot.txt', 'a')); time.sleep(3); see('empty')
mode(52); ask(keys='Return'); time.sleep(1.5); check('it is out of the way', not there()); drag((8, 95), (748, 420)); see('choosing'); ask(keys='Return'); time.sleep(3); see('taken')
got = pictures(); check('a part is taken: %s' % [size(p) for p in got], len(got) == 1 and abs(size(got[0])[0] - 740) < 4 and abs(size(got[0])[1] - 325) < 4)
check('its name is in the title', there() and re.search(r'^Picture of a part, \d+:\d\d [AP]M$', there()[0]['title']))
ask(keys='ctrl+shift+c')
for i in range(20):     # (reading takes a while on a slow machine)
    time.sleep(1); text = subprocess.run(['wl-paste', '-n'], env=env, capture_output=True, text=True, timeout=10).stdout
    if text: break
see('words'); check('the words: %r' % text[:160], 'Order 20418' in text and 'January' in text)
wx, wy, ww, wh = there()[0]['rect']; at = [410, 218]     # (where Tuesday is)
ask(keys='4'); drag((at[0] - 130, at[1] - 11), (at[0] + 120, at[1] + 11))
ask(keys='3'); drag((at[0] + 330, at[1] + 90), (at[0] + 270, at[1] + 30), (at[0] + 130, at[1] + 2))
ask(keys='5'); click(at[0] + 250, at[1] + 110); ask(type='Be home'); see('typing'); ask(keys='Return')
ask(keys='6'); drag((at[0] - 145, at[1] + 34), (at[0] + 120, at[1] + 57))
ask(keys='7'); click(at[0] + 200, at[1] + 60); click(at[0] + 230, at[1] + 60); ask(keys='2'); drag((at[0] - 100, at[1] + 130), (at[0] - 60, at[1] + 120), (at[0] - 20, at[1] + 135)); see('marked')
before = open(got[0], 'rb').read() if got else b''
ask(keys='Escape'); time.sleep(0.6); see('asks'); check('it asks first', bool(there())); ask(keys='Escape'); ask(keys='ctrl+z'); ask(keys='ctrl+s'); time.sleep(2.5); see('saved')
check('what is drawn is saved', got and open(got[0], 'rb').read() != before)
card = subprocess.run(['tesseract', got[0], '-'], capture_output=True, text=True).stdout if got else ''; check('the card is not to be read: %r' % card[:200], got and '4444' not in card)
ask(keys='1'); drag((at[0] - 125, at[1] - 50), (at[0] + 150, at[1] + 60)); see('cut'); ask(keys='ctrl+s'); time.sleep(2); check('cut: %s' % (got and size(got[0])), got and size(got[0])[0] < 500)
ask(keys='ctrl+c'); time.sleep(1.5); kinds = subprocess.run(['wl-paste', '-l'], env=env, capture_output=True, text=True).stdout; check('copied: %r' % kinds, 'image/png' in kinds)
mode(294); time.sleep(0.5); see('long-asked'); ask(keys='Return'); time.sleep(1.5); drag((8, 130), (900, 700)); ask(keys='Return')
for i in range(40):
    time.sleep(1)
    if len(pictures()) > 1 and there(): break
time.sleep(2.5); see('long'); got = pictures(); check('a long page: %s' % [size(p) for p in got], len(got) == 2 and size(got[-1])[1] > 1500)
text = subprocess.run(['tesseract', got[-1], '-', '--psm', '6'], capture_output=True, text=True).stdout; lines = [int(n) for n in re.findall(r'Line (\d+) of', text)]
check('every line is there once: %s' % lines, 112 <= len(lines) <= 114 and sum(n in (7 + i, 8 + i) for i, n in enumerate(lines)) > 95)     # (a few digits are misread; a missing or doubled piece would shift all after it)
subprocess.run(['cp', got[-1], shots + '/screenshot-the-long-page.png'])
mode(207); ask(keys='Return'); time.sleep(4); check('the screen: %s' % size(pictures()[-1]), size(pictures()[-1])[0] >= 1280 and len(pictures()) == 3); see('screen')
ask(keys='Escape'); time.sleep(1.5); check('it closes', not there())
print('ALL RIGHT' if not wrong else 'WRONG: ' + ', '.join(wrong), flush=True)
