# Milk-V Duo experimentations

Notes and code from a few days with the original **Milk-V Duo** (Sophgo CV1800B: one 1 GHz C906 core
running Linux, one 700 MHz C906 core running FreeRTOS, 64 MB RAM). From first boot to SSH, a Rust
metrics dashboard, a serial console, U-Boot, rebuilding the second core's FreeRTOS, and finally a
**tape-drive emulator**: FreeRTOS is the drive, an SPI microSD card is the tape (SIMH `.tap` format),
and a Rust host on Linux is the virtual tape library (terminal and web).

This README is the raw engineering log, written as the work happened; `logs/` has the captured outputs.

## What's here
- `duo-metrics/` Prometheus-style metrics + dashboard (:8080) · `duo-tape/` tape host, terminal + web
  library (:8081) · `duo-mbox/` Linux↔FreeRTOS mailbox tool · `duo-vector/` vector tests ·
  `duo-sdbb/`, `duo-spibench/`, `duo-edges/` measurement tools · `duo-serial-bridge/` Arduino sketch
- `fip/*.patch`: changes to the SDK's FreeRTOS (`freertos/cvitek/task/comm/src/riscv64/comm_main.c`),
  in build order; `rtos-tape-spi-multi.patch` is the latest. `tools/`: build, packaging and serial scripts.
- All Rust tools are std-only and cross-compile with `cargo build --release` for
  `riscv64gc-unknown-linux-musl` (see `.cargo/config.toml` in each crate).

## Boot files are not included
The `fip/fip-*.bin` boot images mentioned below are **not in this repo**: they contain the vendor's
U-Boot, OpenSBI and DDR setup. To rebuild one:
1. Sparse-clone `github.com/milkv-duo/duo-buildroot-sdk` at tag **v1.1.4** into `sdk/` (paths
   `build`, `freertos`, `fsbl`, `device`) and the bare-metal T-Head GCC from `milkv-duo/host-tools`
   (`gcc/riscv64-elf-x86_64`) into `toolchain/host-tools/`.
2. `git -C sdk apply ../fip/rtos-tape-spi-multi.patch`, then `tools/build-rtos.sh`.
3. Copy `/boot/fip.bin` off your own Duo (that is the stock file), then
   `python3 sdk/fsbl/plat/cv180x/fiptool.py genfip --OLD_FIP stock.bin --BLCP_2ND
   sdk/freertos/cvitek/install/bin/cvirtos.bin new.bin`. Use the v1.1.4 fiptool: newer ones drop the
   DDR parameter block. Check with `tools/fipinfo.py` that only BLCP_2ND changed, keep the stock copy
   to restore, and flash at your own risk.

---


- Board: Milk-V Duo (CV1800B, RISC-V, 64 MB RAM), bought 2024-11-08; USB-hub/RJ45 expansion board bought 2024-11-18.
- microSD slot: underside, end opposite the USB-C port.

## Bring-up (2026-12-13)

**Working:** Duo off the expansion board, its own USB-C into my desktop → Windows adapter
"UsbNcm Host Device" (Ethernet 2), PC gets 192.168.42.169 by DHCP, board at **192.168.42.1**.
Reachable from Windows and from WSL (NAT mode, routed via Windows). SSH: dropbear 2020.81 on :22.

```
ssh root@192.168.42.1
```

Password: the image default (Milk-V docs). Root login confirmed 2026-12-13.
Key login: my existing SSH key, installed with `ssh-copy-id`,
so `ssh root@192.168.42.1` works non-interactively from WSL.

### Board facts (v1.1.4)
- Kernel 5.10.4, Buildroot 20241122, BusyBox 1.34 (`ip` is BusyBox: no `-br`).
- RAM visible to Linux: 28 MB (rest reserved for ION/multimedia). Root fs 752 MB, 25 % used.
- Init: dhcpcd (S41) on all interfaces, dropbear (S50), dnsmasq (S80, serves 192.168.42.x on usb0).
  USB mode scripts in `/mnt/system/` (`usb-ncm.sh`, `usb-rndis.sh`, `usb-host.sh`).
- Ethernet driver works: eth0 (bm-dwmac + generic PHY) probes. MAC is random per boot unless pinned (see below).

### Image
- `milkv-duo-sd-v1.1.4.img.zip` from GitHub `milkv-duo/duo-buildroot-sdk` release **v1.1.4** (2024-11-22),
  latest as of 2026-12-13. Not the `duo256m`, `duos` or `arduino-` variants.
- Zip 71,229,335 bytes, SHA256 `271A24958E637F7101CA93F10A57A3A8F1AFA9F100710462CD689C795BC01E4A`
  (release publishes no checksum; size matched). Unzipped .img 939,524,608 bytes.
- Flashed with balenaEtcher (already installed) to a 32 GB microSD (was empty FAT32).
  Only ~1 GB of the card is partitioned; root not expanded.

### Gotchas
- LEDs: red = power, blue blinking = Linux booted. Red only = not booted yet / card unseated
  (mounting on the expansion board can push the card out).
- **Behind my desktop's VIA USB 3 hub (VID_2109) it fails:**
  "Unknown USB Device (Device Descriptor Request Failed)". Use a port without that hub.
- **On the expansion board, USB networking can't work:** the Duo's USB goes to the board's hub.
  Plugging the PC into the board's USB-C only shows the board's Genesys hub (05E3:0610).
- Expansion board RJ45 to the LAN: switch port showed link (yellow, blinking), but the Duo never
  appeared on the LAN (two ping sweeps). Board RJ45 shows no LEDs. Off the board eth0 is
  NO-CARRIER, as expected. Open: on the board, check `ip addr` / dhcpcd log for eth0 (needs a
  way in other than USB, e.g. serial console) and whether the LAN's DHCP server answers unknown MACs.
- **`ssh-copy-id` puts the key in `/etc/dropbear/authorized_keys`** (it detects dropbear), but this
  dropbear reads only `~/.ssh/authorized_keys`. Fix: `mkdir -p /root/.ssh && chmod 700 /root/.ssh &&
  cat /etc/dropbear/authorized_keys >> /root/.ssh/authorized_keys && chmod 600 /root/.ssh/authorized_keys`.
  (Key ended up listed twice: ssh-copy-id ran twice. Harmless.)
- No RNDIS driver needed: v1.1.4 presents as NCM and Windows 11 binds UsbNcm natively.

## duo-metrics (Rust, 2026-12-13)

Std-only Prometheus exporter in `duo-metrics/`: GET `/metrics` on :8080 → temperature
(thermal_zone0), uptime, load, memory. GET `/` → dashboard (`src/dashboard.html`, embedded with
`include_str!`): 4 tiles + 5-min sparklines with hover, polls /metrics every 2 s in the browser,
light/dark, raw table under "All metrics". Open http://192.168.42.1:8080/

- Toolchain: `rustup target add riscv64gc-unknown-linux-musl`. No C
  cross-compiler needed: `.cargo/config.toml` links with `rust-lld`, `+crt-static`.
- Static on purpose: the board's musl loader is `/lib/ld-musl-riscv64v0p7_xthead.so.1` (T-Head
  vector 0.7 build), so a stock dynamic musl binary wouldn't find its loader.
- Build: `cd duo-metrics && cargo build --release` → 410 KB static, stripped binary (rustc 1.94.1); 415 KB with the dashboard.
- Deploy (no sftp needed): `ssh root@192.168.42.1 'cat > /root/duo-metrics && chmod +x /root/duo-metrics' < target/riscv64gc-unknown-linux-musl/release/duo-metrics`
- Starts at boot via `/etc/init.d/S90duometrics` (start/stop/restart; log in `/tmp/duo-metrics.log`). RSS 412 KB.
- Check: `curl http://192.168.42.1:8080/metrics` from WSL.
- Idle load average ~3.0 explained (2026-12-13): three camera-ISP kernel threads from the
  `cv180x_vi` driver (`cvitask_isp_pre`, `cvitask_isp_bla`, `cvitask_isp_err`) sit permanently in
  D (uninterruptible sleep), waiting on a sensor that isn't attached. Linux counts D-state tasks in
  the load average, so load = 3 while the CPU is 98 % idle (/proc/stat over 5 s); the threads had
  2 context switches each since boot. The modules are marked `[permanent]` (no rmmod); not loading
  them at boot would need a change in the image's init (`/mnt/system/`), not done.

## Dashboard top panel (2026-12-14)

- `GET /top` returns JSON from `/proc/<pid>/stat` (pid, comm, state, utime+stime ticks, RSS KB,
  kernel-thread flag) plus `/proc/stat` total ticks and the kernel release. The page computes
  %CPU from deltas between 2 s polls and shows the top 12, D-state rows highlighted.
- Binary 436 KB. Shows the 3 camera ISP threads in D (the idle load of 3.0).

## SHT3x room sensor on I2C (2026-12-14)

- Board marked "SHT3X" (VIN, GND, SCL, SDA). Answers at **0x44** on `/dev/i2c-0`.
- Wiring, Duo underside, USB-C at the bottom (Pico layout): SCL -> GP0 (left, 1st from USB-C),
  SDA -> GP1 (2nd), GND -> GND (3rd), VIN -> **3V3 out** (right column, **5th** from USB-C).
  I2C0 is already muxed to GP0/GP1 on this image; `i2cdetect`/`i2ctransfer` are installed.
- **Gotcha:** right column from the USB-C end is VBUS, VSYS, GND, **3V3_EN**, 3V3. A wire on
  3V3_EN shuts the 3.3 V rail off: board stuck at red LED, no boot. With VIN on a wrong pin
  the sensor is unpowered and the bus shows only a phantom.
- Something always answers at **0x56** (NACKs writes, reads 0xFF). Not the sensor; ignored.
- Manual read: `i2ctransfer -y 0 w2@0x44 0x24 0x00; i2ctransfer -y 0 r6@0x44`
  (T = -45 + 175*raw/65535, RH = 100*raw/65535, Sensirion CRC-8 0x31/0xFF on each word).
- duo-metrics reads it on every scrape (ioctl I2C_SLAVE via musl, std only) and exports
  `duo_room_temperature_celsius` and `duo_room_humidity_percent`; dashboard has two new cards.
  Binary 427 KB. Polled every 2 s for a minute: 30/30 reads, board stable.
- First reading 27.5 °C / 48.7 %RH. A desk thermometer: 27.9 °C / 20 %RH. Temperature agrees;
  humidity is ~29 points apart. Status reg 0x8010 (heater off, no faults), serial reads back.
  Not resolved: no salt test done; treat absolute humidity as uncalibrated.
- One unexplained reboot right after deploying; not reproduced. Probably a nudged wire.

## Tape-emulator project: SD card over SPI (2026-12-15)

Idea: rebuild my 2004 NEC Pertec tape emulator on the Duo. FreeRTOS core = timing-critical
"tape drive", Linux (Rust) = host + files + ncurses virtual tape library, a 32 GB microSD in an SPI
module = the tape medium (raw blocks, card gets wiped).

- Module: **Catalex MicroSD Card Adapter v1.0**: AMS1117-3.3 + 74LVC125 buffer, so **VCC = 5 V** (VBUS),
  signals 3.3 V-safe. Known quirk: MISO not released when CS is high (doesn't matter alone on the bus).
- Wiring (left column, counting from USB-C; Pico layout): GND pin 8, **SCK GP6 pin 9, MOSI GP7 pin 10,
  MISO GP8 pin 11, CS GP9 pin 12**; VCC -> **VBUS, right column 1st** (next to VSYS; 3V3_EN is 4th, keep off).
  GP6-9 are muxed to SPI2 at boot = Linux `/dev/spidev0.0` (41a0000.spi2).
- Wire with everything unplugged, then Duo USB first, CH340 after (CH340 TXD would back-power an off Duo).
  Two drops while wiring the running board in hand; none with the board flat (watch log
  `logs/2026-12-15-wiring-watch.log`). Likely cable movement, not proven.
- **Linux-side check with `spidev_test` at 400 kHz, card answers**: 80 clocks with CS off, then
  CMD0 -> R1 `01` (idle); CMD8 0x1AA -> `01 00 00 01 AA` (SD v2, voltage OK, pattern echoed);
  CMD55+ACMD41(HCS) -> `00` after 2 tries; CMD58 OCR `C0 FF 80 00` (powered up, **CCS=1: SDHC**,
  block addressing).

- **Bit-banged from Linux first** (`duo-sdbb`, reads only): GP6-9 switched to GPIO with
  `duo-pinmux -w GP6/GP6` etc. (resets to SPI2 at boot). Pins per Milk-V's Duo page: GP6 SCK =
  PWR_GPIO[23] (sysfs 375), GP7 MOSI = [22] (374), GP8 MISO = [21] (373), GP9 CS = [18] (370);
  bank at 0x05021000 (DR +0x00, DDR +0x04, input +0x50); pin-mux regs 0x03001000 + 0xa0/0x9c/0x98/0x8c,
  value 3 = GPIO. Same CMD0/8/ACMD41/58 answers; block 0 read = the card's factory MBR, one FAT32
  partition (type 0c, start 8192, 31.3 GB). 24 KB/s from user space through /dev/mem: slow, it's only
  the register-map check.
- **FreeRTOS build `fip/fip-sd.bin`** (md5 24894e94...): adds mailbox `0x10` = set pins to GPIO, init the
  card, read block 0, reply `status << 24 | byte sum`. `duo-mbox sd` sends it. Keeps ticks (0x11) and
  blink (0x12). DDR_PARAM/MONITOR/LOADER_2ND byte-identical to stock. Patch: `fip/rtos-ticks-blink-sd.patch`.
  **Flashed 2026-12-15**: boots; `duo-mbox sd` -> status 0, block-0 byte sum **1538** = the Linux
  read, 129 ms per call including card init and the ~15 ms mailbox round trip.

- **Shared memory (`fip/fip-shm.bin`, flashed 2026-12-15)**: 16 KB buffer at **0x83f4a140** in
  FreeRTOS's RAM; mailbox `0x10` param = `op<<28 | count<<22 | lba` (see the comment in the patch
  `fip/rtos-ticks-blink-sd-shm.patch`). Test `duo-mbox shm [sync]`, log `logs/2026-12-15-shm-test.txt`.
  - **The two cores' caches are not coherent.** Rules that work (3 of 3 runs, 0 wrong bytes):
    Linux maps `/dev/mem` with **O_SYNC** (= uncached here); FreeRTOS **flushes** after writing and
    **invalidates** before reading (`flush_dcache_range` / `inv_dcache_range`).
  - Without the flush ~4,300 of 16,384 bytes are stale on the Linux side; without the invalidate FreeRTOS
    reads stale data. A plain (cached) Linux mapping fails Linux->RTOS even with the invalidate, and its
    dirty lines get written back later (64 wrong bytes in a later O_SYNC run): never use it.
  - SD blocks through the buffer: 1, 8 and 32 blocks match (block-0 sum 1538, 55AA). **Only ~29 KB/s**:
    the PWR_GPIO bank is slow to access (~0.45 us per register access by estimate, ~9 accesses per bit).
    Not optimised yet.

- **Faster bit loop (`fip/fip-fast.bin`, flashed 2026-12-15)**: shadow copy of the data register,
  no waits after init, 2 writes + 1 read per bit. Log `logs/2026-12-15-sd-fast-test.txt`.
  - `duo-mbox probe` (mcycle, 1000 accesses): **PWR_GPIO register read or write = ~261 cycles = 373 ns**;
    a cached RAM read = 4 cycles. The always-on GPIO bank is ~60x slower than RAM.
  - SD through the shared buffer: **83 KB/s for 32 blocks** (was 29), data still matches (sum 1538).
    Ceiling for bit-banging this bank: 3 accesses x 373 ns per bit = ~110 KB/s. More needs the SPI2 hardware.
  - Coherency rules re-checked 5/5 runs. One test artefact found: a "write without flush" step leaves dirty
    lines in FreeRTOS's cache that can be evicted later and overwrite what Linux wrote; the test now runs
    Linux->RTOS first and ends with a flushed fill. (Same lesson: FreeRTOS must always flush after writing.)

- **Tape drive (`fip/fip-tape2.bin`, flashed 2026-12-15; module card formatted as tape)**.
  FreeRTOS keeps a SIMH `.tap` stream on the module's card: block 0 = `DUOTAPE1` header, tape from LBA 2048;
  record = len32le, data, pad to even, len32le; 0 = tape mark; 0xFFFFFFFF = end of medium (rewritten after
  every write). Simulated 2400 ft / 1600 bpi reel (EOT past 46 MB), rewind at 300 ips (BUSY meanwhile).
  Mailbox op 9 (see `fip/rtos-tape.patch`). Host tool **`duo-tape`** (Rust, on the Duo at /root):
  `status | load | format YES | rewind | wtm | fsr N | bsr N | write FILE [RECSZ] | read FILE | dir`.
  - Test (`logs/2026-12-15-tape-test.txt`): 3 files (1 MB/4 KB records, 100,001 B/16 KB records, 777 B/100 B
    records) written, listed, read back with identical md5; write 55-69 KB/s, read 77-79 KB/s; rewind of
    1.1 MB = 2.4 s; spacing stops at tape marks. Survives a cold boot.
  - Bug found by the reboot: card init rejected block 0 without `55AA`, i.e. any formatted tape. Fixed in
    fip-tape2 (`duo-mbox sd` now reports status 6 = "no 55AA" on the tape card, which is expected).

- **Virtual tape library** (2026-12-15), all in `duo-tape`, std-only Rust (no crates downloaded):
  - Library = SIMH `.tap` files in `/root/tapes` (same format as on the card). File tools without the drive:
    `duo-tape mktap OUT.tap FILE... [--rec N]` (each file = records + tape mark), `duo-tape info X.tap`.
  - Drive <-> library: `duo-tape mount X.tap` (format + write all records/marks), `duo-tape export X.tap`.
    Round trips are byte-identical (md5), e.g. session1.tap: 3 files, 271 records, 1,149,354 bytes;
    mount 20.4 s, export 14.8 s.
  - **Terminal UI** `duo-tape lib [DIR]`: library list, drive lamps (READY BOT TM EOT BUSY ERR), head
    position, reel bar, animated rewind, log; keys m mount, x export, r rewind, l load, d list, q quit.
    ANSI + termios raw mode through libc. Snapshot: `logs/2026-12-15-tape-library-tui.txt`.
  - **Web UI** `duo-tape web [DIR] [PORT]` (default 8081): same lamps/reel/buttons, mount/download per
    tape, upload any file as a new tape (4 KB records). A worker thread owns the drive during long jobs;
    state polls never wait. No auth: anyone who can reach port 8081 can rewrite the tape card.
  - BOT is shown dark while BUSY: the drive sets its position to 0 when a rewind starts.
  - **Starts at boot**: `/etc/init.d/S91duotape` (pidfile `/var/run/duo-tape-web.pid`, so
    CLI runs of duo-tape are never matched). `S91duotape restart` after deploying a new build; delete the
    file to undo. After boot the drive shows BOT but not READY until someone presses Load.

- **SPI2 hardware (`fip/fip-spi.bin`, flashed 2026-12-15)**. Logs: `logs/2026-12-15-spi-hw-bench.txt`
  (Linux spidev) and `logs/2026-12-15-spi-fw-bench.txt` (FreeRTOS).
  - Controller: DesignWare APB SSI 3.21 at 0x041A0000 (`dw_spi_mmio`), 187.5 MHz input, 16-deep FIFOs.
    Register access from FreeRTOS: **74 ns** (vs 373 ns for the PWR_GPIO bank).
  - Linux spidev, read-only: correct data up to **16 MHz**, fails at 24 MHz (jumper wires + module).
  - FreeRTOS: card init bit-banged (<400 kHz), then GP6-8 muxed to SPI2 (func 1); **CS stays GPIO** (the
    controller drops its own CS whenever the FIFO runs dry). `duo-tape speed DIV` (0 = bit-bang),
    `duo-tape bench`. Default divider 16 = 11.7 MHz. Don't open /dev/spidev0.0 while FreeRTOS uses it.
  - 128-block reads: bit-bang 83 KB/s; 5.9 MHz 466; **11.7 MHz 745**; 15.6 MHz 873; 18.75 MHz 957 (data OK);
    23.4 MHz fails, and leaves the card confused until re-init (`duo-mbox sd` re-inits).
  - Tape at 11.7 MHz: mount session1.tap **5.2-7 s (was 20.4)**, export byte-identical; 1 MB file write
    280 KB/s (was 55), read 609 KB/s (was 77).
- **Multi-block + auto-recovery (`fip/fip-multi.bin`, flashed 2026-12-15)**: whole-block runs inside
  a record go out as one CMD18 (read, CMD12 stop) or CMD25 (write, FD stop token), bypassing the one-block
  cache; any SD error drops the card state so the next command re-inits; load/format always re-init.
  Log `logs/2026-12-15-multiblock-test.txt`.
  - 128-block reads: 11.7 MHz **991 KB/s** (was 745), 15.6 MHz 1,233, 18.75 MHz **1,408**.
  - 1 MB in 16 KB records: write **731 KB/s** (was 280), read 798; in 4 KB records: 350 / 535. md5 OK.
  - session1.tap mount **3.4 s** (was 5.2-7 with single blocks, 20.4 bit-banged); export byte-identical.
  - Forced failure at 23.4 MHz, then back to 11.7 MHz: `dir` works with no manual step.

## Dashboard: second-core panel (2026-12-15)

- duo-metrics talks to FreeRTOS over the mailbox (same ioctl as duo-mbox): `/rtos` -> JSON
  {ticks, hz:200, blink_ms, toggles}; `/rtos/blink?ms=N` (0..=10000, 0 = off) sets the LED blink;
  `/metrics` adds `duo_rtos_uptime_seconds`. Binary 440 KB.
- Page: "Second core · FreeRTOS" panel with uptime, LED state and Off/1 s/500/250/100/50 ms buttons.
  Checked in Chrome: buttons work, no console errors.
- Limitation: the server remembers the blink setting only since its own start (FreeRTOS has no
  "read period" command), so after a server restart the panel says "off" until a button is pressed.

## Boot blink off, root filesystem grown (2026-12-15)

- Linux's `blink.sh` no longer starts at boot: renamed to `/mnt/system/blink.sh.disabled`
  (S99user only runs it if the file exists). Undo: rename it back. The LED is now FreeRTOS's alone.
- SD p2 grown with `sfdisk -N 2` (same start 262145, size 60895231 = to the card's end, ~29 GB);
  old table in `logs/2026-12-15-sd-partitions-before.sfdisk`. Reboot picked up the new size.
- **Online `resize2fs` hung the board** (no ping, no console echo for 6+ min; likely the kernel running
  out of RAM, 28 MB, converting to `meta_bg`: the fs had no `resize_inode`). After a power cycle:
  journal replayed, fs "clean" but stuck half-way: 19.7 M blocks, **0 free / 100 % used**.
- Fix without stopping services: U-Boot (not saved) `setenv root root=/dev/mmcblk0p2 rootwait ro init=/bin/sh`,
  `run bootcmd`, then `e2fsck -fy` from that shell (`logs/2026-12-15-e2fsck.txt`: last group bitmap
  uninitialized + bitmap differences, fixed), `reboot -f`.
- Result: **19 GB root, 18 GB free**, clean, normal boot. Left there on purpose: the partition has ~10 GB
  more, but another online grow would likely hang again. Doing it offline needs the card in a reader.
- `tools/uboot-stop.py` now waits 1 s after `reboot -f` (its Ctrl-C spam was cancelling the reboot) and
  stops at `cv180x_c906#`. `tools/runwait.py PORT SECS MARKER "cmd"` = long console commands.

## Second core: FreeRTOS is already running (2026-12-15)

The stock image boots FreeRTOS on the second C906 (700 MHz) from `fip.bin`; Linux talks to it through
the mailbox driver `/dev/cvi-rtos-cmdqu` (loaded at boot, `cvi_rtos_cmdqu_probe DONE` in dmesg).

- `duo-mbox/` = Rust (std-only) port of milkv-duo/duo-examples `mailbox-test`: 8-byte `cmdqu_t`
  {ip_id, cmd_id:7|block:1, mstime, param}, ioctls `SEND=0x40087201`, `SEND_WAIT=0x40087202`.
  `duo-mbox ping|on|off` sends `CMD_DUO_LED` (0x13) with LED_ON/OFF.
- FreeRTOS answers `SEND_WAIT` with param `0x4` (LED_DONE): **15.05 ms round trip**, steady
  (one 19.3 ms outlier in 7). The constant ~15 ms looks like a fixed wait/poll on one side, not
  work; not investigated.
- Running our own code there means rebuilding FreeRTOS from milkv-duo/duo-buildroot-sdk
  (`freertos/`, ~1.1 GB repo) and replacing `fip.bin` on the SD's FAT partition.
- SDK: sparse clone in `sdk/` (gitignored), **tag v1.1.4** (matches the image), folders `build freertos
  device fsbl` (~150 MB). FreeRTOS build = `freertos/cvitek/build_cv180x.sh` (cmake + Ninja,
  needs bare-metal `riscv64-unknown-elf-gcc`, from milkv-duo/host-tools `gcc/riscv64-elf-x86_64`).
- `fip/fip-stock-v1.1.4.bin` = copy of the card's `/boot/fip.bin` (md5 8c567b5e...), the restore copy.
  Layout: DDR_PARAM 8 KB, BLCP_2ND (FreeRTOS, "CVIRTOS Build Date Nov 22 2024") 13.8 KB, runs at
  0x83f40000 (top of RAM); MONITOR (OpenSBI) 108 KB; LOADER_2ND (U-Boot) 126.5 KB.
- **Use the v1.1.4 fiptool, not develop's**: develop's has DDR_PARAM packing commented out and drops
  8 KB. With v1.1.4's, `fiptool.py genfip --OLD_FIP stock.bin [--BLCP_2ND new.bin] out.bin`
  repacks **byte-identical** (checked with the extracted BLCP_2ND put back). `tools/fipinfo.py` extracts parts.
- **Build works** (2026-12-15): `tools/build-rtos.sh` (bare-metal T-Head GCC V2.0.3 10.2 from host-tools
  `gcc/riscv64-elf-x86_64`, 654 MB; Unix Makefiles instead of Ninja; `.config` = board defconfig +
  CONFIG_BOARD; memory map generated from the board's `memmap.py`; needs `DDR_64MB_SIZE=y`,
  `PROJECT_FULLNAME=cv1800b_milkv_duo_sd`). Unmodified source gives 13,480 bytes that match the card's
  BLCP_2ND except 11 bytes, all in the build date/time string: a reproducible vendor build.
- Tick rate 200 Hz (5 ms). The steady 15.05 ms mailbox round trip is 3 ticks: plausibly tick-bound, not measured.
- Demo patch `fip/rtos-ticks.patch`: `CMD_TEST_B` (0x11, stock: "nothing to do") replies with
  `xTaskGetTickCount()`. `duo-mbox ticks` reads it twice 1 s apart. Stock firmware: `0 -> 0`.
  Packed as `fip/fip-ticks.bin` (md5 7d02d20c...): same size; only param2 header (0xca08-0xca21) and
  the BLCP_2ND area (0xfa00-0x13000) differ; DDR_PARAM, MONITOR, LOADER_2ND byte-identical.
- **Flashed 2026-12-15**: copied over `/boot/fip.bin` from the Duo itself (md5 verified),
  rebooted: Linux, USB, metrics all came back. `duo-mbox ticks` -> `200` and `202 ticks in 1 s`
  (the +2 is the ~15 ms mailbox wait inside the second), FreeRTOS up ~76 s when Linux was up ~66 s.
  LED command still answers. **The card now runs our FreeRTOS build.**
  Restore: copy `fip/fip-stock-v1.1.4.bin` to `/boot/fip.bin` (from Linux), or to the FAT partition in a card reader.
- `tools/talk.py` now writes raw bytes (the pre-U-Boot garbage crashed it under Windows cp1252).

### LED blink from the second core vs Linux (2026-12-15)

`fip/fip-blink.bin` (md5 fa00a6b8..., patch `fip/rtos-ticks-blink.patch`, 14,248-byte FreeRTOS, +512 B fip;
DDR/OpenSBI/U-Boot byte-identical) flashed; booted fine (`logs/2026-12-15-boot-fip-blink.txt`).
New task `BLINK` (prio idle+6): `vTaskDelayUntil` toggles GPIO 0x03022000 bit 24 (read-modify-write).
Mailbox `CMD_TEST_C` (0x12): param = half-period ms (0 = stop), reply = toggles so far. `duo-mbox blink 500`.
Linux's `blink.sh` (S99user subshell) must be stopped first, or both drive the LED; it returns on reboot,
and FreeRTOS only blinks when told to.

`duo-edges SECS` (Rust, read-only `/dev/mem` mmap of the GPIO data register, ~1 M polls/s) timestamps edges.
Asked for 500 ms in all cases; "loaded" = two `yes > /dev/null` I started and stopped:

| Driver | Load | Mean | Std dev | Range |
|---|---|---|---|---|
| Linux `blink.sh` | idle | 516.0 ms | 0.28 ms | 515.6-517.5 |
| Linux `blink.sh` | loaded | 532.6 ms | 9.3 ms | 516.3-551.7 |
| FreeRTOS | idle | 500.000 ms | <0.001 ms | 499.999-500.001 |
| FreeRTOS | loaded | 500.000 ms | 4.9 ms | 491.8-508.3 |

- The point: FreeRTOS's average is **exact** under load; `blink.sh` runs 3 % slow idle (sleep + fork) and
  6.5 % slow loaded. Linux load can't touch the period because the blink runs on another core.
- The loaded FreeRTOS spread is most likely **the measuring side**: the sampler shares Linux's only core
  with the hogs (polls fell from ~1 M/s to 250 k/s), long intervals pair with short ones summing to 1000 ms,
  and the mean stays exact. Not proven: needs an outside instrument (logic analyzer) to settle.
- One idle FreeRTOS run later showed 0.21 ms sd at half the poll rate; the first idle run was the clean one.

## U-Boot (2026-12-15, over the CH340G console)

Stopped autoboot (`bootdelay=1`, any key) after a `reboot`; prompt is `cv180x_c906#`.
Logs: `logs/2026-12-15-uboot.txt` (version, printenv, help, partitions), `logs/2026-12-15-linux-boot.txt`.
`tools/uboot-stop.py` reboots and spams keys to catch the prompt (its prompt regex misses
`cv180x_c906#  <INTERRUPT>`; it stops U-Boot fine, then send commands with `tools/talk.py`).

- U-Boot 2021.10, built 2024-11-22 with the same Xuantie GCC 10.2 (V2.6.1) as the kernel.
- `bootcmd=run sdboot`: `fatload mmc 0 0x81400000 boot.sd`, then `bootm ...#config-cv1800b_milkv_duo_sd`.
  `boot.sd` (2.9 MB) is a FIT image: kernel (crc32) + device tree (sha256). FAT also holds `fip.bin`
  (318 KB: first-stage loader, OpenSBI, U-Boot).
- **No `boot` command** in this build; resume with `run bootcmd`.
- Kernel args come from env: `root=/dev/mmcblk0p2 rootwait rw console=ttyS0,115200 earlycon=sbi riscv.fwsz=0x80000 loglevel=9`.
- Env is **not saved anywhere** ("Loading Environment from <NULL>"): `setenv` lasts until reset, so
  experiments here can't brick boot. Persistent changes would mean rebuilding `fip.bin`.
- U-Boot also uses a random MAC for eth0 each boot (same story as Linux; see S39ethmac).
- **Danger: `efusew` / `efusew_word` are present** and write one-time fuses. Never run them.
- OpenSBI reports implementation 1, version 0x9 (0.9); kernel sees ISA `acdfimsuv`.
- RAM: U-Boot sees 63.3 MiB; Linux gets 28.8 MB of 64.8 MB, 26 MiB goes to the ION region (camera/video
  buffers), the rest kernel + reserved.
- SD (32 GB): p1 FAT 64 MB, p2 ext root **768 MB**; ~28 GB unused. Could be grown later (resize2fs) if needed.
- Lines before U-Boot's banner come out as garbage at 115200 (an earlier boot stage, not decoded).

## Serial console via CH340G adapter (2026-12-15) - two-way, works

CH340G USB-UART board, jumper on **3V3**, shows up as **COM7** (driver built into Windows).
Wiring (Duo underside, USB-C right, row nearest you): adapter **TXD -> GP13** (4th from left),
**RXD -> GP12** (5th), **GND -> GND** (3rd); adapter VCC unconnected.

- Console is 115200 8N1 and drops straight into a **root shell, no login** (`tty` = `/dev/console`).
  Anyone with three wires on the board is root; fine on a desk, worth knowing.
- `tools/talk.py PORT SECS "cmd" ...` (pyserial, run with Thonny's python.exe on Windows) sends lines
  and prints the reply, e.g. `talk.py COM7 2 "uname -a"`.
- No freezes like the Pro Micro: COM7 opens fine with the Duo already talking.
- The Duo dropped off USB once right after wiring (cause not found; likely a wire touching the
  wrong pin while being placed). Wire it while it runs, GND first; it was stable afterwards.

## Serial console via Arduino Leonardo (2026-12-14)

The DAPLink ("YM 580") has no TX/RX pins, so an **Arduino Leonardo** (COM5,
USB 2341:8036) acts as the USB-serial bridge. Sketch: `duo-serial-bridge/duo-serial-bridge.ino`
(USB CDC <-> Serial1 at 115200).

- Toolchain: Windows arduino-cli 1.6.0 at (Windows build)
  (WSL can't see COM ports). Uses the existing AVR core 1.8.6 in `%LOCALAPPDATA%\Arduino15`.
- Build/flash (sketch copied to a Windows path first):
  `arduino-cli.exe compile --fqbn arduino:avr:leonardo <dir>` then
  `arduino-cli.exe upload --verify -p COM5 --fqbn arduino:avr:leonardo <dir>`
- **Voltage:** Leonardo is 5 V, Duo is 3.3 V.
  - Duo TX (pin 16) -> Leonardo pin 0: direct.
  - Leonardo pin 1 -> 1 kΩ -> Duo RX (pin 17); Duo RX -> 2 kΩ -> GND. Never direct.
  - GND (pin 18) -> GND. Arduino 5V/3V3 unconnected.
  - Receive-only (Duo TX + GND) is enough to watch boot.

### What worked (2026-12-14)

- The board is a **Pro Micro** clone (32U4, reports as Leonardo). Pins along the USB edge:
  TXO, RXI, GND, GND. Duo GP12 -> **RXI**, Duo GND -> GND. Receive-only, no resistors.
- Duo pins on the underside (USB-C on the right, row nearest you, from the left):
  GP15, GP14, **GND**, GP13 (RX), **GP12 (TX)**. The other row has RUN / 3V3_EN: touching
  those stopped the board. `duo-pinmux -r GP12` confirms UART0_TX.
- **Back-powering:** with the TX wire on, an unplugged Duo never fully turns off (Arduino
  pin leaks into it) and won't boot. Connect the wire only while the Duo runs; capture boot
  with `reboot` over SSH.
- **COM5 hangs on open** if serial data arrives before the PC opens the port (Windows usbser
  + 32U4). Open first (`duo-serial-bridge/capture.py`, run with Thonny's Python, which has
  pyserial), then connect the wire. A replug clears a hung port.
- Sketch must not call `if (Serial)` per byte: it delays 10 ms and drops most of the boot.
  `Serial.availableForWrite()` only. arduino-cli `monitor` timed out; pyserial works.
- Full boot log: `logs/2026-12-14-boot.log` (OpenSBI v0.9 -> U-Boot 2021.10 -> Linux 5.10.4).
- **Random MAC every boot:** U-Boot and the kernel both log "using random MAC address"
  (<fixed MAC> earlier, <random MAC> now). DHCP saw a new device each boot.

## Ethernet on the expansion board: works (2026-12-14)

- Tested with `/etc/init.d/S95netdiag` (removed 2026-12-14 once solved) (logs eth0 state every 15 s for 3 min after boot
  to `/root/netdiag.log`; no USB or serial needed on the board). Result: link up 100/Full
  at 4.9 s, DHCP lease (600 s) at 12 s, gateway, IPv6 too.
- The earlier failure wasn't reproduced. Likely the Duo wasn't fully seated on the board.
- **Fixed MAC:** `/etc/init.d/S39ethmac` sets eth0 to <fixed MAC> before dhcpcd
  (no fw_setenv on this image). Remove the file to undo.
- Not done: a DHCP reservation for that MAC. Without it the address can change.
- Harmless quirk: dhcpcd logs "carrier acquired" then "carrier lost" at 2 s even without
  a cable.

## Vector tests: RVV 0.7.1 by hand (2026-12-14)

`duo-vector/`: Rust, same cross-compile setup as duo-metrics. No toolchain here emits the
C906's draft vector ISA (rustc/LLVM no; Ubuntu 22.04 GCC 11 / binutils 2.38 too old), so
every vector instruction is a hand-encoded `.word` built by `const fn` encoders.
Output: `logs/2026-12-14-duo-vector.txt`.

- **VLEN = 128 bits** (e32 m1 -> vl 4, e32 m8 -> vl 32). `vlenb` (0xc22) reads 16 even though
  0.7.1 never defined it, so it can fool 1.0 detection; `vcsr` (0x00f, 1.0 only) raises SIGILL.
- **vtype layout differs:** 0.7.1 has vsew in bits [4:2], vlmul [1:0]; RVV 1.0 has vsew
  [5:3], vlmul [2:0]. A 1.0 `vsetvli e32,m1` (vtype 0x10) reads as SEW=128 on the C906:
  `vill` set, vl = 0, no trap. A normal strip-mining loop would spin forever.
- **Tail elements are zeroed** (checked: vl=2 op on 4 lanes -> [x, x, 0, 0]). So
  accumulate-across-iterations kernels must use whole VLMAX chunks.
- Same encodings as 1.0 for: unit-stride `vle.v`/`vse.v` (width 111 = SEW), `vadd.vv`,
  `vfmacc.vv`, `vmv.v.i`, `vfredsum.vs`, `vsetvli` field positions.
- Correct vs scalar (exact), 0 wrong in 2000 repeats: the vendor kernel saves vector state.
- Speed, n=4096 (L1-resident), 1 GHz core: dot f32 238 -> 1520-1660 MFLOP/s (**6.4-7.0x** over two runs, e32 m4);
  add i32 69 -> 266 Mop/s (3.9x, e32 m1).
- Next options: vendor Xuantie GCC (`-march=rv64gcv0p7_xthead`, big download) to compare
  compiler output with the hand-written kernels; GCC >= 14 has `xtheadvector` upstream.

## Vendor GCC comparison (2026-12-14)

Toolchain: Xuantie GCC 10.2 (V2.6.1, the one that built the image), from Milk-V's
`host-tools` repo, sparse partial clone of `gcc/riscv64-linux-musl-x86_64` only:
`toolchain/host-tools/` (git-ignored; ~110 MB download, 815 MB on disk; delete to remove).
Code: `duo-vector/c/` (`build.sh`, `vec.c`; `-DUSE_INTRIN` for the intrinsics build).
Output: `logs/2026-12-14-vendor-gcc.txt`.

| Build (n=4096, 20k reps) | dot f32 MFLOP/s | add i32 Mop/s |
|---|---|---|
| C `-march=rv64gc` | 273 | 104 |
| C `-march=rv64gcv0p7_xthead -O3 -ffast-math` (auto-vectorize) | 277 | 138 |
| C vendor intrinsics (`riscv_vector.h`) | 1518 | 275 |
| Rust, hand-encoded `.word`s | 1655 | 266 |

- **No auto-vectorization** in this GCC, even with `-ffast-math` and `-mrvv-vector-bits=128`:
  zero vector instructions. Vector code needs intrinsics (or hand-written asm).
- The xthead `-march` still helps scalar code: GCC uses T-Head's indexed loads (`flrw`,
  XTheadFMemIdx) -> add i32 104 -> 138 Mop/s with no vector instructions.
- Intrinsics vs hand-encoded: same speed class. GCC re-issues `vsetvli` and recomputes
  addresses each iteration; the hand-written loop keeps vl fixed -> ~9 % faster dot.
- Intrinsic names follow the newer naming (`vfredusum_vs_f32m4_f32m1`) but emit 0.7.1's
  `vfredsum.vs`.
- **Encoding check:** GCC's output matches the hand encodings bit for bit (`vsetvli ...
  e32,m4` imm 0xa, `vle.v` 0x02.87, `vfmacc.vv` 0xb2..., `vfredsum.vs` 0x06...).
  T-Head's objdump decodes GCC's binary as 0.7.1 (its ELF attributes say v0p7) but the
  Rust binary as RVV 1.0: same words shown as `e16,m4` and `vle64.v`. The bits are
  identical; the meaning depends on which spec you assume.
