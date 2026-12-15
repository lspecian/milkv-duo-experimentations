# Print the FIP2 section table of a cv180x fip.bin and extract each part. usage: fipinfo.py FIPTOOL_DIR fip.bin OUTDIR
import sys, os, struct
sys.path.insert(0, sys.argv[1]); import fiptool
fip = fiptool.FIP(); fip.read_fip(sys.argv[2]); out = sys.argv[3]; os.makedirs(out, exist_ok=True)
for k in ["DDR_PARAM", "BLCP_2ND", "MONITOR", "LOADER_2ND"]:
    c = fip.body2[k].content if k in fip.body2 else b""
    open(os.path.join(out, k + ".bin"), "wb").write(c)
    print(f"{k:12s} {len(c):7d} bytes")
for k, e in fip.param2.items():
    if any(x in k for x in ("LOADADDR", "SIZE", "RUNADDR")): print(f"  {k:24s} {e.content:#x}" if isinstance(e.content, int) else "")
