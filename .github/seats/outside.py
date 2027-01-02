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


def types(head, text):
    for c in text:
        for down in (True, False):
            ask('input-send-event', device='card', head=head, events=[{'type': 'key', 'data': {'down': down, 'key': {'type': 'qcode', 'data': 'spc' if c == ' ' else c}}}])
            time.sleep(.03)
    time.sleep(3)


def reads(head, name):
    p = '%s/%s.png' % (out, name)
    ask('screendump', filename=os.path.abspath(p), device='card', head=head, format='png')
    time.sleep(1)
    big = p + '.big.png'
    subprocess.run(['convert', p, '-colorspace', 'gray', '-resize', '200%', big], check=False)
    t = subprocess.run(['tesseract', big, '-', '--psm', '11'], capture_output=True, text=True).stdout.lower()
    if os.path.exists(big): os.remove(big)
    return t


types(0, 'robin writes apples'); types(1, 'sam writes oranges')
a, b = reads(0, '1-robin'), reads(1, '1-sam')
check("what Robin types is on Robin's screen", 'apples' in a)
check("what Sam types is on Sam's screen", 'oranges' in b)
check("neither is on the other's", 'oranges' not in a and 'apples' not in b)
check("Robin's desktop is ended by force", wait('fell', 90))
time.sleep(2)
types(1, ' and lemons')
b = reads(1, '2-sam-after-robin-fell')
check('Sam goes on typing, with the same text still there', 'lemons' in b and 'oranges' in b)
check("Sam's desktop is the same one as before", wait('sam-stayed', 60))
check("Robin's desktop comes back", wait('back', 120))
types(0, 'robin has pears')
a, b = reads(0, '3-robin-again'), reads(1, '3-sam')
check('and can be used', 'pears' in a)
check("Sam's still has the text", 'lemons' in b and 'pears' not in b)
check('everything is still there at the end', wait('all-there', 90))
wait('end', 60)
print('ALL RIGHT' if not wrong else '%d WRONG: %s' % (len(wrong), '; '.join(wrong)))
sys.exit(1 if wrong else 0)
