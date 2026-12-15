# 4. The tape drive: FreeRTOS as drive, microSD as tape, Linux as library

A reconstruction, on a tiny RISC-V board, of a 2004 project: emulating a Pertec-style tape drive for an old
telephone switch. The split is the same as then: the timing-critical drive on real-time code, the files and
the UI on Linux.

```mermaid
flowchart TB
  subgraph Linux["Linux core: duo-tape (Rust)"]
    LIB["library: .tap files in /root/tapes"]
    UI["terminal UI (duo-tape lib)<br/>web UI :8081 (duo-tape web)"]
    CLI["CLI: load, rewind, write, read,<br/>mount, export, dir, bench"]
  end
  subgraph RTOS["FreeRTOS core: the drive"]
    TAPE["tape layer: records, tape marks,<br/>BOT/EOT, simulated reel and rewind"]
    SD["SD driver: init bit-banged,<br/>data on SPI2 hardware, multi-block"]
  end
  CARD[("microSD in SPI module:<br/>DUOTAPE1 header + SIMH .tap stream")]
  UI --> CLI
  LIB <--> CLI
  CLI -- "mailbox + 16 KB shared buffer" --> TAPE
  TAPE --> SD --> CARD
```

## Hardware
- **Catalex MicroSD Card Adapter v1.0** (or similar). It has an AMS1117-3.3 regulator, so **VCC must be
  5 V (VBUS)**; its 74LVC125 buffer makes the signals safe for the Duo's 3.3 V pins.
- A second microSD card for the tape. **It gets wiped**: the tape is raw blocks, not files.

| Module | Duo | Pin |
|---|---|---|
| GND | GND | 8 |
| SCK | GP6 | 9 |
| MOSI | GP7 | 10 |
| MISO | GP8 | 11 |
| CS | GP9 | 12 |
| VCC | **VBUS (5 V)** | 40 |

See the [wiring diagram](img/wiring.svg). Pin 37, **3V3_EN, is an off switch**: a wire there stops the board.
Wire with everything unplugged.

**Check the wiring from Linux before any firmware work.** GP6–9 are Linux's `/dev/spidev0.0` at boot, so
`duo-spibench` (read-only) can set the card up and read blocks at rising clocks. Here: correct to 16 MHz,
garbage at 24 MHz on jumper wires.

## Firmware
Flash a FreeRTOS built with `fip/rtos-tape-spi-multi.patch` ([second-core guide](second-core.md)). It:
- sets the card up bit-banged under 400 kHz (as SD requires), then moves SCK/MOSI/MISO to the SPI2
  controller; **chip-select stays a GPIO**, because the controller drops its own whenever its FIFO empties;
- reads and writes whole-block runs with one multi-block command (CMD18 / CMD25);
- sets the card up again by itself after any error.

While FreeRTOS uses the controller, **don't open `/dev/spidev0.0` from Linux.**

## Tape format
Block 0 holds a `DUOTAPE1` header; the tape stream starts at block 2048 in **SIMH `.tap`** format, the same
format emulators use, so a library file and the card are the same bytes:

```mermaid
flowchart LR
  A["len (32-bit LE)"] --> B["record data<br/>(padded to even)"] --> C["len again"] --> D["next record ..."]
  D --> TM["0 = tape mark"] --> E["0xFFFFFFFF = end of medium<br/>(rewritten after every write)"]
```
The drive pretends to be a 2400 ft reel at 1600 bpi (end-of-tape past ~46 MB) and rewinds at 300 inches per
second, showing BUSY meanwhile. Records are 1 byte to 16 KB (the shared buffer).

## One record write, end to end
```mermaid
sequenceDiagram
  participant H as duo-tape (Linux)
  participant B as shared buffer
  participant D as FreeRTOS drive
  participant C as SD card
  H->>B: copy record (uncached mapping)
  H->>D: mailbox: tape write, length
  D->>B: invalidate cache, read record
  D->>C: length word (block cache)
  D->>C: whole blocks: one CMD25
  D->>C: partial block, length again, end-of-medium marker
  D-->>H: reply: flags (READY, BOT, EOT, ERR...) + length
```

## Using it
On the Duo, with `duo-tape` in `/root`:
```sh
duo-tape load                 # set the card up, go to load point
duo-tape format YES           # first time only: writes the header, empties the tape
duo-tape write A.bin 16384    # file as 16 KB records + tape mark
duo-tape rewind
duo-tape dir                  # files, record counts, sizes
duo-tape read A.out
duo-tape mktap t.tap f1 f2    # build a library tape on Linux, no drive needed
duo-tape mount t.tap          # write a library tape onto the drive
duo-tape export back.tap      # read the drive back into a library file
duo-tape lib /root/tapes      # terminal library
duo-tape web /root/tapes 8081 # web library (no auth: keep it on USB or a trusted LAN)
duo-tape speed 16             # SPI divider: 187.5 MHz / 16 = 11.7 MHz (0 = bit-banging)
duo-tape bench                # read speed at several clocks
```

## Speed, as it improved
| Step | Read | Write (16 KB records) | Mount a 1.1 MB tape |
|---|---|---|---|
| Bit-banged GPIO | 83 KB/s | 55 KB/s | 20.4 s |
| SPI2 controller, 11.7 MHz | 745 KB/s | 280 KB/s | 5–7 s |
| + multi-block commands | 991 KB/s | 731 KB/s | 3.4 s |

Bit-banging tops out near 110 KB/s: each access to the always-on GPIO bank takes 373 ns, and a bit needs three.
At 18.75 MHz reads reach 1.4 MB/s; 23.4 MHz fails on this wiring. Every figure was checked with matching md5s.

## Is this a good architecture? Honestly: no, it's a demonstration

The tape drive works, and every number above is measured, but as a storage design it puts the work on the
wrong core:

- **Linux should own the SD card.** It already has drivers for an SPI-wired card (`mmc_spi` makes it a normal
  block device), plus caching and filesystems. Driving the card from FreeRTOS and handing blocks over adds work
  and adds nothing.
- **Every record crosses the cores twice:** a mailbox request and a copy through a 16 KB buffer that Linux must
  map uncached. That means slow memory access, a 16 KB record limit, and a wait per record instead of a stream.
- **The real-time core has no real-time job here.** Nothing outside the board needs exact timing; the reel and
  rewind timing is simulated, and Linux could fake it with a timer just as well.
- **The SPI link is the bottleneck anyway** (~1 MB/s on jumper wires), so moving the card wouldn't change speed
  much; it would remove copies and complexity.

**Where the split would be right:** in the original 2004 setup, the timing-critical part was the **wire interface
to the host**, the strobes and handshakes of a Pertec-style parallel bus, which must be answered within
microseconds. A sensible version on this board:

```mermaid
flowchart LR
  HOST["host machine<br/>(parallel tape bus)"] <-- "GPIO, strobes answered in µs" --> RT
  subgraph Duo
    RT["FreeRTOS: bus interface,<br/>timing, status lines"]
    RING["ring buffer in shared memory<br/>(filled ahead, flushed/invalidated)"]
    LX["Linux: .tap files, library,<br/>UI, network, SD card"]
    RT <--> RING <--> LX
    LX -. "mailbox: load, rewind, buffer low" .-> RT
  end
```

FreeRTOS never waits for Linux in the middle of a transfer, and the mailbox only carries control. What carries
over from this repo unchanged: the mailbox tool, the shared buffer and its cache rules, the build and flash
procedure, and the measurements.

### Measured: Linux owning the card instead
To check the claim above, `duo-sdlinux` drives the **same card, same wires, same SPI2 controller** from Linux
user space (spidev, CS as a GPIO, multi-block commands), writing far past the tape area. This kernel has no
`mmc_spi` driver, so a kernel-side driver is untested. Hand the pins over and back:

```sh
duo-tape speed 0                                   # FreeRTOS lets go of the pins
for p in GP6/SPI2_SCK GP7/SPI2_SDO GP8/SPI2_SDI; do duo-pinmux -w $p; done
duo-sdlinux 11718750 3000000 128 write B8.bin      # HZ LBA BLOCKS_PER_COMMAND write FILE
duo-sdlinux 11718750 3000000 128 read B8.out 8388608
echo 370 > /sys/class/gpio/unexport; duo-tape speed 16; duo-tape load   # back to FreeRTOS
```

8 MB random file, identical checksums in every run (`logs/2026-12-15-linux-owns-sd.txt`):

| Who drives the card | Clock | Write | Read | Linux CPU write / read |
|---|---|---|---|---|
| Linux, spidev | 11.72 MHz | 716 KB/s | 823 KB/s | 30 % / 27 % |
| FreeRTOS drive | 11.72 MHz | 712 KB/s | 671 KB/s | ~7 % / ~17 % |
| Linux, spidev | 18.75 MHz | 1,019 KB/s | 1,189 KB/s | 46 % / 39 % |
| FreeRTOS drive | 18.75 MHz | 774 KB/s | 855 KB/s | ~7 % / ~22 % |

- **Throughput:** Linux matches the drive at 11.7 MHz and pulls ahead at 18.75 MHz. It moves 64 KB per
  command with no mailbox round trip and no uncached copy; the drive pays both on every 16 KB record.
- **Cost:** Linux's only core is 25–46 % busy doing it. With FreeRTOS doing the work, Linux sits at ~7 % on
  writes and 17–22 % on reads (the copy out of the uncached buffer).
- So the honest summary: **for storage, Linux should own the card**; the second core's real value here is
  taking load off Linux, which matters only if Linux has other work. A kernel driver would likely cut the CPU
  cost further; not measured.

### Good jobs for the second core
Work where **timing matters more than throughput**, or that must keep running whatever Linux is doing:
- **Emulating or bridging timing-critical buses:** old parallel interfaces (tape, printer, instrument buses),
  RS-485 protocols with strict inter-frame gaps, bit-banged protocols with tight timing (addressable LEDs).
- **Control loops and motion:** steppers, motors, PWM that must not jitter when Linux is busy
  (compare the LED blink: exact under load from FreeRTOS, 6.5 % slow from Linux).
- **Fixed-rate sampling:** reading a sensor or ADC at an exact rate into a buffer that Linux collects in bulk.
- **A supervisor:** a watchdog or safe-state controller that keeps working if Linux hangs or reboots.
- **Fast response at power-on:** FreeRTOS is up before Linux has finished booting.

Bulk storage, networking, files and UIs belong on Linux.
