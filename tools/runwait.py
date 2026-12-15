import sys, time, serial
# usage: runwait.py PORT MAXSECS MARKER "cmd"  -> send cmd, read until MARKER appears or MAXSECS; raw bytes to stdout
port, maxs, marker, cmd = sys.argv[1], float(sys.argv[2]), sys.argv[3].encode(), sys.argv[4]
s = serial.Serial(port, 115200, timeout=0.2); out = bytearray()
s.write(cmd.encode() + b'\r'); end = time.time() + maxs
while time.time() < end:
    out.extend(s.read(4096))
    if marker in out[len(cmd):]: break
time.sleep(0.5); out.extend(s.read(4096)); s.close(); sys.stdout.buffer.write(out)
