"""Uses a Windows program the way a person does: installs it from Files, opens it, has it mended, changes what it may use, and takes it off."""
import glob, json, os, re, socket, struct, subprocess, sys, time

home, shots, made, st = os.environ['HOME'], sys.argv[2], sys.argv[3], sys.argv[4]
env = dict(os.environ, WAYLAND_DISPLAY=re.search(r'brackhorn-(.+)\.settings$', sys.argv[1])[1], XDG_RUNTIME_DIR=os.path.abspath(os.path.dirname(sys.argv[1])), BRACKHORN_PARTS_FROM='http://127.0.0.1:8765')
data, config = os.environ.get('XDG_DATA_HOME') or home + '/.local/share', os.environ.get('XDG_CONFIG_HOME') or home + '/.config'
root = data + '/brackhorn/windows'
def ask(**what):
    s = socket.socket(socket.AF_UNIX); s.settimeout(5); s.connect(sys.argv[1]); s.sendall(json.dumps(what).encode() + b'\n')
    got = json.loads(s.makefile().readline()); s.close(); print(what, '->', str(got)[:160], flush=True); time.sleep(0.4); return got
def see(name): time.sleep(0.8); subprocess.run(['import', '-window', 'root', '-crop', '1280x800+0+0', '+repage', '%s/windows-%s.png' % (shots, name)])
def there(name='programs'): return [w for w in ask(windows=True)['windows'] if name in w['app']]
wrong = []
def check(name, ok, more=''):
    print('ok   ' if ok else 'WRONG', name, '' if ok else '· %s' % str(more)[:400], flush=True)
    if not ok: wrong.append(name)
def click(a, b, how='left'): ask(point=[a / 1280, b / 800], click=how)
def find(name, word): return [int(n) for n in subprocess.run(['python3', os.path.join(os.path.dirname(__file__), 'find-word.py'), '%s/windows-%s.png' % (shots, name), word], capture_output=True, text=True).stdout.split()]
def wait(what, most=20):
    for _ in range(most * 4):
        if what(): return True
        time.sleep(0.25)
    return False
def record(i='sketcher'):
    try: return json.load(open('%s/%s.json' % (root, i)))
    except OSError: return {}
def read(p):
    try: return open(p).read()
    except OSError: return ''
def run(*a): return subprocess.Popen(list(a), env=env, stderr=open(shots + '/windows-err.txt', 'a'))

def lnk(target, folder):     # (as "[MS-SHLLINK]" says one is made)
    t = target.encode('ascii') + b'\0'; drive = struct.pack('<4I', 17, 3, 7, 16) + b'\0'; base = 28 + len(drive)
    info = struct.pack('<7I', base + len(t) + 1, 28, 1, 28, base, 0, base + len(t)) + drive + t + b'\0'
    words = struct.pack('<H', len(folder)) + folder.encode('utf-16-le')
    return struct.pack('<I16sI', 76, bytes.fromhex('0114020000000000c000000000000046'), 2 | 16 | 128) + bytes(52) + info + words + bytes(4)
for n, t in (('Sketcher', 'Sketcher.exe'), ('Uninstall', 'unins000.exe')): open('%s/%s.lnk' % (st, n), 'wb').write(lnk('C:\\Program Files\\Sketcher\\' + t, 'C:\\Program Files\\Sketcher'))
open(st + '/machine.reg', 'w').write('Windows Registry Editor Version 5.00\n\n[HKEY_LOCAL_MACHINE\\Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\Sketcher]\n"DisplayName"="Sketcher"\n"DisplayVersion"="4.2"\n\n[HKEY_CLASSES_ROOT\\.skt]\n@="Sketcher.Drawing"\n\n[HKEY_CLASSES_ROOT\\Sketcher.Drawing\\shell\\open\\command]\n@="\\"C:\\\\Program Files\\\\Sketcher\\\\Sketcher.exe\\" \\"%1\\""\n')
subprocess.run(['cp', made + '/Sketcher.exe', st + '/Sketcher.exe'])
down = home + '/Downloads'; os.makedirs(down, exist_ok=True); os.makedirs(home + '/Desktop', exist_ok=True); os.makedirs(home + '/Pictures', exist_ok=True)
for f in glob.glob(down + '/*'): os.path.isfile(f) and os.remove(f)
subprocess.run(['cp', made + '/Sketcher Setup 4.2.exe', down]); os.makedirs(down + '/Trip photos', exist_ok=True); open(down + '/Brakes.pdf', 'w').write('x')
open(home + '/.secret', 'w').write('x'); open(home + '/.bashrc', 'w').write('mine\n'); open(home + '/Pictures/River.jpg', 'a').close()
server = subprocess.Popen(['python3', '-m', 'http.server', '8765', '--bind', '127.0.0.1', '--directory', made + '/served'], stderr=subprocess.DEVNULL)

files = run('brackhorn-files', down); time.sleep(4); see('files')
x, y, _, _ = there('files')[0]['rect']; third = (x + 481, y + 141)     # (the third thing in the folder: the installer, and later House.skt)
click(*third, 'right'); see('files-menu'); ask(keys='Escape'); click(*third); ask(keys='Return')
check('its window comes', wait(there)); time.sleep(3); see('install')
ask(keys='Return'); check('it is put in', wait(lambda: record().get('installed')), record()); time.sleep(1.5); see('installed')
r = record(); print(json.dumps(r, indent=1))
entry = data + '/applications/brackhorn-windows-sketcher.desktop'
check('it is in Start', 'Name=Sketcher\n' in read(entry) and 'Uninstall' not in read(entry), read(entry))
check('and on the desktop', os.access(home + '/Desktop/Sketcher.desktop', os.X_OK) and not glob.glob(home + '/Desktop/*.lnk'), os.listdir(home + '/Desktop'))
check('with its own icon', all(os.path.exists('%s/icons/hicolor/%dx%d/apps/brackhorn-windows-sketcher.png' % (data, n, n)) for n in (48, 256)))
check('only the program is in the list', [e['name'] for e in r['entries']] == ['Sketcher'], r['entries'])
check('it opens .skt files', r['opens'] == [{'kind': 'skt', 'on': True}], r['opens'])
check('it changed nothing of yours', read(home + '/.bashrc') == 'mine\n' and not os.path.exists('/etc/brackhorn-was-here'))
click(1210, 706); ran = '%s/sketcher/C/ran.txt' % root
check('Open on the notice opens it', wait(lambda: record().get('used') == 1), record()); print(read(ran))
check('it sees your files, not your secrets', 'sees your pictures' in read(ran) and 'SECRET' not in read(ran), read(ran))
check('what it made in your folder is there', wait(lambda: read(home + '/River house.skt') == 'a drawing\n'), os.listdir(home))
# A file of its own, from Files.
subprocess.run(['cp', home + '/River house.skt', down + '/House.skt']); time.sleep(2); see('files-skt')
click(*third); ask(keys='Return')
check('a double-click on its file opens it with that', wait(lambda: 'said: C:\\Users\\' in read(ran) and 'Downloads\\House.skt' in read(ran)), read(ran)); time.sleep(2)
files.terminate()
# What it may use.
s = run('brackhorn-settings', 'program=sketcher'); time.sleep(5); see('settings'); s.terminate()
r = record(); r.update(files='documents', internet=False); json.dump(r, open(root + '/sketcher.json', 'w'))
p = run('brackhorn-programs', '--run', 'sketcher'); p.wait(20); check('with less allowed it sees less', 'sees your pictures' not in read(ran) and 'has the internet' not in read(ran), read(ran))
# One that closes by itself, and is mended.
open('%s/sketcher/C/needs-a-part' % root, 'w').close(); p = run('brackhorn-programs', '--run', 'sketcher')
check('the window about it comes', wait(there)); time.sleep(2); see('closed'); ask(keys='Return'); time.sleep(0.3); see('fixing')
check('it is mended and opens again', wait(lambda: p.poll() is not None, 40) and os.path.exists(root + '/sketcher/C/Program Files/Sketcher/msvcp140.dll'), os.listdir(root + '/sketcher/C/Program Files/Sketcher'))
if p.poll() is None: see('not-fixed'); p.terminate()
check('that is counted', record().get('closed') == 1 and record().get('used') == 5, record())
# Again, where there's another way to open it and something to send the log with.
os.remove(root + '/sketcher/C/Program Files/Sketcher/msvcp140.dll')
p = subprocess.Popen(['brackhorn-programs', '--run', 'sketcher'], env=dict(env, PATH=st + '/more:' + env['PATH'])); wait(there); time.sleep(2); see('closed-all')
for _ in range(3): ask(keys='Tab')
ask(keys='Return'); time.sleep(1.5); see('sent'); log = read(st + '/more/sent.txt'); check('the log is sent, without who you are', 'msvcp140.dll' in log and home not in log, log)
ask(keys='Up'); ask(keys='Up'); ask(keys='Return'); check('the other way opens it', wait(lambda: p.poll() is not None) and record().get('way') == 'proton' and record().get('winapp') == 'sketcher', record()); p.poll() is None and p.terminate()
check('in the same room', os.path.exists(root + '/sketcher/Proton/Sketcher/hearth-app.json') and not os.path.exists(home + '/Games/Windows apps'), os.listdir(root + '/sketcher'))
# One that misses a few things: ours first, Proton when it stops, ours again once that's newer. Nobody is asked anything.
more = dict(env, PATH=st + '/more:' + env['PATH']); few = down + '/Few/Few.exe'; os.makedirs(down + '/Few', exist_ok=True); subprocess.run(['cp', made + '/Small 32.exe', few])
def go(*a):
    p = subprocess.Popen(['brackhorn-programs', *a], env=more, stderr=open(shots + '/windows-err.txt', 'a')); saw = []
    ok = wait(lambda: saw.extend(there()) or p.poll() is not None, 25); p.poll() is None and p.terminate(); return ok and not saw
quiet = go(few); i = next((f[:-5] for f in os.listdir(root) if f.endswith('.json') and record(f[:-5]).get('from') == few), 'none'); r = record(i); print(json.dumps(r, indent=1)); app = (glob.glob('%s/%s/Proton/*/' % (root, i)) + ['/none/'])[0]
check('one that misses a few things opens, and nobody is asked', quiet and read('%s/%s/C/ways.txt' % (root, i)) == 'ours\n' and read(app + 'ways.txt') == 'proton\n', os.listdir(root))
check('that is remembered, and counts as once', (r.get('way'), r.get('picked'), r.get('used'), r.get('closed')) == ('proton', False, 1, 0) and 'PaintDesktop' in r['tried']['missing'], r)
check('what it kept went along', read(app + 'found.txt') == 'drawn with ours\n' and b'N\0o\0r\0t\0h' in b''.join(open(f, 'rb').read() for f in glob.glob(app + 'prefix/imported.reg')), glob.glob(app + '**', recursive=True))
check('it stays with what works', go('--run', i) and record(i)['way'] == 'proton' and record(i)['used'] == 2 and read('%s/%s/C/ways.txt' % (root, i)) == 'ours\n', record(i))
open(st + '/brackhorn-exe', 'a').write('# newer\n')
check('with a newer one of ours it is tried again', go('--run', i) and (record(i)['way'], record(i)['used'], record(i)['closed']) == ('ours', 3, 0), record(i))
check('and finds what it kept with Proton', read('%s/%s/C/found.txt' % (root, i)) == 'drawn with Proton\n' and '"Zoom"="5"' in read('%s/%s/registry/user.reg' % (root, i)), read('%s/%s/registry/user.reg' % (root, i)))
# The same one with a guard beside it is never tried, whatever is missing.
os.makedirs(down + '/Few/EasyAntiCheat'); subprocess.run(['cp', few, down + '/Few/Other Few.exe']); n = len(os.listdir(root)); p = subprocess.Popen(['brackhorn-programs', down + '/Few/Other Few.exe'], env=more); check('one with a guard is never tried', wait(there) and len(os.listdir(root)) == n, os.listdir(root)); ask(keys='Escape'); wait(lambda: p.poll() is not None, 5); p.poll() is None and p.terminate()
# It asks first.
r = record(); r['way'] = 'ours'; open(root + '/sketcher/C/Program Files/Sketcher/msvcp140.dll', 'w').close(); r['files'] = 'ask'; json.dump(r, open(root + '/sketcher.json', 'w')); p = run('brackhorn-programs', '--run', 'sketcher'); check('it asks', wait(there)); see('asks'); ask(keys='Return'); p.wait(20); check('and gets nothing', 'sees your pictures' not in read(ran))
# One whose guard refuses, one that isn't what its name says, one that can't run yet, and an .msi.
os.makedirs(down + '/Red Arena/EasyAntiCheat', exist_ok=True); subprocess.run(['cp', made + '/Sketcher.exe', down + '/Red Arena/Red Arena.exe']); open(down + '/Broken.exe', 'w').write('hello'); subprocess.run(['cp', made + '/Sketcher Setup 4.2.exe', down + '/Needs More Setup.exe'])
for f, n in (('Red Arena/Red Arena.exe', 'guard'), ('Broken.exe', 'broken'), ('Needs More Setup.exe', 'not-yet')):
    p = run('brackhorn-programs', down + '/' + f); check('a window for ' + n, wait(there)); time.sleep(2); see(n); ask(keys='Escape'); check(n + ' closes', wait(lambda: p.poll() is not None, 5)); p.poll() is None and p.terminate()
p = run('brackhorn-programs', made + '/Plant Designer.msi'); wait(there); time.sleep(2); see('msi'); ask(keys='Escape'); wait(lambda: p.poll() is not None, 5)
# Only once.
before = sorted(os.listdir(root)); p = run('brackhorn-programs', '--once', down + '/Sketcher Setup 4.2.exe'); p.wait(30); check('run once, nothing is left', sorted(f for f in os.listdir(root) if 'once' in f or 'gone' in f) == [], os.listdir(root))
# Off again.
r = record(); r['files'] = 'all'; json.dump(r, open(root + '/sketcher.json', 'w'))
s = run('brackhorn-settings', 'apps'); time.sleep(5); see('settings-apps'); s.terminate(); time.sleep(1)
s = run('brackhorn-settings', 'program=sketcher'); time.sleep(5); see('settings-off'); at = find('settings-off', 'uninstall') or [0, 0]; click(*at); see('settings-sure'); ask(keys='Return'); time.sleep(2); see('settings-gone'); s.terminate()
left = [f for f in glob.glob(data + '/**/*sketcher*', recursive=True) + glob.glob(home + '/Desktop/Sketcher*') + glob.glob(root + '/sketcher*')]
check('nothing of it is left', not left, left); check('what was made with it is', read(home + '/River house.skt') != '' and os.path.exists(down + '/House.skt'))
server.terminate()
print('ALL RIGHT' if not wrong else 'WRONG: ' + ', '.join(wrong), flush=True)
