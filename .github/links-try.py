"""Uses the panels of the bar's small signs the way a person does, on a made-up laptop (python-dbusmock): says what's wrong, and pictures them."""
import glob, json, os, socket, subprocess, sys, time
import dbus, dbusmock

shots = os.path.abspath(sys.argv[1]); wrong = []
def check(name, ok, more=''):
    print('ok   ' if ok else 'WRONG', name, '' if ok else '· %s' % str(more)[:300], flush=True)
    if not ok: wrong.append(name)

# a system bus of its own, with the three services on it
d = subprocess.Popen(['dbus-daemon', '--session', '--nofork', '--print-address=1'], stdout=subprocess.PIPE, text=True)
os.environ['DBUS_SYSTEM_BUS_ADDRESS'] = d.stdout.readline().strip()
bus = dbus.bus.BusConnection(os.environ['DBUS_SYSTEM_BUS_ADDRESS'])
def mock(template, name, path, iface, params='{}'):
    p = subprocess.Popen([sys.executable, '-m', 'dbusmock', '--system', '--template', template, '-p', params], stdout=subprocess.DEVNULL)
    for _ in range(50):
        if bus.name_has_owner(name): break
        time.sleep(0.1)
    return p
procs = [mock('networkmanager', 'org.freedesktop.NetworkManager', '/', ''), mock('bluez5', 'org.bluez', '/', ''), mock('upower', 'org.freedesktop.UPower', '/', '')]
M = dbusmock.MOCK_IFACE
NM, NMP = 'org.freedesktop.NetworkManager', '/org/freedesktop/NetworkManager'
nm = dbus.Interface(bus.get_object(NM, NMP), M)
nm.AddMethod(NM, 'AddAndActivateConnection2', 'a{sa{sv}}ooa{sv}', 'ooa{sv}', 'ret = (dbus.ObjectPath("/"), dbus.ObjectPath("/"), dbus.Dictionary({}, signature="sv"))')   # (the made-up one only has the older way)
wlan = str(nm.AddWiFiDevice('wlan0', 'wlan0', dbus.UInt32(100)))
aps = {}
for n, (name, power, rsn) in enumerate([('Home', 88, 0x100), ('Shop', 61, 0x100), ('Truck', 48, 0x100), ('Guest', 33, 0)]):
    aps[name] = str(nm.AddAccessPoint(wlan, 'ap%d' % n, name, '00:23:F8:7E:12:B%d' % n, dbus.UInt32(2), dbus.UInt32(2425), dbus.UInt32(54), dbus.Byte(power), dbus.UInt32(rsn)))
dev = bus.get_object(NM, wlan)
def props(path, iface, **kw):
    """Sets them, also the ones the made-up network doesn't have yet."""
    it = dbus.Interface(bus.get_object(NM, path), M)
    has = dbus.Interface(bus.get_object(NM, path), dbus.PROPERTIES_IFACE).GetAll(iface)
    for k, v in kw.items(): it.UpdateProperties(iface, {k: v}) if k in has else it.AddProperty(iface, k, v)
props(wlan, NM + '.Device.Wireless', ActiveAccessPoint=dbus.ObjectPath(aps['Home']))
props(NMP, NM, Connectivity=dbus.UInt32(4))
props(aps['Guest'], NM + '.AccessPoint', Flags=dbus.UInt32(0))
bz = dbus.Interface(bus.get_object('org.bluez', '/org/bluez'), 'org.bluez.Mock')
bz.AddAdapter('hci0', 'laptop')
head = str(bz.AddDevice('hci0', '11:22:33:44:55:66', 'Headphones')); bz.AddDevice('hci0', '11:22:33:44:55:77', 'Mouse')
for a, k in (('66', 'audio-headphones'), ('77', 'input-mouse')): dbus.Interface(bus.get_object('org.bluez', '/org/bluez/hci0/dev_11_22_33_44_55_' + a), M).UpdateProperties('org.bluez.Device1', {'Icon': k})
bz.PairDevice('hci0', '11:22:33:44:55:66'); bz.PairDevice('hci0', '11:22:33:44:55:77'); bz.ConnectDevice('hci0', '11:22:33:44:55:66')
adapter = dbus.Interface(bus.get_object('org.bluez', '/org/bluez/hci0'), dbus.PROPERTIES_IFACE)
dbus.Interface(bus.get_object('org.bluez', '/org/bluez/hci0'), M).UpdateProperties('org.bluez.Adapter1', {'Powered': True})
up = dbus.Interface(bus.get_object('org.freedesktop.UPower', '/org/freedesktop/UPower'), M)
up.SetupDisplayDevice(2, 2, 82.0, 40.0, 50.0, 7.0, dbus.Int64(19200), dbus.Int64(0), True, 'battery', 1)
subprocess.Popen([sys.executable, '-m', 'dbusmock', '--system', 'org.freedesktop.UPower.PowerProfiles', '/org/freedesktop/UPower/PowerProfiles', 'org.freedesktop.UPower.PowerProfiles'])
time.sleep(1.5)
pp = bus.get_object('org.freedesktop.UPower.PowerProfiles', '/org/freedesktop/UPower/PowerProfiles')
dbus.Interface(pp, M).AddProperties('org.freedesktop.UPower.PowerProfiles', {'ActiveProfile': 'balanced', 'Profiles': dbus.Array([{'Profile': dbus.String(n, variant_level=1)} for n in ('power-saver', 'balanced', 'performance')], signature='a{sv}')})

env = dict(os.environ, BRACKHORN_TEST_NOTIFY='1', BRACKHORN_TEST_TRAY='1', BRACKHORN_TEST_BATTERY='82')
for old in glob.glob(os.environ['XDG_RUNTIME_DIR'] + '/brackhorn-*.settings'): os.remove(old)
desk = subprocess.Popen(['brackhorn', '--nested'], env=env, stdout=open(shots + '/links.txt', 'w'), stderr=subprocess.STDOUT); time.sleep(12)
line = glob.glob(os.environ['XDG_RUNTIME_DIR'] + '/brackhorn-*.settings')[0]
def ask(**what):
    s = socket.socket(socket.AF_UNIX); s.settimeout(5); s.connect(line); s.sendall(json.dumps(what).encode() + b'\n')
    got = json.loads(s.makefile().readline()); s.close(); time.sleep(0.5); return got
def see(name): time.sleep(0.8); subprocess.run(['import', '-window', 'root', '-crop', '1280x800+0+0', '+repage', '%s/links-%s.png' % (shots, name)])
def click(x, y): ask(point=[x / 1280, y / 800], click='left')
def get(path, iface, what, name=NM): return dbus.Interface(bus.get_object(name, path), dbus.PROPERTIES_IFACE).Get(iface, what)
WIFI, BLUE, BATT, BELL = (1122, 778), (1092, 778), (1042, 778), (1257, 778)

click(*WIFI); time.sleep(1.5); see('wifi')
# (the panel's low edge is 12 above the bar; 460 wide, its middle on the sign as far as the screen goes: 808 to 1268)
ask(type='unused'); check('nothing typed goes anywhere before a network is picked', desk.poll() is None)
click(*WIFI); time.sleep(0.5); see('closed')
click(*WIFI); time.sleep(1.5)
click(1268 - 48, 744 - 16 - 54 * 2 - 60 - 54 * 3 + 27)   # (looked at in the picture: the first network near)
see('wifi-asks')
ask(type='truckstop12'); see('wifi-typed'); ask(keys='Enter'); time.sleep(1.5); see('wifi-joined')
asked = [c for c in nm.GetCalls() if str(c[1]) == 'AddAndActivateConnection2']
check('a network with a password is joined', len(asked) == 1, asked)
if asked:
    how = asked[0][2][0]; check('with its name and the password that was typed', bytes(bytearray(how['802-11-wireless']['ssid'])) == b'Shop' and str(how['802-11-wireless-security']['psk']) == 'truckstop12', list(how))
ask(keys='Escape')

click(*BLUE); time.sleep(3); see('bluetooth')
ask(keys='Escape'); time.sleep(0.5)
click(*BATT); time.sleep(4.5); see('battery')
ask(keys='Escape')

subprocess.run(['notify-send', '-a', 'Store', 'Updates are ready', '3 apps. No restart needed.', '-i', 'software-update-available'], env=env)
subprocess.run(['notify-send', 'Download finished', 'Trip plan.pdf'], env=env); time.sleep(1); see('popped')
pressed = subprocess.Popen(['notify-send', '-A', 'update=Update', '-A', 'later=Later', '--wait', 'Brackhorn 1.0.1 is here', 'Used from the next restart.'], env=env, stdout=subprocess.PIPE, text=True)
time.sleep(8); click(*BELL); see('bell')
ask(keys='Escape')
s = socket.socket(socket.AF_UNIX); s.connect(line); s.sendall(b'{"set":"quiet","value":true}\n'); time.sleep(0.5); s.close()
subprocess.run(['notify-send', 'While it is quiet', 'This one only lands on the bell.'], env=env); time.sleep(0.7); see('quiet')
click(*BELL); see('bell-quiet'); ask(keys='Escape')

# What programs say about themselves, the little icons behind the arrow, and what comes up while the pointer rests on an app.
inside = dict(env, WAYLAND_DISPLAY=os.path.basename(line)[len('brackhorn-'):-len('.settings')])
apps = [subprocess.Popen([sys.executable, '.github/some-apps.py'], stdout=open(shots + '/some-apps.txt', 'w'), stderr=subprocess.STDOUT), subprocess.Popen([sys.executable, '.github/a-song.py', 'brackhorn-calculator'])]
apps += [subprocess.Popen([a], env=inside, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL) for a in ('brackhorn-files', 'brackhorn-files', 'brackhorn-notepad', 'brackhorn-calculator')]
time.sleep(6); ask(point=[0.5, 0.5]); see('badges')
def rest(x, y=778): ask(point=[x / 1280, y / 800])
rest(401); time.sleep(1.5); see('peek')
ask(point=[401 / 1280, 640 / 800]); see('peek-on-it')
ask(point=[0.5, 0.3]); time.sleep(0.8); see('peek-gone')
rest(545); time.sleep(2); see('peek-song'); ask(point=[0.5, 0.3]); time.sleep(0.8)
ask(point=[401 / 1280, 778 / 800], to=[545 / 1280, 778 / 800]); see('slid')
import tomllib
kept = os.path.join(os.environ.get('XDG_CONFIG_HOME') or os.path.expanduser('~/.config'), 'brackhorn', 'config.toml')
pins = tomllib.load(open(kept, 'rb')).get('taskbar') if os.path.exists(kept) else None
check('an icon that was slid stays there', pins and pins.index('brackhorn-files') > 0, pins)
click(1062, 778); see('arrow'); ask(keys='Escape')
for a in apps: a.terminate()
check('the desktop is still up', desk.poll() is None)
log = open(shots + '/links.txt').read(); check('and nothing fell over', 'panicked' not in log, log[-400:])
pressed.terminate(); desk.terminate()
for p in procs: p.terminate()
print('ALL RIGHT' if not wrong else 'WRONG: ' + ', '.join(wrong), flush=True)
