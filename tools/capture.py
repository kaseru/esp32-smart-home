# Capture the serial log across power cycles (the CH340 is powered by the board, so the port
# disappears while it is off). usage: capture.py [seconds] -> build/bootlog.txt
import os, sys, time, termios, serial
P = os.environ.get('PORT', '/dev/cu.wchusbserial1420')
dur = float(sys.argv[1]) if len(sys.argv) > 1 else 180
out = os.path.join(os.path.dirname(__file__), '..', 'build', 'bootlog.txt')
buf, t0 = b'', time.time()
while time.time() - t0 < dur:
    if not os.path.exists(P):
        time.sleep(0.05); continue
    try:
        s = serial.Serial(P, 115200, timeout=0.1); s.dtr = False; s.rts = False
        buf += f'\n[port up {time.strftime("%T")}]\n'.encode()
        while time.time() - t0 < dur:
            buf += s.read(4096)
            open(out, 'wb').write(buf)
    except (serial.SerialException, OSError, termios.error):
        buf += f'\n[port gone {time.strftime("%T")}]\n'.encode()
        open(out, 'wb').write(buf)
print(len(buf))
