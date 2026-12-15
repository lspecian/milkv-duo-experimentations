# 1. Bring-up: from a blank card to SSH

What you need: an original Milk-V Duo (CV1800B, 64 MB; not the 256M or S), a microSD card, a USB-C
data cable, a PC. Everything here was done from Windows 11 + WSL2; Linux hosts work the same way.

## Flash the image
1. Download `milkv-duo-sd-v1.1.4.img.zip` from the **v1.1.4** release of
   `github.com/milkv-duo/duo-buildroot-sdk` (not the `duo256m`, `duos` or `arduino-` files).
   The release publishes no checksum; the zip I used was 71,229,335 bytes, SHA256
   `271A24958E637F7101CA93F10A57A3A8F1AFA9F100710462CD689C795BC01E4A`.
2. Write it to the card with balenaEtcher (or `dd`). Only ~1 GB of the card gets partitioned.
3. The slot is on the underside, at the end opposite the USB-C port.

## First boot over USB
1. Plug the Duo **alone** (not on the expansion board) into the PC. Red LED = power; blue blinking = Linux is up.
2. The board presents itself as a USB network adapter (NCM; Windows 11 binds "UsbNcm Host Device" by itself).
   The PC gets an address from the board; the board is **192.168.42.1**.
3. `ssh root@192.168.42.1` with the image's default password (see Milk-V's docs).

From WSL2 in NAT mode this works too: traffic is routed through Windows.

## Gotchas
- **Some USB 3 hubs fail** with "Device Descriptor Request Failed" (here: a VIA hub, VID 2109). Use another port.
- **On the expansion board, USB networking can't work:** the Duo's USB goes to the board's hub.
- **`ssh-copy-id` writes `/etc/dropbear/authorized_keys`, but this dropbear reads `~/.ssh/authorized_keys`.** Fix on the board:
  ```sh
  mkdir -p /root/.ssh && chmod 700 /root/.ssh
  cat /etc/dropbear/authorized_keys >> /root/.ssh/authorized_keys && chmod 600 /root/.ssh/authorized_keys
  ```
- **Load average ~3.0 at idle** is three camera-ISP kernel threads sleeping in D state (no camera attached),
  not CPU use.
- BusyBox userland: `ip` has no `-br`.

## Ethernet (expansion board)
Works: 100/Full link and a DHCP lease within ~12 s of boot. The MAC is **random on every boot**, so the
LAN sees a new device each time. Pin it with a tiny init script run before dhcpcd:
```sh
# /etc/init.d/S39ethmac
#!/bin/sh
[ "$1" = start ] && ip link set eth0 address <your-fixed-locally-administered-MAC>
```
(No `fw_setenv` on this image.) If Ethernet seems dead, reseat the Duo on the board first.

## Growing the root filesystem (careful)
`sfdisk -N 2` can extend partition 2 to the card's end (keep the start sector; save `sfdisk -d` first).
**Online `resize2fs` hung the board** (28 MB of RAM); after a power cycle the filesystem was stuck half-grown.
It was repaired from U-Boot with a read-only root and `init=/bin/sh`, then `e2fsck -fy` (see
[serial-console.md](serial-console.md) and the log). Better: grow it offline in a card reader.

## Rust on the board
```sh
rustup target add riscv64gc-unknown-linux-musl
cd duo-metrics && cargo build --release
ssh root@192.168.42.1 'cat > /root/duo-metrics && chmod +x /root/duo-metrics' \
  < target/riscv64gc-unknown-linux-musl/release/duo-metrics
```
No C cross-compiler needed: each crate's `.cargo/config.toml` links with `rust-lld` and `+crt-static`.
Static on purpose: the image's musl loader is a T-Head-specific name, so a normal dynamic binary won't start.
`duo-metrics` then serves `/metrics` and a dashboard on http://192.168.42.1:8080/.

Next: [serial console and U-Boot](serial-console.md).
