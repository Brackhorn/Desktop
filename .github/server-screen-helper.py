"""Stands in for the program that says what the home server is doing."""
import json, os, sys, time
at = os.path.join(os.environ['XDG_RUNTIME_DIR'], 'server-screen-held')
def page():
    b = lambda icon, name, big, sub, ok=True: {'icon': icon, 'name': name, 'big': big, 'sub': sub, 'ok': ok}
    held = os.path.exists(at)
    return {'title': 'Home server', 'on': not held, 'held': held, 'ok': True, 'sub': 'Everything is paused.' if held else 'On for 3 days. Nothing needs you.',
        'boxes': [] if held else [b('movie', 'Movies and shows', '1 watching', 'Living room TV'), b('ai', 'AI chat', '23 today', 'Phone is asking'), b('game', 'Minecraft', 'Running', 'Your home network can reach it'),
            b('lock', 'Ad blocker', '18% blocked', '4 devices use it'), b('folder', 'Files', '3 folders shared', 'Dad is looking'), b('down', 'Download cache', '212 GB saved', 'This week'), b('server', 'Backup', 'Done', 'Last one: 1:10 AM'),
            b('music', 'Voice Studio', 'Waiting', 'Until you stop playing')],
        'lines': [{'name': n, 'at': a, 'says': s} for n, a, s in (('Processor', .12, '12%, 113 °F'), ('Graphics', .04, '4%, 100 °F'), ('Memory', .38, '12 of 32 GB'), ('Main drive', .61, '61% full'), ('Shared drives', .34, '34% full'))],
        'lately': [{'at': a, 'text': t} for a, t in (('11:20 PM', 'Phone asked the AI something'), ('10:58 PM', 'Living room TV started a movie'), ('10:00 PM', 'Quiet hours began'), ('9:31 PM', 'The backup is done'), ('9:04 PM', 'A backup began'))]}
if sys.argv[1] == 'pause': open(at, 'w').close(); print('{"error": ""}')
elif sys.argv[1] == 'go-on': os.remove(at); print('{"error": ""}')
elif sys.argv[1] == 'once': print(json.dumps(page()))
else:
    while True: print(json.dumps(page()), flush=True); time.sleep(3)
