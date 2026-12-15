# 3. The second core: rebuild FreeRTOS and talk to it

The CV1800B has two C906 cores. The stock image already boots **FreeRTOS on the second one**, and Linux
talks to it through a mailbox driver, `/dev/cvi-rtos-cmdqu`. This guide rebuilds that FreeRTOS with our
changes, packs it into `fip.bin`, and flashes it, with a way back.

## How the two sides talk
```mermaid
flowchart LR
  subgraph L["Linux core, 1 GHz, 28 MB"]
    T["duo-mbox / duo-tape<br/>(Rust)"]
    D["/dev/cvi-rtos-cmdqu"]
    M["/dev/mem, O_SYNC mmap<br/>(uncached)"]
  end
  subgraph R["FreeRTOS core, 700 MHz"]
    H["mailbox handler<br/>(comm_main.c)"]
    B["16 KB shared buffer<br/>in FreeRTOS RAM"]
    G["GPIO / SPI2 / LED"]
  end
  T -- "8-byte command + reply" --> D --> H
  T -- "bulk data" --> M --> B
  H --> B
  H --> G
```
- A command is 8 bytes (`cmdqu_t`: ip_id, cmd_id, mstime, 32-bit param); `SEND_WAIT` returns FreeRTOS's reply
  in the same param. Our commands: `0x11` tick counter, `0x12` LED blink, `0x10` everything else
  (`param = op<<28 | ...`, documented at the top of the patch).
- Bulk data goes through a 16 KB buffer in FreeRTOS's memory, outside Linux's RAM. Its address changes
  between builds; the tools ask for it (op 1).
- **The two cores' caches are not coherent.** The rules that work: Linux maps the buffer through
  `/dev/mem` with **O_SYNC** (uncached here); FreeRTOS calls `flush_dcache_range` after writing and
  `inv_dcache_range` before reading. A normal cached Linux mapping gives stale data and later writes old
  lines back. Never use it.

## Build
1. **SDK**, sparse and at the image's tag:
   ```sh
   git clone --depth 1 --branch v1.1.4 --filter=blob:none --sparse \
     https://github.com/milkv-duo/duo-buildroot-sdk.git sdk
   git -C sdk sparse-checkout set build freertos fsbl device
   ```
2. **Compiler**: T-Head's bare-metal GCC, folder `gcc/riscv64-elf-x86_64` of `github.com/milkv-duo/host-tools`
   (sparse clone into `toolchain/host-tools/`, ~650 MB on disk).
3. **Patch and build**:
   ```sh
   git -C sdk apply ../fip/rtos-tape-spi-multi.patch
   tools/build-rtos.sh     # -> sdk/freertos/cvitek/install/bin/cvirtos.bin
   ```
   The script uses Make instead of Ninja and sets what the SDK's full build would (`DDR_64MB_SIZE=y`,
   board defconfig, memory map). Built unmodified, it reproduces the card's FreeRTOS except the build date.

## Pack and check
```sh
scp root@192.168.42.1:/boot/fip.bin fip/fip-stock.bin        # keep this: it's your way back
python3 -I sdk/fsbl/plat/cv180x/fiptool.py genfip --OLD_FIP fip/fip-stock.bin \
  --BLCP_2ND sdk/freertos/cvitek/install/bin/cvirtos.bin fip/fip-new.bin
python3 -I tools/fipinfo.py sdk/fsbl/plat/cv180x fip/fip-new.bin fip/parts-new
```
Compare the parts with the stock file's: DDR_PARAM, MONITOR and LOADER_2ND must be byte-identical, and
BLCP_2ND must be your image plus zero padding. **Use v1.1.4's `fiptool.py`**: newer versions silently drop
the 8 KB DDR_PARAM block, and that file would most likely not boot.

## Flash and restore
```sh
ssh root@192.168.42.1 'cat > /tmp/fip.bin && md5sum /tmp/fip.bin' < fip/fip-new.bin
ssh root@192.168.42.1 'cp /tmp/fip.bin /boot/fip.bin && sync && md5sum /boot/fip.bin && reboot'
```
Watch the boot on the [serial console](serial-console.md). To go back, copy the stock file over
`/boot/fip.bin` the same way, or onto the FAT partition with a card reader if Linux no longer boots.

## Try it
```sh
duo-mbox ticks        # stock firmware: 0 -> 0; ours: ~200 ticks per second (200 Hz tick)
duo-mbox blink 500    # LED toggled by FreeRTOS every 500 ms
duo-mbox probe        # cycles per register access (GPIO bank 373 ns, SPI controller 74 ns, RAM 6 ns)
```
Stop Linux's own blink first (`/mnt/system/blink.sh`), or both drive the LED.

Measured with `duo-edges` (Linux sampling the GPIO register), 500 ms asked for:

| Who blinks | Linux idle | Linux loaded |
|---|---|---|
| Linux `blink.sh` | 516.0 ms ± 0.28 | 532.6 ms ± 9.3 |
| FreeRTOS | 500.000 ms | 500.000 ms mean (± 4.9, most likely the sampler sharing Linux's core) |

Next: [the tape drive](tape-drive.md).
