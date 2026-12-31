"""Uses Recorder the way a person does: a window with a pause, a part, the screen, a voice memo, and the last while."""
import glob, json, os, re, socket, subprocess, sys, time

home, shots = os.environ['HOME'], sys.argv[2]
env = dict(os.environ, WAYLAND_DISPLAY=re.search(r'brackhorn-(.+)\.settings$', sys.argv[1])[1], XDG_RUNTIME_DIR=os.path.abspath(os.path.dirname(sys.argv[1])))
def ask(**what):
    s = socket.socket(socket.AF_UNIX); s.settimeout(5); s.connect(sys.argv[1]); s.sendall(json.dumps(what).encode() + b'\n')
    got = json.loads(s.makefile().readline()); s.close(); print(what, '->', str(got)[:160], flush=True); time.sleep(0.4); return got
def see(name): time.sleep(0.8); subprocess.run(['import', '-window', 'root', '-crop', '1280x800+0+0', '+repage', '%s/recorder-%s.png' % (shots, name)])
def there(name='recorder'): return [w for w in ask(windows=True)['windows'] if name in w['app']]
wrong = []
def check(name, ok):
    print('ok   ' if ok else 'WRONG', name, flush=True)
    if not ok: wrong.append(name)
def click(a, b): ask(point=[a / 1280, b / 800], click='left')
def find(name, word): return [int(n) for n in subprocess.run(['python3', os.path.join(os.path.dirname(__file__), 'find-word.py'), '%s/recorder-%s.png' % (shots, name), word], capture_output=True, text=True).stdout.split()]
def press(name, word):
    at = find(name, word); check('there is "%s"' % word, bool(at))
    if at: click(*at)
def facts(path):
    d = json.loads(subprocess.run(['ffprobe', '-v', 'error', '-show_entries', 'stream=codec_type,codec_name,width,height,r_frame_rate:stream_tags=title,handler_name:format=duration', '-of', 'json', path], capture_output=True, text=True).stdout or '{}')
    v = [s for s in d.get('streams', []) if s['codec_type'] == 'video']; a = [s for s in d.get('streams', []) if s['codec_type'] == 'audio']
    return dict(long=float(d.get('format', {}).get('duration', 0)), size=[v[0]['width'], v[0]['height']] if v else None, kind=v[0]['codec_name'] if v else None, rate=v[0]['r_frame_rate'] if v else None, sounds=len(a))
folder = home + '/Videos/Recordings'
files = lambda: sorted(glob.glob(folder + '/[!.]*.m*'), key=os.path.getmtime)
def wait(n, most=25):
    for i in range(most * 2):
        time.sleep(0.5)
        if len([f for f in files() if not f.endswith('.json')]) >= n and not glob.glob(folder + '/*.status.json'): return True
    return False

subprocess.run(['rm', '-rf', folder])
open(home + '/Red Road.txt', 'w').write('Red Road\n' * 12)
subprocess.Popen(['brackhorn-notepad', home + '/Red Road.txt'], env=env, stderr=subprocess.DEVNULL); time.sleep(4)
note = there('notepad')[0]['rect']
subprocess.Popen(['brackhorn-recorder'], env=env, stderr=open(shots + '/recorder.txt', 'a')); time.sleep(3); see('first')
press('first', 'window'); press('first', 'both'); time.sleep(0.4); see('set')
ask(keys='Return'); time.sleep(1.5); check('it is out of the way', not there()); click(note[0] + 60, note[1] + note[3] - 40); see('choosing'); ask(keys='Return'); time.sleep(1.5); see('counting'); time.sleep(5); see('recording')
ask(keys='p'); time.sleep(2); see('paused'); ask(keys='p'); time.sleep(3); ask(keys='Return'); check('it is saved', wait(1)); time.sleep(2); see('saved')
f = files(); a = facts(f[0]) if f else {}; print(f, a, note); check('a window as it is: %s' % a, a and a['size'] and abs(a['size'][0] - note[2]) < 4 and abs(a['size'][1] - note[3]) < 4 and a['sounds'] == 2 and 4 < a['long'] < 11)
check('named after it: %s' % f, f and 'Red Road' in f[0] and f[0].endswith('.mp4'))
if f: subprocess.run(['ffmpeg', '-v', 'error', '-y', '-ss', '3', '-i', f[0], '-frames:v', '1', shots + '/recorder-of-a-window.png'])
press('first', 'part'); press('first', 'mkv'); press('first', 'none'); press('first', 'small'); ask(keys='Return'); time.sleep(1.5)
for w in (['mousemove', '200', '200'], ['mousedown', '1'], ['mousemove', '300', '260'], ['mousemove', '520', '380'], ['mouseup', '1']): subprocess.run(['xdotool'] + w); time.sleep(0.2)
ask(keys='Return'); time.sleep(7); ask(keys='ctrl+shift+r'); check('a part is saved', wait(2)); a = facts(files()[-1]); check('a part, small, without sound: %s %s' % (files()[-1:], a), a['size'] and abs(a['size'][0] - 320) < 4 and abs(a['size'][1] - 180) < 4 and a['sounds'] == 0 and a['rate'] == '30/1' and files()[-1].endswith('.mkv'))
time.sleep(1.5); press('first', 'record') if find('first', 'record') else None; time.sleep(3); see('memo'); ask(keys='p'); time.sleep(1); ask(keys='p'); time.sleep(2); ask(keys='Return'); check('a memo is saved', wait(3)); a = facts(files()[-1]); check('a voice memo: %s %s' % (files()[-1:], a), a['size'] is None and a['sounds'] == 1 and a['long'] > 2 and files()[-1].endswith('.m4a'))
r = there()[0]['rect']; first = find('first', 'instant') or [r[0] + 60, r[1] + 460]; click(r[0] + r[2] - 26 - 26, first[1] + 10); time.sleep(12); see('replay')
view = ask(watch=True); check('the desktop keeps the last while: %s' % view.get('replay'), view.get('replay', {}).get('runs') is True)
ask(keys='super+alt+r'); check('and it is saved', wait(4)); see('replay-saved'); a = facts(files()[-1]); check('the last minute: %s %s' % (files()[-1:], a), a['size'] and a['size'][0] >= 1280 and 5 < a['long'] < 70 and 'Last minute' in files()[-1])
click(r[0] + r[2] - 26 - 26, first[1] + 10); time.sleep(2); check('nothing is kept any more', ask(watch=True)['replay']['runs'] is False and not glob.glob('/dev/shm/brackhorn-replay*')); time.sleep(1.5); see('lately')
ask(keys='Escape'); time.sleep(1.5); check('it closes', not there())
print('ALL RIGHT' if not wrong else 'WRONG: ' + ', '.join(wrong), flush=True)
