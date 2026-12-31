"""Uses the desktop the way the PC's helper does: windows, the pointer, typing and keys, and what it must refuse."""
import json, socket, sys, time

def ask(what, wait=5):
    s = socket.socket(socket.AF_UNIX); s.settimeout(wait); s.connect(sys.argv[1]); s.sendall(json.dumps(what).encode() + b'\n')
    got = s.makefile().readline(); s.close(); print(json.dumps(what)[:120], '->', got.strip()[:300], flush=True); return json.loads(got)

wrong = []
def check(name, ok):
    print('ok   ' if ok else 'WRONG', name, flush=True)
    if not ok: wrong.append(name)

w = ask({'windows': True})['windows']; check('Notepad is in the list, in front', len(w) == 1 and w[0]['front'] and 'notepad' in w[0]['app'])
check('it may begin', ask({'ai': {'who': 'Robin', 'doing': 'Writing a note'}})['is'] == 'done')
x, y, ww, h = w[0]['rect']
check('it clicks', ask({'point': [(x + ww / 2) / 1280, (y + h / 2) / 800], 'click': 'left'})['is'] == 'done')
check('it types', ask({'type': "Fall trip: the tent, the grill & 2 lamps!\nBring John's map (the BIG one)."})['typed'] == 73)
check('it presses keys', ask({'keys': 'ctrl+Home'})['is'] == 'done')
check('nothing that ends the desktop', ask({'keys': 'ctrl+alt+backspace'})['is'] == 'no')
check('nothing it has no key for', ask({'type': 'ok \u6f22'})['is'] == 'no')
check("not the person's own bar", ask({'point': [0.5, 0.05], 'click': 'left'})['is'] == 'no')
check('no window that is not there', ask({'window': 999999, 'do': 'close'})['is'] == 'no')
time.sleep(6)
s = socket.socket(socket.AF_UNIX); s.connect(sys.argv[1]); s.sendall(json.dumps({'ask': {'who': 'Robin', 'what': 'restart this PC', 'why': "To finish an update. Notepad has something that isn't saved.", 'yes': 'Restart'}}).encode() + b'\n'); time.sleep(1.5)
check('while somebody is asked it keeps its hands off', ask({'keys': 'Enter'})['is'] == 'no')
check('it can be stopped', ask({'ai': {'on': False}})['is'] == 'done' and ask({'type': 'x'})['is'] == 'no')
print('ALL RIGHT' if not wrong else 'WRONG: ' + ', '.join(wrong), flush=True)
