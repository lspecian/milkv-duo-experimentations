// Read-only SD-over-SPI benchmark through Linux's spidev on the SPI2 hardware (DesignWare SSI,
// 187.5 MHz input clock). The card was already put in SPI mode by FreeRTOS, so this only sends CMD17.
// Usage: duo-spibench HZ [LBA] [N]   -> reads N blocks from LBA, prints speed and a checksum.
use std::os::raw::{c_int, c_ulong};
use std::{fs::OpenOptions, os::fd::AsRawFd, time::Instant};
extern "C" { fn ioctl(fd: c_int, req: c_ulong, ...) -> c_int; }
#[repr(C)] #[derive(Default)]
struct Xfer { tx: u64, rx: u64, len: u32, speed_hz: u32, delay_usecs: u16, bits_per_word: u8, cs_change: u8,
              tx_nbits: u8, rx_nbits: u8, word_delay_usecs: u8, pad: u8 }
const SPI_IOC_MESSAGE_1: c_ulong = 0x4020_6b00;
const SPI_IOC_WR_MODE: c_ulong = 0x4001_6b01;
const SPI_IOC_WR_MAX_SPEED_HZ: c_ulong = 0x4004_6b04;

fn xfer(fd: c_int, tx: &[u8], hz: u32) -> Vec<u8> {
    let mut rx = vec![0u8; tx.len()];
    let mut x = Xfer { tx: tx.as_ptr() as u64, rx: rx.as_mut_ptr() as u64, len: tx.len() as u32, speed_hz: hz, bits_per_word: 8, ..Default::default() };
    let r = unsafe { ioctl(fd, SPI_IOC_MESSAGE_1, &mut x as *mut Xfer) };
    assert!(r >= 0, "spi transfer failed");
    rx
}

/// One CS-asserted transfer: CMD17 + enough 0xFF clocks to cover the access latency and the block.
fn read_block(fd: c_int, lba: u32, hz: u32) -> Option<Vec<u8>> {
    let mut tx = vec![0xFFu8; 6 + 8 + 1200 + 512 + 2];
    tx[..6].copy_from_slice(&[0x51, (lba >> 24) as u8, (lba >> 16) as u8, (lba >> 8) as u8, lba as u8, 0xFF]);
    let rx = xfer(fd, &tx, hz);
    let r1 = rx[6..14].iter().position(|&b| b & 0x80 == 0)? + 6;
    if rx[r1] != 0 { return None; }
    let tok = rx[r1 + 1..].iter().position(|&b| b != 0xFF)? + r1 + 1;
    if rx[tok] != 0xFE || tok + 1 + 512 > rx.len() { return None; }
    Some(rx[tok + 1..tok + 513].to_vec())
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let hz: u32 = a.get(1).and_then(|s| s.parse().ok()).unwrap_or(1_000_000);
    let lba: u32 = a.get(2).and_then(|s| s.parse().ok()).unwrap_or(2048);
    let n: u32 = a.get(3).and_then(|s| s.parse().ok()).unwrap_or(64);
    let f = OpenOptions::new().read(true).write(true).open("/dev/spidev0.0").expect("spidev0.0");
    let fd = f.as_raw_fd();
    unsafe { let m: u8 = 0; ioctl(fd, SPI_IOC_WR_MODE, &m); ioctl(fd, SPI_IOC_WR_MAX_SPEED_HZ, &hz); }
    // raw clock throughput: 64 KB of 0xFF with CS asserted (card ignores it between commands)
    let t = Instant::now(); xfer(fd, &vec![0xFF; 65536 / 16], hz); for _ in 0..15 { xfer(fd, &vec![0xFF; 4096], hz); }
    let raw = 65536.0 / 1024.0 / t.elapsed().as_secs_f64();
    let t = Instant::now(); let (mut sum, mut bad) = (0u64, 0);
    let mut first = vec![];
    for b in 0..n { match read_block(fd, lba + b, hz) { Some(d) => { if b == 0 { first = d[..8].to_vec(); } sum += d.iter().map(|&x| x as u64).sum::<u64>(); } None => bad += 1 } }
    let s = t.elapsed().as_secs_f64();
    println!("{:>9} Hz: raw {:>7.0} KB/s | {n} blocks from LBA {lba}: {:>6.0} KB/s, {bad} failed, sum {sum}, first bytes {:02x?}",
        hz, raw, (n - bad) as f64 * 0.5 / s, first);
}
