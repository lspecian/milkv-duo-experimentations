import sys, time, serial
secs = float(sys.argv[1]); out = sys.argv[2]
s = serial.Serial(sys.argv[3] if len(sys.argv) > 3 else 'COM7', 115200, timeout=0.2)
s.dtr = True
end = time.time() + secs
with open(out, 'wb') as f:
    while time.time() < end:
        b = s.read(4096)
        if b:
            f.write(b); f.flush()
s.close()
