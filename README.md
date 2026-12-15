# Milk-V Duo experimentations

A few days with the original **Milk-V Duo** (Sophgo CV1800B: one 1 GHz C906 core running Linux, one
700 MHz C906 core running FreeRTOS, 64 MB RAM): from a blank SD card to SSH, a Rust metrics dashboard,
a serial console and U-Boot, rebuilding the second core's FreeRTOS, and finally a **tape-drive emulator**.
FreeRTOS is the drive, a microSD card on SPI is the tape (SIMH `.tap` format), and a Rust host on Linux
is the virtual tape library, in a terminal and in the browser.

![Web tape library](docs/img/duo-tape-web.gif)

> **A note on the design.** The tape drive is a demonstration of the two-core plumbing, not a recommended
> architecture: storage belongs on Linux, and the real-time core earns its place on timing-critical I/O.
> See [Is this a good architecture?](docs/tape-drive.md#is-this-a-good-architecture-honestly-no-its-a-demonstration)
> for why, a measured comparison with Linux driving the card itself, what a sensible split looks like, and
> better uses for the second core.

## Guides
1. [Bring-up](docs/bring-up.md): image, USB networking, SSH, Ethernet, Rust on the board
2. [Serial console and U-Boot](docs/serial-console.md): wiring, the boot chain, rescue shell
3. [The second core](docs/second-core.md): mailbox, rebuild FreeRTOS, pack, flash, restore
4. [The tape drive](docs/tape-drive.md): SD module, firmware, tape format, library, speed

[Wiring diagram](docs/img/wiring.svg) · [Engineering log](docs/log.md) (the raw notes, with every
measurement) · `logs/` (captured outputs)

```mermaid
flowchart LR
  subgraph Linux["Linux core"]
    A["duo-tape · duo-mbox · duo-metrics"]
  end
  subgraph RTOS["FreeRTOS core"]
    B["drive: tape layer + SD driver"]
  end
  A -- "mailbox + shared buffer" --> B
  B -- "SPI2" --> C[("microSD tape")]
```

## What's in the repo
| Path | What |
|---|---|
| `duo-metrics/` | Metrics in Prometheus format + dashboard on :8080 (CPU temp, memory, top, room sensor, FreeRTOS) |
| `duo-tape/` | Tape host: CLI, terminal library, web library on :8081, `.tap` tools |
| `duo-mbox/` | Linux ↔ FreeRTOS mailbox tool: ticks, blink, SD, shared-memory and timing tests |
| `duo-vector/` | RVV 0.7.1 vector tests: hand-encoded Rust and vendor-GCC C |
| `duo-sdbb/`, `duo-spibench/`, `duo-edges/` | Measurement tools: bit-banged SD, spidev benchmark, GPIO edge timer |
| `duo-sdlinux/` | The same SD card driven from Linux (spidev, multi-block), for the comparison with the drive |
| `duo-serial-bridge/` | Arduino sketch: USB-serial bridge for the console |
| `fip/*.patch` | Changes to the SDK's FreeRTOS, in build order; `rtos-tape-spi-multi.patch` is the latest |
| `tools/` | FreeRTOS build, boot-file inspection, serial-console scripts |

All Rust tools are std-only (no crates) and cross-compile with `cargo build --release` for
`riscv64gc-unknown-linux-musl`; each crate's `.cargo/config.toml` sets up static linking with `rust-lld`.

## Boot files are not included
The `fip/fip-*.bin` images named in the log are not in this repo: they contain the vendor's U-Boot,
OpenSBI and DDR setup. [The second-core guide](docs/second-core.md) shows how to rebuild one from
Milk-V's public SDK (tag v1.1.4) and these patches. Flashing is at your own risk; keep your stock
`fip.bin`.

## Licence
MIT for the code here (see `LICENSE`). The patches in `fip/` modify Milk-V/Sophgo SDK files, which keep
that SDK's terms.
