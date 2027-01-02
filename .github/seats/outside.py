#!/usr/bin/env python3
"""Outside the virtual PC: types on each person's own keyboard, pictures each screen, and reads what's on it.   outside.py OUT SOCKET"""
import json
import os
import socket
import subprocess
import sys
import time

out, sock = sys.argv[1:3]
wrong = []


def wait(name, secs):
    for _ in range(secs * 2):
        if os.path.exists('%s/mark-%s' % (out, name)): return True
        time.sleep(.5)
    return False


def check(what, good):
    print(('right: ' if good else 'WRONG: ') + what, flush=True)
    if not good: wrong.append(what)
    return good


if not check('both desktops came up', wait('both', 420)): sys.exit(1)
s = socket.socket(socket.AF_UNIX)
s.connect(sock)
f = s.makefile('rw')
f.readline()


def ask(cmd, **a):
    f.write(json.dumps({'execute': cmd, 'arguments': a} if a else {'execute': cmd}) + '\n')
    f.flush()
    while True:
        r = json.loads(f.readline())
        if 'return' in r or 'error' in r:
            if 'error' in r: print(cmd, r['error'], flush=True)
            return r


ask('qmp_capabilities')


def key(head, c):
    for down in (True, False):
        ask('input-send-event', device='card', head=head, events=[{'type': 'key', 'data': {'down': down, 'key': {'type': 'qcode', 'data': 'spc' if c == ' ' else c}}}])
        time.sleep(.02)


def types(*who):
    "Each (screen, text); more than one: a letter here, a letter there, so they type at the same time."
    for i in range(max(len(t) for _, t in who)):
        for head, t in who:
            if i < len(t): key(head, t[i])


def reads(head, name):
    p = '%s/%s.png' % (out, name)
    ask('screendump', filename=os.path.abspath(p), device='card', head=head, format='png')
    time.sleep(1)
    big = p + '.big.png'
    subprocess.run(['convert', p, '-colorspace', 'gray', '-resize', '300%', big], check=False)
    t = ''.join(subprocess.run(['tesseract', big, '-', '--psm', m], capture_output=True, text=True).stdout.lower() for m in ('11', '6'))
    if os.path.exists(big): os.remove(big)
    return t


def shows(head, name, *words, secs=40):
    "What's on a screen once it has these words, or after so long without them. Says how long it took and what was read."
    began = time.time()
    while True:
        t = reads(head, name)
        ok = all(w in t for w in words)
        if ok or time.time() - began > secs:
            print('      %s: %s after %.0f s; read: %s' % (name, 'there' if ok else 'NOT there', time.time() - began, ' '.join(t.split())[:260]), flush=True)
            return t
        time.sleep(2)


types((0, 'robin writes apples'), (1, 'sam writes oranges'))
a, b = shows(0, '1-robin', 'apples'), shows(1, '1-sam', 'oranges')
check("what Robin types is on Robin's screen", 'apples' in a)
check("what Sam types at the same time is on Sam's screen", 'oranges' in b)
check("neither is on the other's", 'oranges' not in a and 'sam' not in a and 'apples' not in b and 'robin' not in b)
check("Robin's desktop is ended by force", wait('fell', 120))
types((1, ' and lemons'))
b = shows(1, '2-sam-after-robin-fell', 'lemons', 'oranges')
check('Sam goes on typing, with the same text still there', 'lemons' in b and 'oranges' in b)
check("Sam's desktop is the same one as before", wait('sam-stayed', 90))
check("Robin's desktop comes back", wait('back', 150))
types((0, 'robin has pears'))
a, b = shows(0, '3-robin-again', 'pears'), shows(1, '3-sam', 'lemons')
check('and can be used', 'pears' in a)
check("Sam's still has the text", 'lemons' in b and 'pears' not in b)
check('Robin signs out', wait('out', 150))
types((1, ' and plums'))
b = shows(1, '4-sam-after-robin-signed-out', 'plums', 'oranges')
check('Sam goes on typing after that too', 'plums' in b and 'oranges' in b)
check("it was Sam's first desktop all along, and the card's holder never stopped", wait('all-there', 120))
wait('end', 60)
print('ALL RIGHT' if not wrong else '%d WRONG: %s' % (len(wrong), '; '.join(wrong)))
sys.exit(1 if wrong else 0)
