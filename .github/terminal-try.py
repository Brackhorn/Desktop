"""Uses the Terminal the way a person does: folders, splitting, finding, the menu, tabs and closing; pictures it and says what's wrong."""
import json, os, socket, subprocess, sys, time

home = os.environ['HOME']
def ask(**what):
    s = socket.socket(socket.AF_UNIX); s.settimeout(5); s.connect(sys.argv[1]); s.sendall(json.dumps(what).encode() + b'\n')
    got = json.loads(s.makefile().readline()); s.close(); print(what, '->', str(got)[:200], flush=True); time.sleep(0.4); return got
def say(text): ask(type=text); ask(keys='Enter'); time.sleep(0.4)
def see(name): time.sleep(0.8); subprocess.run(['import', '-window', 'root', '-crop', '1280x800+0+0', '+repage', '%s/terminal-%s.png' % (sys.argv[2], name)])
def there(): return [w for w in ask(windows=True)['windows'] if 'terminal' in w['app']]
wrong = []
def check(name, ok):
    print('ok   ' if ok else 'WRONG', name, flush=True)
    if not ok: wrong.append(name)
def read(name):
    try: return open(home + '/' + name).read().strip()
    except OSError: return ''

x, y, w, h = there()[0]['rect']
def click(px, py, button='left'): ask(point=[(x + px) / 1280, (y + py) / 800], click=button)
click(w / 2, h / 2)
say('cd ~/games && clear'); say('ls -la'); say('grep -rn error logs'); say('cat notes.txt'); see('one')
check('the tab has the folder in its name', there()[0].get('title', '').startswith('games'))
say('clear; seq 60; echo the-last-one'); ask(keys='ctrl+shift+a'); see('all'); say('cat > ~/all'); ask(keys='ctrl+shift+v'); ask(keys='Enter'); ask(keys='ctrl+d')
got = read('all').split('\n'); check('Select all takes what is scrolled away too: %d lines' % len(got), '1' in got and '60' in got and 'the-last-one' in got)
say('clear; echo only-this'); ask(keys='ctrl+shift+a'); ask(keys='ctrl+c'); ask(type='cat > ~/plain'); ask(keys='Enter'); ask(keys='ctrl+v'); ask(keys='Enter'); ask(keys='ctrl+d')
check('Ctrl C copies what is chosen and Ctrl V pastes it', 'only-this' in read('plain'))
say('sleep 60'); ask(keys='ctrl+c'); say('echo stopped > ~/stopped'); check('with nothing chosen Ctrl C stops a program', read('stopped') == 'stopped')
say('seq 90'); ask(keys='ctrl+shift+k'); ask(keys='ctrl+shift+a'); say('cat > ~/cleared'); ask(keys='ctrl+v'); ask(keys='Enter'); ask(keys='ctrl+d'); see('cleared')
check('Clear takes away what is scrolled away too', bool(read('cleared')) and '42' not in read('cleared').split('\n'))
say('clear')
ask(keys='ctrl+shift+d'); time.sleep(1); say('top -bn1 | head -n 8'); say('pwd > ~/right')
check('a part begins in the same folder', read('right').endswith('/games'))
ask(keys='ctrl+shift+e'); time.sleep(1); say("printf '\\u256d\\u2500\\u2500\\u256e\\n\\u2502ok\\u2502\\n\\u2570\\u2500\\u2500\\u256f\\n'")
say('stty size > ~/small')
ask(keys='ctrl+shift+Left'); ask(keys='ctrl+shift+f'); ask(type='error'); time.sleep(0.5); see('split-find')
ask(keys='Enter'); see('find-next'); ask(keys='Escape')
click(w * 0.75, h * 0.62, 'right'); see('menu'); ask(keys='Escape')
ask(keys='ctrl+shift+w'); time.sleep(0.8); say('stty size > ~/big')
small, big = read('small').split(), read('big').split()
check('closing a part gives its room to the one beside it: %s %s' % (small, big), len(small) == len(big) == 2 and int(big[0]) > int(small[0]) + 5)
ask(keys='ctrl+shift+t'); time.sleep(1); say('cd /var/log && clear && ls'); time.sleep(0.8); see('tabs')
check('a second tab', there()[0].get('title', '').startswith('log'))
ask(keys='ctrl+Tab'); time.sleep(0.6); check('back at the first', there()[0].get('title', '').startswith('games'))
ask(keys='ctrl+Tab'); say('exit'); time.sleep(1); check('leaving the shell closes only its tab', len(there()) == 1 and there()[0].get('title', '').startswith('games'))
# The settings beside the text, the quick keys, the shells and a file let go on it (board 77).
import glob
def kept():
    for f in glob.glob(home + '/.local/state/brackhorn/terminal.json') + glob.glob(os.environ.get('XDG_STATE_HOME', '/none') + '/brackhorn/terminal.json'):
        try: return json.load(open(f))
        except (OSError, ValueError): pass
    return {}
say('exit'); time.sleep(0.8)
# (the sign that an AI is at it lies over a smaller window's buttons)
ask(keys='super+Up'); time.sleep(1); x, y, w, h = there()[0]['rect']; print('the window:', x, y, w, h)
say('stty size > ~/big'); big = read('big').split()
say('clear; ls; cat notes.txt'); right = w - 138 - 24
def tool(n): click(right - (5 - n) * 36 + 16, 19)
tool(4); time.sleep(0.6); see('settings'); say('stty size > ~/beside'); beside = read('beside').split()
check('the settings are beside the text: %s, was %s' % (beside, big), len(beside) == 2 and int(beside[1]) < int(big[1]) - 20)
px = w - 440
click(px + 24 + 196 + 8 + 60, 38 + 83 + 30); see('look-ember'); check('another look is kept: %s' % kept(), kept().get('colors') == 1)
click(px + 440 - 24 - 20, 38 + 226 + 64 * 1.5); click(px + 440 - 24 - 20, 38 + 226 + 64 * 1.5); see('see-through'); check('see-through is kept', kept().get('see_through') == 10)
ask(keys='ctrl+plus'); check('bigger text is kept', kept().get('size') == 16); ask(keys='ctrl+0'); check('and as it was', kept().get('size') == 15)
click(px + 24 + 90, 38 + 83 + 30)
tool(4); tool(2); time.sleep(0.6); see('quick-keys'); check('the quick keys are kept', kept().get('quick_keys') is True)
say('sleep 60'); click(14 + 54 + 8 + 56 + 8 + 25, h - 30); see('held'); ask(type='c'); say('echo quick > ~/quick'); check('Ctrl from the quick keys and a c stop a program', read('quick') == 'quick')
tool(3); see('dots'); ask(keys='Escape')
click(230 + 36 + 12 + 12, 19); time.sleep(0.5); see('shells'); ask(keys='Down'); ask(keys='Return'); time.sleep(1); say('echo $0 > ~/shell'); check('the arrow opens a shell in a new tab: ' + read('shell'), 'sh' in read('shell')); say('exit'); time.sleep(0.6)
ask(keys='ctrl+comma'); time.sleep(0.4); ask(keys='Down'); ask(keys='Return'); see('settings-keys'); check('the keyboard goes through the settings', kept().get('colors') == 1); ask(keys='Up'); ask(keys='Return'); ask(keys='Escape')
subprocess.run(['rm', '-f', home + '/ran']); say("brackhorn-terminal -e sh -c 'echo ran > ~/ran' ; clear"); time.sleep(2); check('a program is opened in it with -e', read('ran') == 'ran')
say('exit'); time.sleep(1.5); check('and the last one closes the window', not there())
print('ALL RIGHT' if not wrong else 'WRONG: ' + ', '.join(wrong), flush=True)
