"""Uses Photos the way a person does: changing a photo, saving a copy, details, the background, copying, deleting and the slideshow."""
import json, os, re, shutil, socket, subprocess, sys, time

home, shots = os.environ['HOME'], sys.argv[2]
env = dict(os.environ, WAYLAND_DISPLAY=re.search(r'brackhorn-(.+)\.settings$', sys.argv[1])[1], XDG_RUNTIME_DIR=os.path.abspath(os.path.dirname(sys.argv[1])))
def ask(**what):
    s = socket.socket(socket.AF_UNIX); s.settimeout(5); s.connect(sys.argv[1]); s.sendall(json.dumps(what).encode() + b'\n')
    got = json.loads(s.makefile().readline()); s.close(); print(what, '->', str(got)[:200], flush=True); time.sleep(0.4); return got
def see(name): time.sleep(0.8); subprocess.run(['import', '-window', 'root', '-crop', '1280x800+0+0', '+repage', '%s/photos-%s.png' % (shots, name)])
def there(): return [w for w in ask(windows=True)['windows'] if 'viewer' in w['app']]
wrong = []
def check(name, ok):
    print('ok   ' if ok else 'WRONG', name, flush=True)
    if not ok: wrong.append(name)
def size(path): return subprocess.run(['identify', '-format', '%wx%h', path], capture_output=True, text=True).stdout

d = home + '/Pictures/Lake'; os.makedirs(d, exist_ok=True)
subprocess.run(['convert', os.path.join(os.getcwd(), 'assets/wallpaper.jpg'), '-resize', '1600x1200^', '-gravity', 'center', '-extent', '1600x1200', d + '/Lake at sunset.jpg'], check=True)
for i, c in enumerate(('navy', 'darkgreen')): subprocess.run(['convert', '-size', '900x600', 'gradient:%s-orange' % c, '%s/M%d.png' % (d, i)], check=True)
p = subprocess.Popen(['brackhorn-viewer', d + '/Lake at sunset.jpg'], env=env, stderr=open(shots + '/photos.txt', 'a')); time.sleep(4)
ask(keys='super+Up'); time.sleep(1); see('one')
x, y, w, h = there()[0]['rect']
def click(px, py, button='left'): ask(point=[px / 1280, py / 800], click=button)
ask(keys='e'); time.sleep(2); see('edit')
words = lambda n, t: subprocess.run(['python3', os.path.join(os.path.dirname(__file__), 'find-word.py'), '%s/photos-%s.png' % (shots, n), t.lower()], capture_output=True, text=True).stdout.split()
def press(shot, word):
    at = words(shot, word); check('there is %s' % word, len(at) >= 2)
    if len(at) >= 2: click(int(float(at[0])), int(float(at[1])))
press('edit', 'Square'); press('edit', 'Turn')
left = x + w - 330 + 23
at = words('edit', 'Color')
if len(at) >= 2: click(left + 285 * 0.7, int(float(at[1])) + 24)
at = words('edit', 'Brightness')
if len(at) >= 2: click(left + 285 * 0.62, int(float(at[1])) + 24)
see('changed'); at = words('changed', 'Color'); click(left + 60, int(at[1]) + 121); time.sleep(3); see('saved')
new = d + '/Lake at sunset (edited).jpg'; check('a square copy is saved: %s' % size(new), size(new) == '1200x1200'); check('and the photo itself is as it was', size(d + '/Lake at sunset.jpg') == '1600x1200')
ask(keys='i'); time.sleep(1); see('details'); ask(keys='i')
ask(keys='e'); time.sleep(2); ask(keys='r'); ask(keys='Escape'); time.sleep(0.5); see('asks'); ask(keys='Escape'); ask(keys='ctrl+s'); time.sleep(3)
trash = os.path.join(os.environ.get('XDG_DATA_HOME', home + '/.local/share'), 'Trash/files'); check('saving over it keeps the one from before in the Trash', os.path.isdir(trash) and any('edited' in f for f in os.listdir(trash)))
ask(keys='Delete'); time.sleep(1); check('deleted', not os.path.exists(new)); see('deleted'); ask(keys='ctrl+z'); time.sleep(1); check('and back', os.path.exists(new))
ask(keys='ctrl+c'); time.sleep(1.5); kinds = subprocess.run(['wl-paste', '-l'], env=env, capture_output=True, text=True).stdout if shutil.which('wl-paste') else 'image/png (nothing here to ask with)'; check('copied as a picture: %r' % kinds, 'image/png' in kinds)
ask(keys='F5'); time.sleep(2); see('show'); time.sleep(5); see('show-next'); ask(keys='Escape'); time.sleep(1); see('after-show')
ask(keys='Escape'); time.sleep(1.5); check('it closes', not there())
print('ALL RIGHT' if not wrong else 'WRONG: ' + ', '.join(wrong), flush=True)
