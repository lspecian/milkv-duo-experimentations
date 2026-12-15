# 2. Serial console and U-Boot

The console is how you see the boot, recover from a bad change, and stop in U-Boot. You need a
**3.3 V** USB-UART adapter (here a CH340G board with its jumper on 3V3).

## Wiring
See [the wiring diagram](img/wiring.svg). Pin numbers follow the Raspberry Pi Pico layout the Duo uses
(pin 1 = GP0, next to the USB-C).

| Adapter | Duo | Pin |
|---|---|---|
| RXD | GP12 (UART0 TX) | 16 |
| TXD | GP13 (UART0 RX) | 17 |
| GND | GND | 18 |
| VCC | not connected | |

- Wire with **everything unplugged**, then plug in the Duo first and the adapter second. An adapter
  powered from the PC can feed the unpowered Duo through its TXD pin, and then the Duo doesn't start cleanly.
- 115200 8N1. The console opens **straight into a root shell, no login**: anyone with three wires is root.
- On Windows (WSL can't see COM ports) `tools/talk.py PORT SECS "cmd" ...` sends lines and prints replies;
  it needs pyserial (Thonny's bundled Python has it). Example: `talk.py COM7 2 "uname -a"`.
- No 3.3 V adapter? A 5 V Arduino (Leonardo / Pro Micro) works as a bridge with
  `duo-serial-bridge/duo-serial-bridge.ino`, but only through a divider (1 kΩ / 2 kΩ) on the Duo's RX,
  never direct. Receive-only (Duo TX + GND) is enough to watch a boot.

## Stopping in U-Boot
`tools/uboot-stop.py PORT` reboots the board and sends keys during the 1 s `bootdelay`; the prompt is
`cv180x_c906#`. What's useful there:

- `printenv`, `version`, `mmc info`, `help`.
- **There is no `boot` command**: continue with `run bootcmd`.
- The environment is **not saved anywhere**: `setenv` lasts until reset, so experiments can't break booting.
- Kernel arguments come from the `root` variable, e.g. a read-only rescue shell:
  ```
  setenv root root=/dev/mmcblk0p2 rootwait ro init=/bin/sh
  run bootcmd
  ```
  (This is how the half-grown filesystem was repaired with `e2fsck -fy`.)
- **Never run `efusew` or `efusew_word`.** They are in this build and write one-time fuses.

## The boot chain
```mermaid
flowchart LR
  ROM[Boot ROM] --> FSBL["fip.bin: first-stage loader<br/>+ DDR_PARAM (memory setup)"]
  FSBL --> RTOS["BLCP_2ND: FreeRTOS<br/>second C906, 700 MHz"]
  FSBL --> SBI["MONITOR: OpenSBI 0.9"]
  SBI --> UB["LOADER_2ND: U-Boot 2021.10"]
  UB --> FIT["boot.sd (FIT):<br/>Linux 5.10 + device tree"]
  FIT --> ROOT["/dev/mmcblk0p2<br/>Buildroot root fs"]
  style RTOS fill:#fde68a,stroke:#92400e,color:#111827
```
Both `fip.bin` and `boot.sd` sit on the card's FAT partition (`/boot` on Linux). Only the highlighted part,
BLCP_2ND, gets replaced in the [second-core guide](second-core.md).

Lines printed before U-Boot's banner come out as garbage at 115200 (an earlier stage, not decoded).
