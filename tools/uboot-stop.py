import sys, time, serial, re
# Reboot the Duo, interrupt U-Boot autoboot, run read-only commands, then 'boot'.
port, log = sys.argv[1], sys.argv[2]
cmds = sys.argv[3:]
s = serial.Serial(port, 115200, timeout=0.05)
buf = bytearray()
f = open(log, 'wb')
def rd():
    b = s.read(4096)
    if b: buf.extend(b); f.write(b); f.flush()
    return b
s.write(b'\r'); time.sleep(0.5); rd()
s.write(b'reboot -f\r'); time.sleep(1.0); rd()
# spam a key until a U-Boot prompt appears (max 60 s)
end = time.time() + 60; prompt = None; mark = len(buf)
while time.time() < end:
    s.write(b'\x03 '); rd()
    tail = bytes(buf[mark:])
    m = re.search(rb'\n([^\n]{1,30}?(#|=>)) $', tail.replace(b'\r', b''))
    if b'cv180x_c906#' in tail:
        prompt = b'cv180x_c906#'; break
    time.sleep(0.03)
time.sleep(0.5); rd()
f.write(b'\n### PROMPT=' + (prompt or b'NONE') + b'\n')
if prompt:
    for c in cmds:
        s.write(c.encode() + b'\r')
        t = time.time() + 3
        while time.time() < t: rd()
    s.write(b'boot\r')
    t = time.time() + 40
    while time.time() < t: rd()
f.close(); s.close()
