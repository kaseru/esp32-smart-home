# Wait for the board to power-cycle, capture its boot log, then push a cfg JSON over the console.
import os, sys, time, serial
P = '/dev/cu.wchusbserial1420'
cfg = sys.argv[1] if len(sys.argv) > 1 else None
if '--now' not in sys.argv:
    while os.path.exists(P): time.sleep(0.2)
    print('port gone', time.strftime('%T'), flush=True)
while not os.path.exists(P): time.sleep(0.2)
print('port up', time.strftime('%T'), flush=True)
time.sleep(0.3)
s = serial.Serial(P, 115200, timeout=0.2); s.dtr = False; s.rts = False
buf = b''; t = time.time()
while time.time() - t < 8: buf += s.read(4096)
if cfg:
    s.write(b'\ncfg ' + cfg.encode() + b'\n'); t = time.time()
    while time.time() - t < 3: buf += s.read(4096)
out = os.path.join(os.path.dirname(__file__), '..', 'build', 'bootlog.txt')
open(out, 'wb').write(buf)
txt = buf.decode('utf8', 'replace')
lines = [l for l in txt.splitlines() if any(k in l for k in ('I (', 'W (', 'E (', 'OK', 'ERR', 'rst:', 'Guru', 'abort', 'panic'))]
print('\n'.join(lines[-45:]))
