#!/usr/bin/env python3
"""A try-out, not a part of the system: one small program holds the graphics card and lends each person their own screen of it.

It talks the way seatd does (libseat's own protocol), so a desktop needs no change: each person has a socket of their own, asks it for the
card and gets only their screen (a DRM lease), and asks it for keyboards and gets only the ones that are theirs.

  holder.py FOLDER NAME=SCREEN_NUMBER:KEYBOARD_SERIAL ..."""
import ctypes as C
import fcntl
import os
import selectors
import socket
import struct
import sys

drm = C.CDLL('libdrm.so.2', use_errno=True)
U = C.c_uint32


class Res(C.Structure):
    _fields_ = [('n_fbs', C.c_int), ('fbs', C.POINTER(U)), ('n_crtcs', C.c_int), ('crtcs', C.POINTER(U)), ('n_conns', C.c_int), ('conns', C.POINTER(U)),
                ('n_encs', C.c_int), ('encs', C.POINTER(U)), ('min_w', U), ('max_w', U), ('min_h', U), ('max_h', U)]


class PlaneRes(C.Structure):
    _fields_ = [('n', U), ('planes', C.POINTER(U))]


class Plane(C.Structure):
    _fields_ = [('n_formats', U), ('formats', C.POINTER(U)), ('id', U), ('crtc', U), ('fb', U), ('crtc_x', U), ('crtc_y', U), ('x', U), ('y', U), ('possible', U), ('gamma', U)]


drm.drmModeGetResources.restype = C.POINTER(Res)
drm.drmModeGetPlaneResources.restype = C.POINTER(PlaneRes)
drm.drmModeGetPlane.restype = C.POINTER(Plane)
drm.drmSetClientCap.argtypes = [C.c_int, C.c_uint64, C.c_uint64]
EVIOCREVOKE = 0x40044591
ENABLE = 0x8006


def say(*a): print('[holder]', *a, flush=True)


class Card:
    def __init__(self):
        self.path = '/dev/dri/' + sorted(n for n in os.listdir('/dev/dri') if n.startswith('card'))[0]
        self.fd = os.open(self.path, os.O_RDWR | os.O_CLOEXEC)
        drm.drmSetMaster(self.fd)
        drm.drmSetClientCap(self.fd, 2, 1)   # every plane is listed, not only the overlays
        r = drm.drmModeGetResources(self.fd).contents
        crtcs, conns = [r.crtcs[i] for i in range(r.n_crtcs)], [r.conns[i] for i in range(r.n_conns)]
        p = drm.drmModeGetPlaneResources(self.fd).contents
        planes = [drm.drmModeGetPlane(self.fd, p.planes[i]).contents for i in range(p.n)]
        # (on this virtual card the first plug goes with the first display engine, and so on)
        self.parts = [[conns[i], crtcs[i]] + [x.id for x in planes if x.possible == 1 << i] for i in range(min(len(crtcs), len(conns)))]
        say(self.path, 'screens, each with what shows it:', self.parts)

    def lend(self, i):
        ids, who = (U * len(self.parts[i]))(*self.parts[i]), U()
        fd = drm.drmModeCreateLease(self.fd, ids, len(ids), os.O_CLOEXEC | os.O_NONBLOCK, C.byref(who))
        if fd < 0:
            raise OSError(-fd, os.strerror(-fd))
        return fd, who.value

    def take_back(self, who): drm.drmModeRevokeLease(self.fd, who)


class Person:
    def __init__(self, name, screen, keyboard):
        self.name, self.screen, self.keyboard = name, screen, keyboard
        self.conn, self.buf, self.devices, self.next = None, b'', {}, 1

    def gone(self, card):
        for kind, fd, lease in self.devices.values():
            if kind == 'card': card.take_back(lease)
            else: revoke(fd)
            os.close(fd)
        self.devices, self.buf = {}, b''
        self.conn.close()
        self.conn = None
        say(self.name, 'has gone; their screen is free again')


def revoke(fd):
    try: fcntl.ioctl(fd, EVIOCREVOKE, 0)
    except OSError: pass


def serial(path):
    try: return open('/sys/class/input/%s/device/uniq' % os.path.basename(path)).read().strip()
    except OSError: return ''


def opened(p, card, path):
    if path == card.path:
        fd, lease = card.lend(p.screen)
        say(p.name, 'is lent screen', p.screen + 1)
        return 'card', fd, lease
    if path.startswith('/dev/input/event') and serial(path) == p.keyboard:
        say(p.name, 'gets', path, p.keyboard)
        return 'input', os.open(path, os.O_RDWR | os.O_NONBLOCK | os.O_CLOEXEC), 0
    say(p.name, "doesn't get", path, serial(path))
    raise PermissionError(13, 'not theirs')


def answer(p, op, body=b'', fd=None):
    m = struct.pack('<HH', op, len(body)) + body
    p.conn.sendmsg([m], [(socket.SOL_SOCKET, socket.SCM_RIGHTS, struct.pack('i', fd))] if fd is not None else [])


def heard(p, card):
    data = p.conn.recv(4096)
    if not data: return p.gone(card)
    p.buf += data
    while len(p.buf) >= 4:
        op, size = struct.unpack('<HH', p.buf[:4])
        if len(p.buf) < 4 + size: return
        body, p.buf = p.buf[4:4 + size], p.buf[4 + size:]
        if op == 1:
            answer(p, 0x8001, struct.pack('<H', 6) + b'seat0\0')
            answer(p, ENABLE)
        elif op == 2: answer(p, 0x8002)
        elif op == 3:
            try:
                d = opened(p, card, body[2:].rstrip(b'\0').decode())
                n, p.next = p.next, p.next + 1
                p.devices[n] = d
                answer(p, 0x8003, struct.pack('<i', n), d[1])
            except OSError as e: answer(p, 0xffff, struct.pack('<i', e.errno or 5))
        elif op == 4:
            d = p.devices.pop(struct.unpack('<i', body)[0], None)
            if d:
                card.take_back(d[2]) if d[0] == 'card' else revoke(d[1])
                os.close(d[1])
            answer(p, 0x8004)
        elif op == 5: answer(p, 0x8009)
        elif op == 7: answer(p, 0x8007)
        else: answer(p, 0xffff, struct.pack('<i', 1))   # (going to another console isn't theirs to ask)


def main():
    folder, card, sel = sys.argv[1], Card(), selectors.DefaultSelector()
    os.makedirs(folder, exist_ok=True)
    for a in sys.argv[2:]:
        name, rest = a.split('=')
        screen, keyboard = rest.split(':')
        p = Person(name, int(screen) - 1, keyboard)
        s = socket.socket(socket.AF_UNIX)
        path = '%s/%s' % (folder, name)
        s.bind(path)
        import pwd
        os.chown(path, pwd.getpwnam(name).pw_uid, 0)
        os.chmod(path, 0o600)
        s.listen(1)
        sel.register(s, selectors.EVENT_READ, ('door', p))
    while True:
        for key, _ in sel.select():
            what, p = key.data
            if what == 'door':
                c, _ = key.fileobj.accept()
                if p.conn: c.close(); continue
                p.conn = c
                sel.register(c, selectors.EVENT_READ, ('talk', p))
            else:
                try: heard(p, card)
                except OSError as e:
                    say(p.name, e)
                    if p.conn: p.gone(card)
                if p.conn is None: sel.unregister(key.fileobj)


if __name__ == '__main__': main()
