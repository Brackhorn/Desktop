"""A music player that isn't one: it says what's playing, for the picture of the sound panel."""
import sys
import dbus, dbus.mainloop.glib, dbus.service
from gi.repository import GLib

dbus.mainloop.glib.DBusGMainLoop(set_as_default=True)
P = 'org.mpris.MediaPlayer2.Player'

class Song(dbus.service.Object):
    now = {'PlaybackStatus': 'Playing', 'Position': dbus.Int64(80000000), 'Metadata': dbus.Dictionary({
        'xesam:title': 'Long Way Home', 'xesam:artist': dbus.Array(['The Night Shift'], signature='s'), 'mpris:length': dbus.Int64(200000000)}, signature='sv')}

    @dbus.service.method('org.freedesktop.DBus.Properties', in_signature='ss', out_signature='v')
    def Get(self, _, name): return self.now[name]

    @dbus.service.method('org.freedesktop.DBus.Properties', in_signature='s', out_signature='a{sv}')
    def GetAll(self, _): return self.now

    @dbus.service.method(P)
    def PlayPause(self): self.now['PlaybackStatus'] = 'Paused' if self.now['PlaybackStatus'] == 'Playing' else 'Playing'

bus = dbus.SessionBus()
name = dbus.service.BusName('org.mpris.MediaPlayer2.' + (sys.argv[1] if len(sys.argv) > 1 else 'song'), bus)
Song(bus, '/org/mpris/MediaPlayer2')
GLib.MainLoop().run()
