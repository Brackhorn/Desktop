"""Uses Task Manager the way a person does. First on this very machine: finding a program, ending it, its menu. Then every page with made-up answers from the
system's helpers (BRACKHORN_TASKS_TEST), as a machine for tests has no battery, graphics card or Wi-Fi."""
import json, os, re, socket, subprocess, sys, time

home, shots = os.environ['HOME'], sys.argv[2]
env = dict(os.environ, WAYLAND_DISPLAY=re.search(r'brackhorn-(.+)\.settings$', sys.argv[1])[1], XDG_RUNTIME_DIR=os.path.abspath(os.path.dirname(sys.argv[1])))
def ask(**what):
    s = socket.socket(socket.AF_UNIX); s.settimeout(5); s.connect(sys.argv[1]); s.sendall(json.dumps(what).encode() + b'\n')
    got = json.loads(s.makefile().readline()); s.close(); print(what, '->', str(got)[:160], flush=True); time.sleep(0.4); return got
def see(name): time.sleep(0.8); subprocess.run(['import', '-window', 'root', '-crop', '1280x800+0+0', '+repage', '%s/monitor-%s.png' % (shots, name)])
def there(): return [w for w in ask(windows=True)['windows'] if 'monitor' in w['app']]
wrong = []
def check(name, ok):
    print('ok   ' if ok else 'WRONG', name, flush=True)
    if not ok: wrong.append(name)
def click(a, b, button='left'): ask(point=[a / 1280, b / 800], click=button)
def begin(*args, **more): p = subprocess.Popen(['brackhorn-monitor', *args], env=dict(env, **more), stderr=open(shots + '/monitor.txt', 'a')); time.sleep(4); return p
def end(p): p.terminate(); p.wait(); time.sleep(0.7)

p = begin(); check('it opens', bool(there())); ask(keys='super+Up'); time.sleep(1); see('here')
nap = subprocess.Popen(['sleep', '300'], env=env); click(427, 78); time.sleep(1.5)     # (each process by itself: what a program started is ended with it)
ask(type=str(nap.pid)); time.sleep(1.5); see('found'); ask(keys='Down'); see('chosen')
ask(keys='Delete'); time.sleep(2.5); see('ended'); check('what was chosen has ended', nap.poll() is not None)
if nap.poll() is None: nap.kill()
stubborn = subprocess.Popen(['bash', '-c', "trap '' TERM; while :; do read -t 1 < /dev/zero || :; sleep 0.2; done"], env=env); time.sleep(1.5)
ask(keys='Escape'); ask(type=str(stubborn.pid)); time.sleep(1.5); ask(keys='Down'); ask(keys='Delete'); time.sleep(5); see('stuck'); check('one that will not is not killed by itself', stubborn.poll() is None)
x, y, w, h = there()[0]['rect']; ask(keys='Escape'); stubborn.kill(); ask(keys='Escape'); time.sleep(0.5); click(298, 78); time.sleep(0.5)
ask(keys='ctrl+Page_Down'); time.sleep(3); see('performance-here')
for i in range(4): ask(keys='ctrl+Page_Down')
time.sleep(2); see('details-here'); end(p)

t = home + '/tasks-test'; os.makedirs(t, exist_ok=True); G = 1073741824
disk = next((d for d in sorted(os.listdir('/sys/block')) if not re.match(r'loop|ram|zram|dm-|sr|md', d)), 'sda')
kids = lambda *k: [dict(pid=p, name=n, cpu=c, mem=int(m * G), disk=int(d * 1e6), gpu=g) for p, n, c, m, d, g in k]
answers = {
 'devices': {'gpus': [{'name': 'RTX 4060 Laptop', 'vendor': 'NVIDIA', 'busy': 61, 'vramUsed': int(5.1 * G), 'vramTotal': 8 * G, 'temp': 66, 'watts': 128}], 'battery': {'percent': 82, 'status': 'Discharging', 'watts': 7.9, 'fullWh': 43, 'designWh': 47, 'cycles': 212, 'hours': 4.17},
   'nets': [{'name': 'wlan0', 'kind': 'Wi-Fi', 'speed': 866, 'recv': 3400000, 'send': 400000}],
   'groups': [{'name': 'Red Road', 'pid': 51240, 'kind': 'game', 'tag': 'Game · Proton', 'cpu': 18, 'mem': int(6.2 * G), 'gpu': 54, 'vram': int(4.2 * G), 'uses': ['3D'], 'disk': 12000000, 'exe': '/home/robin/Games/Red Road/Red Road.exe', 'kids': kids((51240, 'Red Road.exe', 17, 6.0, 12, 54), (51198, 'Proton', 1, .2, 0, 0))},
     {'name': 'Command Center', 'pid': 320684, 'kind': 'app', 'tag': 'AI', 'cpu': 2, 'mem': int(1.2 * G), 'shared': 188743680, 'swap': 325058560, 'gpu': 1, 'vram': 90000000}, {'name': 'Web browser', 'pid': 383590, 'kind': 'app', 'cpu': 6, 'mem': int(2.1 * G), 'shared': 220200960, 'swap': 482344960, 'gpu': 4, 'vram': 398458880, 'uses': ['Video decode']},
     {'name': 'Files', 'pid': 60012, 'kind': 'app', 'cpu': .4, 'mem': 60817408, 'disk': 84000000}, {'name': 'Desktop', 'pid': 1806, 'kind': 'system', 'tag': 'Brackhorn', 'cpu': .6, 'mem': 188743680, 'gpu': 1.6, 'vram': 125829120, 'uses': ['3D']}, {'name': 'Tailscale', 'pid': 1180, 'kind': 'background', 'cpu': .1, 'mem': 44040192}]},
 'hw': {'gameCores': {'can': True, 'value': '4-7', 'threads': 8}, 'turbo': {'can': True, 'on': True}, 'maxPct': {'can': True, 'value': 100}, 'throttledToday': 0, 'onAC': False, 'tempLimit': 100, 'hibernate': 'works', 'cpuModel': 'Intel Core i7-13620H', 'home': {'type': 'btrfs', 'commit': '30', 'compress': 'on'}, 'c': {'free': 96e9, 'size': 238e9},
   'batteries': [{'name': 'BAT0', 'health': 91, 'fullWh': 43, 'designWh': 47, 'cycles': 212, 'limit': 80, 'canLimit': True, 'model': 'L22M4PC2'}], 'saved': {'power.plugged': 'performance', 'apps.cpu': {'Command Center': '50'}, 'updates.priority': 'low', 'disk.scrub': 'monthly', 'disk.warnPct': '90', 'disk.commit': '10', 'disk.compress': 'on', 'disk.snapshots': 'hourly', 'battery.warn': '10,5', 'battery.at5': 'hibernate', 'battery.saver': '20', 'battery.dim': 'on'}},
 'power': {'mode': {'active': 'balanced'}}, 'drives': {'drives': [{'name': disk, 'trim': True}], 'timer': {'on': True, 'last': 'Mon 2026-12-28 03:00:01 CST'}},
 'health': {'drives': {disk: {'ok': True, 'model': 'SK hynix BC711', 'lifeLeft': 97, 'written': 14.2e12, 'temp': 41, 'hours': 1412}}, 'scrub': {'last': 'Dec 1', 'ok': True}},
 'space': {'rows': [{'id': 'games', 'label': 'Games', 'bytes': 61e9}, {'id': 'restore', 'label': 'Pictures to go back to', 'bytes': 6e9}, {'id': 'temp', 'label': 'What is not needed any more', 'bytes': 3.1e9, 'clean': True}]}, 'rp': {'available': True, 'sizeState': 'ready', 'total': 6.4e9, 'count': 24, 'retention': 'Kept for a week.'},
 'busy': {'rows': [{'name': 'Steam', 'pid': 4410, 'read': 2.1e6, 'write': 18e6}, {'name': 'Web browser', 'pid': 383590, 'read': 1e5, 'write': 4e5}]}, 'net': {'name': 'Home-5G', 'metered': 'no', 'hotspot': 0},
 'netinfo': {'ping': 18, 'jitter': 3, 'today': 3.4e9, 'ips': ['192.168.1.42'], 'tailscale': '100.64.20.16', 'dns': {'choice': 'auto', 'servers': []}, 'powersave': False, 'wifi': {'ssid': 'Home-5G', 'standard': 'Wi-Fi 6', 'mbps': 866, 'bars': 4}},
 'netapps': {'apps': [{'name': 'Web browser', 'pid': 383590, 'down': 3.2e6, 'up': 2e5, 'today': 8.2e8, 'hosts': ['videos.example', 'mail.example', 'a'], 'allow': 'allow'}, {'name': 'Command Center', 'pid': 320684, 'down': 3e5, 'up': 1e5, 'today': 2.1e8, 'hosts': ['answers.example'], 'allow': 'limit:5'}, {'name': 'Red Road', 'pid': 51240, 'down': 9e4, 'up': 1e4, 'today': 0, 'hosts': [], 'allow': 'block'}]},
 'gpu': {'installed': True, 'lact': True, 'canFan': True, 'curve': '30:20,50:30,65:45,75:65,90:100', 'fanMode': 'curve', 'powerMin': 60, 'powerMax': 140, 'powerCap': 110, 'canUndervolt': True, 'undervolt': -60, 'profile': 'balanced', 'power': 128, 'fanPct': 46, 'fanRpm': 2140, 'fps': 118},
 'batt': {'rows': [{'name': 'Web browser', 'share': 31, 'watts': 2.4, 'tip': 'A video plays in the background'}, {'name': 'Screen', 'screen': True, 'share': 28, 'watts': 2.2, 'tip': 'As bright as 70%'}]}, 'board': {'slots': 2, 'used': 2, 'speed': 5600, 'type': 'DDR5'},
 'mem': {'settings': {'zram': {'on': True, 'gb': 12, 'algo': 'zstd'}, 'keep': {'mode': '50%'}, 'swappiness': 200, 'swapfile': {'everyday': True}, 'guard': {'level': 'gentle', 'never': ['desktop', 'game'], 'extra': ['obs'], 'checkpoint': []}}, 'limits': {'zramMaxGb': 16, 'swapfileMaxGb': 64}, 'algos': ['zstd', 'lz4', 'lzo-rle'], 'zram': {'active': True, 'ratio': 3},
   'swapfile': {'exists': True, 'gb': 32, 'hibernate': True}, 'watermarks': {'low': 2 * G}, 'memory': {'total': 31 * G}, 'recommended': {'zram': {'gb': 8}}, 'neverLabels': {'desktop': 'The desktop', 'steam': 'Steam', 'game': 'The game you play'}, 'hibernateChecked': time.time() - 90000, 'lastClosed': []},
 'startup': {'bootSeconds': 11, 'items': [dict(id='a:steam', name='Steam', publisher='Valve', on=True, canChange=True, impact='High', added=3.1, starts='at sign-in'), dict(id='a:cc', name='Command Center', publisher='Hearth', on=True, canChange=True, impact='Medium', added=1.8, starts='at sign-in, minimized'), dict(id='a:discord', name='Discord', publisher='Discord', on=False, canChange=True, impact='None', added=None, starts=''), dict(id='s:home', name='Home server', publisher='Hearth', on=True, canChange=False, impact='Low', added=.4, starts='at sign-in')]},
 'services': {'services': [dict(id='system:bluetooth.service', unit='bluetooth.service', desc='Bluetooth', status='Running', pid=880, starts='Automatic', startup='enabled', group='System', canChange=False), dict(id='system:cups.service', unit='cups.service', desc='', status='Stopped', pid=None, starts='When needed', startup='static', group='System', canChange=False), dict(id='system:smbd.service', unit='smbd.service', desc='', status='Running', pid=1330, starts='Automatic', startup='enabled', group='System', canChange=False), dict(id='user:backup.service', unit='backup.service', desc='Backs up what you make', status='Failed', pid=None, starts='Off', startup='disabled', group='Yours', canChange=True)]},
 'timers': {'timers': [dict(id='user:hearth-task-saves.timer', unit='hearth-task-saves.timer', scope='user', runs='hearth-task-saves.service', desc='Back up game saves', calendar='*-*-* 03:00:00', next=time.time() + 9000, last=time.time() - 70000, result='OK', canChange=True), dict(id='system:trim.timer', unit='trim.timer', scope='system', runs='trim.service', desc='Look after the drives', calendar='weekly', next=time.time() + 90000, last=time.time() - 300000, result='OK', canChange=False), dict(id='system:look.timer', unit='look.timer', scope='system', runs='look.service', desc='Look for updates', calendar='*-*-* 00/6:00:00', next=time.time() + 9000, last=time.time() - 7000, result='Failed', canChange=False)]},
 'users': {'users': [dict(name='robin', full='Robin', you=True, signedIn=True, cpu=12.5, mem=9.1 * G, procs=212), dict(name='sam', full='Sam', you=False, signedIn=False, cpu=0, mem=0, procs=0)]},
 'history': {'since': time.time() - 864000, 'apps': [dict(name='Red Road', cpu=52000, read=61e9, write=2.2e9, last=time.time() - 3000), dict(name='Web browser', cpu=21000, read=8e9, write=4e9, last=time.time() - 60)]}}
for k, v in answers.items(): json.dump(v, open('%s/%s.json' % (t, k), 'w'))
test = {'BRACKHORN_TASKS_TEST': t}
p = begin('--page', 'processes', **test); ask(keys='super+Up'); time.sleep(3); see('processes'); check('it reads made-up answers too', bool(there()))
ask(type='51240'); time.sleep(1); ask(keys='Down'); ask(keys='Right'); time.sleep(0.5); ask(keys='Menu'); see('menu'); ask(keys='Escape'); ask(keys='Escape'); end(p)
for name, args in [('cpu', ['cpu']), ('cpu-settings', ['cpu', 1]), ('memory', ['memory']), ('memory-settings', ['memory', 1]), ('disk', ['disk:' + disk]), ('disk-settings', ['disk:' + disk, 1]), ('wifi', ['net:wlan0']), ('wifi-settings', ['net:wlan0', 1]), ('gpu', ['gpu:0']), ('gpu-tuning', ['gpu:0', 1]), ('battery', ['battery']), ('battery-settings', ['battery', 1])]:
    p = begin('--page', 'performance:' + args[0], *(['--settings'] if len(args) > 1 else []), **test); ask(keys='super+Up'); time.sleep(3.5); see(name)
    if name in ('cpu-settings', 'memory', 'memory-settings', 'disk-settings', 'wifi-settings', 'gpu-tuning', 'battery-settings'): ask(keys='Page_Down'); see(name + '-below')
    check('%s stays open' % name, p.poll() is None); end(p)
p = begin('--page', 'startup', **test); ask(keys='super+Up'); time.sleep(2); see('startup'); x, y, w, h = there()[0]['rect']
for n in ('users', 'details', 'services', 'tasks', 'settings'): ask(keys='ctrl+Page_Down'); time.sleep(1.2); see(n)
ask(keys='ctrl+Page_Up'); time.sleep(0.5); click(x + 64 + 24 + 50, y + h - 31); see('new-task'); ask(type='Back up photos'); ask(keys='Tab'); ask(type='backup-photos'); see('new-task-filled'); ask(keys='Return'); time.sleep(1)
for i in range(5): ask(keys='ctrl+Page_Up')
time.sleep(1); see('history'); ask(keys='Escape'); time.sleep(1.2); check('it closes', p.poll() is not None or not there())
print('ALL RIGHT' if not wrong else 'WRONG: ' + ', '.join(wrong), flush=True)
