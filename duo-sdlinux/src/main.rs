// duo-sdlinux: Linux owns the SD card. SD-over-SPI from user space through spidev on the same SPI2
// controller FreeRTOS uses, with CS on GP9 as a GPIO (sysfs gpio370), multi-block CMD18/CMD25.
// The point is a fair comparison with the FreeRTOS drive: same card, same wires, same clock.
// Usage: duo-sdlinux HZ LBA BLKS_PER_CMD write FILE      (raw blocks, file padded to 512)
//        duo-sdlinux HZ LBA BLKS_PER_CMD read FILE BYTES
use std::collections::VecDeque;
use std::os::raw::{c_int, c_ulong};
use std::{fs, fs::OpenOptions, io::Write, os::fd::AsRawFd, time::Instant};
extern "C" { fn ioctl(fd: c_int, req: c_ulong, ...) -> c_int; }
#[repr(C)] #[derive(Default)]
struct Xfer { tx: u64, rx: u64, len: u32, speed_hz: u32, delay_usecs: u16, bits_per_word: u8, cs_change: u8,
              tx_nbits: u8, rx_nbits: u8, word_delay_usecs: u8, pad: u8 }
const SPI_IOC_MESSAGE_1: c_ulong = 0x4020_6b00;
const SPI_IOC_WR_MODE: c_ulong = 0x4001_6b01;
const SPI_IOC_WR_MAX_SPEED_HZ: c_ulong = 0x4004_6b04;
const CS: &str = "/sys/class/gpio/gpio370";

struct Sd { fd: c_int, hz: u32, cs: fs::File, ahead: VecDeque<u8>, ioctls: u64 }
impl Sd {
    fn raw(&mut self, tx: &[u8]) -> Vec<u8> {
        let mut rx = vec![0u8; tx.len()];
        let mut x = Xfer { tx: tx.as_ptr() as u64, rx: rx.as_mut_ptr() as u64, len: tx.len() as u32, speed_hz: self.hz, bits_per_word: 8, ..Default::default() };
        assert!(unsafe { ioctl(self.fd, SPI_IOC_MESSAGE_1, &mut x as *mut Xfer) } >= 0, "spi transfer failed");
        self.ioctls += 1; rx
    }
    fn send(&mut self, tx: &[u8]) { self.ahead.clear(); for c in tx.chunks(4096) { self.raw(c); } }
    fn byte(&mut self, chunk: usize) -> u8 {
        if self.ahead.is_empty() { let r = self.raw(&vec![0xFF; chunk]); self.ahead.extend(r); }
        self.ahead.pop_front().unwrap()
    }
    fn take(&mut self, n: usize) -> Vec<u8> {
        let mut v: Vec<u8> = self.ahead.drain(..self.ahead.len().min(n)).collect();
        while v.len() < n { let k = (n - v.len()).min(4096); v.extend(self.raw(&vec![0xFF; k])); }
        v
    }
    fn cs(&mut self, low: bool) /* true = select (CS low) */ { self.cs.write_all(if low { b"0" } else { b"1" }).unwrap(); }
    fn cmd(&mut self, c: u8, arg: u32, crc: u8) -> u8 {
        self.send(&[0x40 | c, (arg >> 24) as u8, (arg >> 16) as u8, (arg >> 8) as u8, arg as u8, crc]);
        for _ in 0..16 { let r = self.byte(1); if r & 0x80 == 0 { return r; } }
        0xFF
    }
    fn busy(&mut self) -> bool { for _ in 0..200_000 { if self.byte(64) == 0xFF { return true; } } false }
    fn init(&mut self) -> Result<(), String> {
        let fast = self.hz; self.hz = 400_000;
        self.cs(false); self.send(&[0xFF; 10]);
        self.cs(true);
        let r = self.cmd(0, 0, 0x95); if r != 1 { return Err(format!("CMD0 -> {r:02x}")); }
        let r = self.cmd(8, 0x1AA, 0x87); let tail = self.take(4); if r != 1 || tail[3] != 0xAA { return Err(format!("CMD8 -> {r:02x} {tail:02x?}")); }
        let mut ok = false;
        for _ in 0..2000 { self.cmd(55, 0, 0xFF); if self.cmd(41, 0x4000_0000, 0xFF) == 0 { ok = true; break; } }
        if !ok { return Err("ACMD41 timeout".into()); }
        self.cmd(58, 0, 0xFF); let ocr = self.take(4); if ocr[0] & 0x40 == 0 { return Err("not SDHC".into()); }
        self.cs(false); self.send(&[0xFF]); self.hz = fast; Ok(())
    }
    fn read(&mut self, lba: u32, n: usize, out: &mut Vec<u8>) -> Result<(), String> {
        self.cs(true);
        if self.cmd(18, lba, 0xFF) != 0 { self.cs(false); return Err(format!("CMD18 at {lba}")); }
        for _ in 0..n {
            let mut t = 0xFF; for _ in 0..200_000 { t = self.byte(16); if t != 0xFF { break; } }
            if t != 0xFE { self.cs(false); return Err(format!("token {t:02x}")); }
            let d = self.take(514); out.extend_from_slice(&d[..512]);
        }
        self.send(&[0x4C, 0, 0, 0, 0, 0x61]); self.byte(1);
        for _ in 0..16 { if self.byte(1) & 0x80 == 0 { break; } }
        self.busy(); self.cs(false); self.send(&[0xFF]); Ok(())
    }
    fn write(&mut self, lba: u32, data: &[u8]) -> Result<(), String> {
        self.cs(true);
        if self.cmd(25, lba, 0xFF) != 0 { self.cs(false); return Err(format!("CMD25 at {lba}")); }
        for b in data.chunks(512) {
            let mut f = vec![0xFF, 0xFC]; f.extend_from_slice(b); f.extend_from_slice(&[0xFF, 0xFF]);
            self.send(&f);
            let mut r = 0xFF; for _ in 0..16 { r = self.byte(1); if r != 0xFF { break; } }
            if r & 0x1F != 0x05 { self.cs(false); return Err(format!("data response {r:02x}")); }
            if !self.busy() { self.cs(false); return Err("busy timeout".into()); }
        }
        self.send(&[0xFD, 0xFF]); self.busy(); self.cs(false); self.send(&[0xFF]); Ok(())
    }
}

fn cpu_ticks() -> u64 {
    let s = fs::read_to_string("/proc/self/stat").unwrap();
    let f: Vec<&str> = s.rsplit(')').next().unwrap().split_whitespace().collect();
    f[11].parse::<u64>().unwrap() + f[12].parse::<u64>().unwrap()
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    if a.len() < 6 { eprintln!("usage: duo-sdlinux HZ LBA BLKS_PER_CMD write FILE | read FILE BYTES"); std::process::exit(2); }
    let hz: u32 = a[1].parse().unwrap(); let lba0: u32 = a[2].parse().unwrap(); let per: usize = a[3].parse().unwrap();
    if lba0 < 1_000_000 { eprintln!("refusing LBA below 1,000,000: the tape lives at the start of the card"); std::process::exit(2); }
    if !std::path::Path::new(CS).exists() { fs::write("/sys/class/gpio/export", "370").unwrap(); }
    fs::write(format!("{CS}/direction"), "high").unwrap();
    let f = OpenOptions::new().read(true).write(true).open("/dev/spidev0.0").expect("spidev0.0");
    let fd = f.as_raw_fd();
    unsafe { let m: u8 = 0; ioctl(fd, SPI_IOC_WR_MODE, &m); ioctl(fd, SPI_IOC_WR_MAX_SPEED_HZ, &hz); }
    let cs = OpenOptions::new().write(true).open(format!("{CS}/value")).unwrap();
    let mut sd = Sd { fd, hz, cs, ahead: VecDeque::new(), ioctls: 0 };
    if let Err(e) = sd.init() { eprintln!("init: {e}"); std::process::exit(1); }
    let (t, c0) = (Instant::now(), cpu_ticks());
    let bytes = match a[4].as_str() {
        "write" => {
            use std::io::Read;
            let mut f = fs::File::open(&a[5]).unwrap(); let (mut n, mut lba) = (0usize, lba0);
            let mut buf = vec![0u8; per * 512];
            loop {
                let mut got = 0; while got < buf.len() { let k = f.read(&mut buf[got..]).unwrap(); if k == 0 { break; } got += k; }
                if got == 0 { break; }
                let blks = (got + 511) / 512; buf[got..blks * 512].fill(0);
                sd.write(lba, &buf[..blks * 512]).unwrap_or_else(|e| panic!("{e}"));
                n += got; lba += blks as u32; if got < buf.len() { break; }
            }
            n
        }
        "read" => {
            let n: usize = a[6].parse().unwrap(); let blks = (n + 511) / 512; let mut f = fs::File::create(&a[5]).unwrap();
            let (mut b, mut left) = (0, n);
            while b < blks {
                let k = per.min(blks - b); let mut out = Vec::with_capacity(k * 512);
                sd.read(lba0 + b as u32, k, &mut out).unwrap_or_else(|e| panic!("{e}"));
                let w = left.min(out.len()); f.write_all(&out[..w]).unwrap(); left -= w; b += k;
            }
            n
        }
        _ => { eprintln!("write or read"); std::process::exit(2); }
    };
    let s = t.elapsed().as_secs_f64(); let cpu = (cpu_ticks() - c0) as f64 / 100.0;
    println!("{} {bytes} bytes at {:.2} MHz, {per} blocks/command: {:.2} s = {:.0} KB/s, Linux CPU {:.2} s ({:.0} %), {} ioctls",
        a[4], hz as f64 / 1e6, s, bytes as f64 / 1024.0 / s, cpu, cpu / s * 100.0, sd.ioctls);
}
