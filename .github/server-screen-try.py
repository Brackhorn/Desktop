"""Uses the server screen the way a person does: looks, dims it and wakes it, pauses everything and starts it again, asks for Game Mode, and leaves."""
import json, os, re, socket, subprocess, sys, time

shots = sys.argv[2]
env = dict(os.environ, WAYLAND_DISPLAY=re.search(r'brackhorn-(.+)\.settings$', sys.argv[1])[1], XDG_RUNTIME_DIR=os.path.abspath(os.path.dirname(sys.argv[1])),
           BRACKHORN_SERVER_SCREEN_HELPER=os.path.abspath(os.path.join(os.path.dirname(__file__), 'server-screen-helper.py')))
held = os.path.join(env['XDG_RUNTIME_DIR'], 'server-screen-held')
if os.path.exists(held): os.remove(held)
# (what goes to Game Mode is a stand-in)
os.makedirs('st', exist_ok=True); open('st/nimbus-mode', 'w').write('#!/bin/sh\necho went > "$XDG_RUNTIME_DIR/server-screen-went"\n'); os.chmod('st/nimbus-mode', 0o755); env['PATH'] = os.path.abspath('st') + ':' + env['PATH']
went = os.path.join(env['XDG_RUNTIME_DIR'], 'server-screen-went')
def ask(**what):
    s = socket.socket(socket.AF_UNIX); s.settimeout(5); s.connect(sys.argv[1]); s.sendall(json.dumps(what).encode() + b'\n')
    got = json.loads(s.makefile().readline()); s.close(); print(what, '->', str(got)[:160], flush=True); time.sleep(0.4); return got
def see(name):
    time.sleep(1); at = '%s/server-screen-%s.png' % (shots, name); subprocess.run(['import', '-window', 'root', '-crop', '1280x800+0+0', '+repage', at])
    return float(subprocess.run(['convert', at, '-colorspace', 'gray', '-format', '%[fx:mean]', 'info:'], capture_output=True, text=True).stdout or 0)
def there(): return [w for w in ask(windows=True)['windows'] if 'server-screen' in w['app']]
wrong = []
def check(name, ok):
    print('ok   ' if ok else 'WRONG', name, flush=True)
    if not ok: wrong.append(name)
def start(*a): subprocess.Popen(['brackhorn-server-screen', *a], env=env, stderr=open(shots + '/server-screen.txt', 'a')); time.sleep(4)
start(); light = see('all'); check('it comes up', bool(there())); check('across the whole screen', bool(there()) and there()[0]['rect'][2] >= 1280)
for _ in range(4): ask(keys='Right')
see('keys')
ask(keys='Return'); dark = see('dim'); check('it dims: %.3f to %.3f' % (light, dark), dark < light * 0.5)
ask(keys='a'); again = see('awake'); check('any key wakes it: %.3f' % again, again > light * 0.8); check('and does nothing else', bool(there()))
ask(keys='Left'); ask(keys='Return'); time.sleep(3); see('paused'); check('everything is paused', os.path.exists(held))
ask(keys='Return'); time.sleep(3); check('and back again', not os.path.exists(held)); see('back')
ask(keys='Left'); ask(keys='Return'); see('sure')
edge = lambda y: [int(float(x)) for x in subprocess.run(['convert', shots + '/server-screen-sure.png', '-format', '%%[fx:255*p{400,%d}.r] %%[fx:255*p{400,%d}.b]' % (y, y), 'info:'], capture_output=True, text=True).stdout.split()]
check('the edge that says an AI is at it goes around the whole screen: %s %s' % (edge(1), edge(798)), all(len(e) == 2 and e[0] > 200 and e[1] < 90 for e in (edge(1), edge(798))))
check('Game Mode asks first', bool(there()) and not os.path.exists(went))
ask(keys='Escape'); time.sleep(1.5); check('Escape leaves', not there())
start('--away'); check('it comes when nobody is here', bool(there())); ask(keys='a'); time.sleep(1.5); check('and goes when somebody is', not there())
open(held, 'w').close(); start('--away'); check('not when nothing is on', not there()); os.remove(held)
print('ALL RIGHT' if not wrong else 'WRONG: ' + ', '.join(wrong), flush=True)
