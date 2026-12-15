import sys, time, serial
# usage: talk.py PORT SECS "line1" "line2" ...  -> sends each line with CR, prints everything received
port, secs = sys.argv[1], float(sys.argv[2])
s = serial.Serial(port, 115200, timeout=0.2)
out = bytearray()
def drain(t):
    end = time.time() + t
    while time.time() < end:
        out.extend(s.read(4096))
drain(0.5)
for line in sys.argv[3:]:
    s.write(line.encode() + b'\r'); drain(1.0)
drain(secs)
s.close()
sys.stdout.buffer.write(out)
