"""Programs that aren't: five with a little icon on the bar, one with new messages, one that copies, one that wants to be looked at."""
import dbus, dbus.mainloop.glib, dbus.service, sys
from gi.repository import GLib

dbus.mainloop.glib.DBusGMainLoop(set_as_default=True)
I = 'org.kde.StatusNotifierItem'

class Item(dbus.service.Object):
    def __init__(self, bus, n, icon):
        super().__init__(bus, '/StatusNotifierItem'); self.all = {'Id': 'app-%d' % n, 'Title': 'App %d' % n, 'IconName': icon, 'Status': 'Active', 'Category': 'ApplicationStatus'}
    @dbus.service.method('org.freedesktop.DBus.Properties', in_signature='ss', out_signature='v')
    def Get(self, _, name):
        if name not in self.all: raise dbus.exceptions.DBusException('no ' + name, name='org.freedesktop.DBus.Error.UnknownProperty')
        return self.all[name]
    @dbus.service.method('org.freedesktop.DBus.Properties', in_signature='s', out_signature='a{sv}')
    def GetAll(self, _): return self.all
    @dbus.service.method(I, in_signature='ii')
    def Activate(self, x, y): print('pressed', self.all['Id'], flush=True)

kept = []
for n, icon in enumerate(('network-wireless', 'audio-volume-high', 'battery', 'input-gaming', 'mail-unread')):
    bus = dbus.bus.BusConnection(dbus.bus.BusConnection.TYPE_SESSION); kept.append(Item(bus, n, icon))
    bus.get_object('org.kde.StatusNotifierWatcher', '/StatusNotifierWatcher').RegisterStatusNotifierItem(bus.get_unique_name(), dbus_interface='org.kde.StatusNotifierWatcher')

class Says(dbus.service.Object):
    @dbus.service.signal('com.canonical.Unity.LauncherEntry', signature='sa{sv}')
    def Update(self, app, what): pass

says = Says(dbus.SessionBus(), '/com/canonical/unity/launcherentry/1')
def say():
    says.Update('application://firefox.desktop', dbus.Dictionary({'count': dbus.Int64(3), 'count-visible': True}, signature='sv'))
    says.Update('application://brackhorn-notepad.desktop', dbus.Dictionary({'urgent': True}, signature='sv'))
    says.Update('application://brackhorn-files.desktop', dbus.Dictionary({'progress': 0.62, 'progress-visible': True}, signature='sv'))
    return True
say(); GLib.timeout_add(1000, say); GLib.MainLoop().run()
