// Bit-banged SPI to an SD card from Linux user space, through /dev/mem on the PWR_GPIO bank.
// Proves the register map before the same logic goes into FreeRTOS.
// Pins (Milk-V Duo page): GP6 SCK = PWR_GPIO[23], GP7 MOSI = [22], GP8 MISO = [21], GP9 CS = [18].
// Needs GP6-9 muxed to GPIO first:  duo-pinmux -w GP6/GP6 (etc.); restore with GP6/SPI2_SCK ...
use std::os::raw::{c_int, c_long, c_void};
use std::{fs::OpenOptions, os::fd::AsRawFd, time::Instant};
extern "C" { fn mmap(a: *mut c_void, l: usize, p: c_int, f: c_int, fd: c_int, o: c_long) -> *mut c_void; }

const BASE: c_long = 0x0502_1000;
const DR: usize = 0x00 / 4; const DDR: usize = 0x04 / 4; const EXT: usize = 0x50 / 4;
const SCK: u32 = 1 << 23; const MOSI: u32 = 1 << 22; const MISO: u32 = 1 << 21; const CS: u32 = 1 << 18;

struct Bus { r: *mut u32, half: u32 }
impl Bus {
    fn rd(&self, i: usize) -> u32 { unsafe { std::ptr::read_volatile(self.r.add(i)) } }
    fn wr(&self, i: usize, v: u32) { unsafe { std::ptr::write_volatile(self.r.add(i), v) } }
    fn set(&self, m: u32, on: bool) { let v = self.rd(DR); self.wr(DR, if on { v | m } else { v & !m }); }
    fn wait(&self) { for _ in 0..self.half { unsafe { std::ptr::read_volatile(self.r.add(EXT)); } } }
    fn xfer(&self, out: u8) -> u8 {             // SPI mode 0, MSB first
        let mut inb = 0u8;
        for i in (0..8).rev() {
            self.set(MOSI, out >> i & 1 != 0); self.wait();
            self.set(SCK, true); self.wait();
            inb = inb << 1 | (self.rd(EXT) & MISO != 0) as u8;
            self.set(SCK, false);
        }
        inb
    }
    fn cs(&self, active: bool) { self.set(CS, !active); self.xfer(0xFF); }
    fn cmd(&self, c: u8, arg: u32, crc: u8) -> u8 {
        self.xfer(0xFF);
        for b in [0x40 | c, (arg >> 24) as u8, (arg >> 16) as u8, (arg >> 8) as u8, arg as u8, crc] { self.xfer(b); }
        for _ in 0..16 { let r = self.xfer(0xFF); if r & 0x80 == 0 { return r; } }
        0xFF
    }
}

fn main() {
    let f = OpenOptions::new().read(true).write(true).open("/dev/mem").expect("/dev/mem");
    let p = unsafe { mmap(std::ptr::null_mut(), 4096, 3, 1, f.as_raw_fd(), BASE) } as *mut u32;
    assert!(p as isize != -1, "mmap");
    let mut b = Bus { r: p, half: 40 };               // slow for init (< 400 kHz)
    let ddr = b.rd(DDR); b.wr(DDR, (ddr | SCK | MOSI | CS) & !MISO);
    b.set(CS, true); b.set(SCK, false); b.set(MOSI, true);
    for _ in 0..10 { b.xfer(0xFF); }                  // >= 74 clocks with CS high

    b.cs(true);
    let r0 = b.cmd(0, 0, 0x95);
    let r8 = b.cmd(8, 0x1AA, 0x87); let r7: Vec<u8> = (0..4).map(|_| b.xfer(0xFF)).collect();
    println!("CMD0 -> {r0:02x}   CMD8 -> {r8:02x} {:02x?}", r7);
    let t = Instant::now(); let mut tries = 0; let mut a41 = 0xFF;
    while t.elapsed().as_secs() < 2 { tries += 1; b.cmd(55, 0, 0x65); a41 = b.cmd(41, 0x4000_0000, 0x77); if a41 == 0 { break; } }
    let r58 = b.cmd(58, 0, 0xFD); let ocr: Vec<u8> = (0..4).map(|_| b.xfer(0xFF)).collect();
    println!("ACMD41 -> {a41:02x} after {tries} tries   CMD58 -> {r58:02x} OCR {:02x?}", ocr);

    b.half = 2;                                       // faster for data
    let t = Instant::now();
    let r17 = b.cmd(17, 0, 0xFF);                     // read block 0 (SDHC: block address)
    let mut tok = 0xFF; for _ in 0..100_000 { tok = b.xfer(0xFF); if tok != 0xFF { break; } }
    let mut blk = [0u8; 512]; if tok == 0xFE { for x in blk.iter_mut() { *x = b.xfer(0xFF); } b.xfer(0xFF); b.xfer(0xFF); }
    let us = t.elapsed().as_micros();
    b.cs(false);
    println!("CMD17 -> {r17:02x} token {tok:02x} in {us} us ({:.0} KB/s)", 512.0 / (us as f64 / 1e6) / 1024.0);
    println!("block 0: first 16 {:02x?}  last 2 {:02x?}  sum {}", &blk[..16], &blk[510..], blk.iter().map(|&x| x as u32).sum::<u32>());
    if blk[510] == 0x55 && blk[511] == 0xAA {
        for i in 0..4 { let e = &blk[446 + 16 * i..462 + 16 * i];
            let lba = u32::from_le_bytes([e[8], e[9], e[10], e[11]]); let n = u32::from_le_bytes([e[12], e[13], e[14], e[15]]);
            if n > 0 { println!("  partition {}: type {:02x} start {} size {} ({:.1} GB)", i + 1, e[4], lba, n, n as f64 * 512.0 / 1e9); } }
    }
}
