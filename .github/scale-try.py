"""Everything the desktop draws over the windows, at 100, 125, 150 and 200 %: each has to look like itself at 100 %, only sharper.
The owner, Jan 2, 2027: "the main taskbar notifications etc. need to scale better, only work correctly at 100%": the bar's panels showed their
top left corner, blown up."""
import glob, json, os, socket, subprocess, sys, tempfile, time
from PIL import Image, ImageChops, ImageFilter, ImageStat

shots = os.path.abspath(sys.argv[1]); rt = os.environ['XDG_RUNTIME_DIR']; wrong = []; first = {}
def check(name, ok, more=''):
    print('ok   ' if ok else 'WRONG', name, '' if ok else '· %s' % str(more)[:300], flush=True)
    if not ok: wrong.append(name)

def one(scale, display):
    w, h = round(1280 * scale), round(800 * scale)
    x = subprocess.Popen(['Xvfb', display, '-screen', '0', '%dx%dx24' % (w, h)], stderr=subprocess.DEVNULL); time.sleep(2)
    env = dict(os.environ, DISPLAY=display, WINIT_X11_SCALE_FACTOR=str(scale), BRACKHORN_TEST_BATTERY='82', BRACKHORN_TEST_NOTIFY='1', XDG_CONFIG_HOME=tempfile.mkdtemp(), XDG_STATE_HOME=tempfile.mkdtemp())
    for old in glob.glob(rt + '/brackhorn-*.settings'): os.remove(old)
    desk = subprocess.Popen(['brackhorn', '--nested'], env=env, stdout=open('%s/scale-%s.txt' % (shots, scale), 'w'), stderr=subprocess.STDOUT); time.sleep(13)
    line = glob.glob(rt + '/brackhorn-*.settings')[0]
    def ask(**what):
        s = socket.socket(socket.AF_UNIX); s.settimeout(5); s.connect(line); s.sendall(json.dumps(what).encode() + b'\n')
        got = json.loads(s.makefile().readline()); s.close(); time.sleep(0.5); return got
    def away(): ask(point=[0.5, 0.06])
    def see(name):
        away(); time.sleep(1.6); f = '%s/scale-%s-%s.png' % (shots, round(scale * 100), name)
        subprocess.run(['import', '-window', 'root', '+repage', f], env=env)
        # (without the bar, whose clock and numbers move on, and a little soft, so sharper letters aren't a difference)
        p = Image.open(f).convert('RGB').resize((1280, 800), Image.LANCZOS).crop((0, 0, 1280, 752)).filter(ImageFilter.GaussianBlur(2))
        if scale == 1: first[name] = p; return
        d = ImageChops.difference(p, first[name]).convert('L'); far = sum(d.histogram()[40:]) / (1280 * 752) * 100
        check('%s at %d %%' % (name, scale * 100), far < 0.6, '%.2f %% of the picture is different' % far)
        print('     %.2f %%' % far, flush=True)
    def click(x, y): ask(point=[x / 1280, y / 800], click='left')
    say = lambda *a: subprocess.run(['notify-send', *a], env=env)
    say('-a', 'Store', 'Updates are ready', '3 apps. No restart needed.'); say('Download finished', 'Trip plan.pdf'); time.sleep(1); see('popped')
    time.sleep(8); click(1257, 778); see('notifications'); ask(keys='Escape')
    click(1162, 778); see('sound'); ask(keys='Escape')
    click(1205, 778); see('calendar'); ask(keys='Escape')
    ask(keys='super+period'); see('emoji'); ask(keys='Escape')
    ask(keys='ctrl+super+o'); see('keyboard'); ask(keys='ctrl+super+o')
    ask(keys='Super_L'); see('start'); ask(keys='Escape')
    app = subprocess.Popen(['brackhorn-calculator'], env=dict(env, WAYLAND_DISPLAY=os.path.basename(line)[len('brackhorn-'):-len('.settings')]), stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL); time.sleep(4)
    ask(keys='super+Tab'); see('overview'); ask(keys='Escape'); app.terminate()
    check('it is still up at %d %%' % (scale * 100), desk.poll() is None)
    desk.terminate(); desk.wait(10); x.terminate(); x.wait(10)

# (sounds another try left playing aren't this one's)
subprocess.run(['pkill', '-x', 'paplay']); time.sleep(1)
for n, s in enumerate((1, 1.25, 1.5, 2)): one(s, ':%d' % (20 + n))
print('ALL RIGHT' if not wrong else 'WRONG: ' + ', '.join(wrong), flush=True)
