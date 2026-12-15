# Working on this repo

Experiments on an original Milk-V Duo (CV1800B, 64 MB): Linux on one C906 core, our FreeRTOS on the other.
Guides in `docs/`, raw measurements in `docs/log.md` and `logs/`.

## Build
- Rust tools: `cd <crate> && cargo build --release` → `target/riscv64gc-unknown-linux-musl/release/<name>`.
  Std-only; static via `.cargo/config.toml` (`rust-lld`, `+crt-static`). Don't add crates without a reason:
  the board has 28 MB of RAM for Linux.
- Deploy: `ssh root@192.168.42.1 'cat > /root/X && chmod +x /root/X' < target/.../X` (no sftp on the board).
- FreeRTOS: SDK sparse clone at tag **v1.1.4** in `sdk/`, bare-metal T-Head GCC in `toolchain/host-tools/`
  (both git-ignored); `git -C sdk apply ../fip/<latest>.patch`, then `tools/build-rtos.sh`.
- Pack: v1.1.4's `fiptool.py genfip --OLD_FIP <stock fip.bin> --BLCP_2ND cvirtos.bin out.bin`, then
  `tools/fipinfo.py` must show DDR_PARAM, MONITOR and LOADER_2ND byte-identical to stock.

## Hard rules
- **Keep a copy of the stock `/boot/fip.bin` before flashing anything.** Restore = copy it back.
- Never commit `fip/*.bin` or anything from `sdk/`/`toolchain/` (vendor binaries and sources).
- **Caches between the cores are not coherent.** Linux maps shared memory with `/dev/mem` + O_SYNC only;
  FreeRTOS flushes after writing and invalidates before reading. A cached Linux mapping corrupts data.
- While FreeRTOS drives the SD card on SPI2, nothing on Linux may open `/dev/spidev0.0`.
- Pin 37 (3V3_EN) switches the board off. Wire with power off.
- In U-Boot, never run `efusew` or `efusew_word` (one-time fuses).
- The tape card's contents are raw blocks: `duo-tape format` wipes it.
- Numbers in the docs are measurements; re-measure rather than edit them.

## Layout
`duo-*/` Rust tools · `fip/*.patch` FreeRTOS changes (latest: `rtos-tape-spi-multi.patch`) ·
`tools/` build and serial scripts · `docs/` guides + diagrams (`docs/img/wiring.svg`).
