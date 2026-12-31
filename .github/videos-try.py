"""Uses Videos the way a person does: subtitles, speed, what plays next, going on from where it was, and the media keys' way in."""
import json, os, re, socket, subprocess, sys, time

home, shots = os.environ['HOME'], sys.argv[2]
env = dict(os.environ, WAYLAND_DISPLAY=re.search(r'brackhorn-(.+)\.settings$', sys.argv[1])[1], XDG_RUNTIME_DIR=os.path.abspath(os.path.dirname(sys.argv[1])))
def ask(**what):
    s = socket.socket(socket.AF_UNIX); s.settimeout(5); s.connect(sys.argv[1]); s.sendall(json.dumps(what).encode() + b'\n')
    got = json.loads(s.makefile().readline()); s.close(); print(what, '->', str(got)[:200], flush=True); time.sleep(0.3); return got
def see(name, wait=0.6): time.sleep(wait); subprocess.run(['import', '-window', 'root', '-crop', '1280x800+0+0', '+repage', '%s/videos-%s.png' % (shots, name)])
def there(): return [w for w in ask(windows=True)['windows'] if 'videos' in w['app']]
wrong = []
def check(name, ok):
    print('ok   ' if ok else 'WRONG', name, flush=True)
    if not ok: wrong.append(name)

d = home + '/Videos/Up north'; os.makedirs(d, exist_ok=True)
def make(name, source, long, *more): subprocess.run(['ffmpeg', '-v', 'error', '-y', '-f', 'lavfi', '-i', source + ':rate=30', '-f', 'lavfi', '-i', 'sine=220', *more, '-t', str(long), '-pix_fmt', 'yuv420p', '-c:v', 'libx264', '-preset', 'ultrafast', '%s/%s' % (d, name)], check=True)
open(d + '/en.srt', 'w').write("1\n00:00:00,000 --> 00:00:58,000\nWe'll be back before the snow comes.\n"); open(d + '/es.srt', 'w').write('1\n00:00:00,000 --> 00:00:58,000\nVolveremos antes de la nieve.\n')
make('Up north, part 1.mkv', 'gradients=s=1280x720:c0=orange:c1=purple', 60, '-i', d + '/en.srt', '-i', d + '/es.srt', '-map', '0:v', '-map', '1:a', '-map', '2:s', '-map', '3:s', '-metadata:s:s:0', 'language=eng', '-metadata:s:s:1', 'language=spa')
for f in ('en', 'es'): os.remove('%s/%s.srt' % (d, f))
make('Up north, part 2.mp4', 'testsrc2=s=1920x1080', 8); make('Up north, part 10.mp4', 'gradients=s=640x360:c0=navy:c1=teal', 90)
p = subprocess.Popen(['brackhorn-videos', d + '/Up north, part 1.mkv'], env=env, stderr=open(shots + '/videos.txt', 'a')); time.sleep(4)
ask(keys='super+Up'); time.sleep(1); ask(keys='c'); see('subtitles'); ask(keys='s'); see('subtitles-menu'); ask(keys='s'); ask(keys='q'); time.sleep(2); see('next')
def bus(prop=None, call=None):
    name = [l for l in subprocess.run(['busctl', '--user', '--no-legend', 'list'], env=env, capture_output=True, text=True).stdout.split() if l.startswith('org.mpris.MediaPlayer2.brackhorn_videos')]
    if not name: return ''
    at = [name[0], '/org/mpris/MediaPlayer2', 'org.mpris.MediaPlayer2.Player']
    r = subprocess.run(['busctl', '--user', *(['get-property', *at, prop] if prop else ['call', *at, *call])], env=env, capture_output=True, text=True); return r.stdout + r.stderr
a = bus('Position'); time.sleep(2); b = bus('Position'); print(a, b)
sec = lambda t: int(t.split()[-1]) / 1e6 if t.split() and t.split()[-1].lstrip('-').isdigit() else -1
check('it plays: %.1f to %.1f' % (sec(a), sec(b)), 1.4 < sec(b) - sec(a) < 3.5)
for _ in range(4): ask(keys='greater')
a = bus('Position'); time.sleep(2); b = bus('Position'); check('twice as fast: %.1f to %.1f' % (sec(a), sec(b)), 3.0 < sec(b) - sec(a) < 6.5)
bus(call=['SetPosition', 'ox', '/a', '30000000']); time.sleep(1); bus(call=['Pause']); time.sleep(0.5); check('the media keys\' way in stops it', 'Paused' in bus('PlaybackStatus'))
where = sec(bus('Position')); check('and it went where it was asked: %.1f' % where, 29 < where < 36); see('paused')
ask(keys='Escape'); time.sleep(1.5); check('it closes', not there())
kept = json.load(open(os.path.join(os.environ.get('XDG_STATE_HOME', home + '/.local/state'), 'brackhorn/videos.json'))); check('and remembers where it was', any(29 < v['at'] < 37 for v in kept['left'].values()) and kept['subtitles'])
p = subprocess.Popen(['brackhorn-videos', d + '/Up north, part 1.mkv'], env=env, stderr=open(shots + '/videos.txt', 'a')); time.sleep(3); see('goes-on')
now = sec(bus('Position')); check('it goes on from there: %.1f' % now, now > 29)
ask(keys='n'); time.sleep(3); check('the next one is part 2, not part 10', any('part 2' in w['title'] for w in there())); see('part-2')
time.sleep(8); check('and the one after it comes by itself', any('part 10' in w['title'] for w in there())); ask(keys='q'); time.sleep(1); see('list-after')
ask(keys='Escape'); time.sleep(1.5); check('it closes again', not there())
print('ALL RIGHT' if not wrong else 'WRONG: ' + ', '.join(wrong), flush=True)
