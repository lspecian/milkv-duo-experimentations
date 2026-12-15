// duo-tape: the Linux "host" for the tape drive that FreeRTOS emulates on the Duo's second core.
// The tape is the SD card in the SPI module, in SIMH .tap format (records, tape marks, end of medium).
// Data moves through FreeRTOS's 16 KB shared buffer (O_SYNC mapping; FreeRTOS does the cache work),
// the mailbox (op 9) carries the commands. Usage:
//   duo-tape status | load | format YES | rewind | wtm | fsr N | bsr N
//   duo-tape write FILE [RECSZ]   one file = records of RECSZ bytes (default 4096), then a tape mark
//   duo-tape read FILE            records until the next tape mark
//   duo-tape dir                  list files on the tape (from BOT)
use std::io::{Read, Write};
use std::os::raw::{c_int, c_ulong};
use std::os::unix::fs::OpenOptionsExt;
use std::{fs::OpenOptions, os::fd::AsRawFd, time::Instant};
mod tap;
mod tui;
mod web;
extern "C" {
    fn ioctl(fd: c_int, req: c_ulong, ...) -> c_int;
    fn mmap(a: *mut std::ffi::c_void, l: usize, p: c_int, f: c_int, fd: c_int, o: i64) -> *mut std::ffi::c_void;
}
const SEND_WAIT: c_ulong = 0x4008_7202;
const CMD_TEST_A: u8 = 0x10;
pub const MAXREC: usize = 16384;
#[repr(C, packed)] #[derive(Clone, Copy)]
struct Cmdqu { ip_id: u8, cmd_and_block: u8, mstime: u16, param: u32 }
#[repr(C, align(8))] struct Aligned(Cmdqu);

pub const BOT: u32 = 0x01; pub const EOT: u32 = 0x02; pub const TM: u32 = 0x04; pub const BUSY: u32 = 0x08;
pub const ERR: u32 = 0x10; pub const READY: u32 = 0x20; pub const EOM: u32 = 0x40;

pub struct Drive { fd: c_int, buf: *mut u8 }
impl Drive {
    pub fn open() -> Drive {
        let mb = OpenOptions::new().read(true).write(true).open("/dev/cvi-rtos-cmdqu").expect("open mailbox");
        let fd = mb.as_raw_fd(); std::mem::forget(mb);
        let mut d = Drive { fd, buf: std::ptr::null_mut() };
        let addr = d.raw(1 << 28) as i64;
        let page = addr & !0xFFF;
        let mem = OpenOptions::new().read(true).write(true).custom_flags(0o4010000).open("/dev/mem").expect("/dev/mem");
        let p = unsafe { mmap(std::ptr::null_mut(), 0x6000, 3, 1, mem.as_raw_fd(), page) } as *mut u8;
        assert!(p as isize != -1, "mmap");
        std::mem::forget(mem);
        d.buf = unsafe { p.add((addr - page) as usize) };
        d
    }
    pub fn raw(&self, param: u32) -> u32 {
        let mut c = Aligned(Cmdqu { ip_id: 0, cmd_and_block: CMD_TEST_A, mstime: 30000, param });
        let r = unsafe { ioctl(self.fd, SEND_WAIT, &mut c as *mut Aligned) };
        if r != 0 { eprintln!("mailbox ioctl failed ({r})"); std::process::exit(2); }
        c.0.param
    }
    pub fn op(&self, sub: u32, arg: u32) -> (u32, u32) { let r = self.raw(9 << 28 | sub << 24 | (arg & 0xFF_FFFF)); (r >> 24, r & 0xFF_FFFF) }
    pub fn put(&self, data: &[u8]) { for (i, b) in data.iter().enumerate() { unsafe { std::ptr::write_volatile(self.buf.add(i), *b) } } }
    pub fn get(&self, n: usize) -> Vec<u8> { (0..n).map(|i| unsafe { std::ptr::read_volatile(self.buf.add(i)) }).collect() }
}

pub fn flags(f: u32) -> String {
    let mut v = vec![];
    for (b, n) in [(READY, "READY"), (BOT, "BOT"), (EOT, "EOT"), (TM, "TM"), (EOM, "EOM"), (BUSY, "BUSY"), (ERR, "ERR")] { if f & b != 0 { v.push(n) } }
    v.join(" ")
}
fn check(what: &str, f: u32, v: u32) { if f & ERR != 0 { eprintln!("{what}: drive error, flags [{}] code {v}", flags(f)); std::process::exit(1); } }

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let cmd = a.get(1).map(|s| s.as_str()).unwrap_or("status");
    // file-only commands (no drive needed)
    if cmd == "mktap" { tap::mktap_cmd(&a[2..]); return; }
    if cmd == "info" { for p in &a[2..] { match tap::Info::of(p) { Ok(i) => println!("{p}: {}", i.line()), Err(e) => println!("{p}: {e}") } } return; }
    let d = Drive::open();
    let num = |i: usize, def: u32| a.get(i).and_then(|s| s.parse().ok()).unwrap_or(def);
    match cmd {
        "status" => { let (f, v) = d.op(0, 0); println!("[{}] position {v} KB", flags(f)); }
        "load" => { let (f, v) = d.op(1, 0); check("load", f, v); println!("loaded [{}]", flags(f)); }
        "format" => {
            if a.get(2).map(|s| s.as_str()) != Some("YES") { eprintln!("format erases the tape: run `duo-tape format YES`"); std::process::exit(1); }
            let (f, v) = d.op(2, 0x5AFE); check("format", f, v); println!("formatted [{}]", flags(f));
        }
        "rewind" => {
            let (f, ms) = d.op(3, 0); check("rewind", f, ms);
            println!("rewinding, {ms} ms of simulated tape travel");
            let t = Instant::now();
            loop { let (f, _) = d.op(0, 0); if f & BUSY == 0 { println!("at load point after {} ms [{}]", t.elapsed().as_millis(), flags(f)); break; } std::thread::sleep(std::time::Duration::from_millis(100)); }
        }
        "wtm" => { let (f, v) = d.op(6, 0); check("wtm", f, v); println!("tape mark written [{}]", flags(f)); }
        "fsr" | "bsr" => {
            let (f, v) = d.op(if cmd == "fsr" { 7 } else { 8 }, num(2, 1)); check(cmd, f, v);
            println!("spaced {v} records [{}]", flags(f));
        }
        "write" => {
            let path = a.get(2).expect("write FILE [RECSZ]");
            let rs = (num(3, 4096) as usize).clamp(1, MAXREC);
            let mut data = vec![]; std::fs::File::open(path).expect("open").read_to_end(&mut data).unwrap();
            let t = Instant::now(); let mut recs = 0;
            for chunk in data.chunks(rs) {
                d.put(chunk);
                let (f, v) = d.op(4, chunk.len() as u32); check("write", f, v);
                if f & EOT != 0 && recs == 0 { eprintln!("warning: past end-of-tape marker"); }
                recs += 1;
            }
            let (f, v) = d.op(6, 0); check("wtm", f, v);
            let s = t.elapsed().as_secs_f64();
            println!("wrote {} bytes in {recs} records + tape mark, {:.1} s ({:.0} KB/s) [{}]", data.len(), s, data.len() as f64 / 1024.0 / s, flags(f));
        }
        "read" => {
            let path = a.get(2).expect("read FILE");
            let mut out = std::fs::File::create(path).expect("create");
            let t = Instant::now(); let (mut n, mut recs) = (0usize, 0);
            loop {
                let (f, v) = d.op(5, 0); check("read", f, v);
                if f & (TM | EOM) != 0 { if f & EOM != 0 { eprintln!("end of medium"); } break; }
                out.write_all(&d.get(v as usize)).unwrap(); n += v as usize; recs += 1;
            }
            let s = t.elapsed().as_secs_f64();
            println!("read {n} bytes in {recs} records, {:.1} s ({:.0} KB/s)", s, n as f64 / 1024.0 / s);
        }
        "dir" => {
            let (f, v) = d.op(1, 0); check("load", f, v);
            let mut file = 0;
            loop {
                let (mut bytes, mut recs, mut sizes) = (0u64, 0, std::collections::BTreeSet::new());
                loop {
                    let (f, v) = d.op(5, 0); check("read", f, v);
                    if f & EOM != 0 { println!("-- end of data"); return; }
                    if f & TM != 0 { break; }
                    bytes += v as u64; recs += 1; sizes.insert(v);
                }
                println!("file {file}: {recs} records, {bytes} bytes, record sizes {:?}", sizes);
                file += 1;
            }
        }
        "mount" => {
            let path = a.get(2).expect("mount FILE.tap");
            let t = Instant::now();
            match tap::mount(&d, path, &mut |done, total| { if done == total || done % 64 == 0 { eprint!("\r{done}/{total} records"); } }) {
                Ok(n) => {
                    let pp = std::path::Path::new(path);
                    if let (Some(dir), Some(name)) = (pp.parent(), pp.file_name()) { let _ = std::fs::write(dir.join(".mounted"), name.to_string_lossy().as_bytes()); }
                    println!("\nmounted {path}: {n} records + marks in {:.1} s", t.elapsed().as_secs_f64())
                }
                Err(e) => { eprintln!("\nmount failed: {e}"); std::process::exit(1); }
            }
        }
        "export" => {
            let path = a.get(2).expect("export FILE.tap");
            match tap::export(&d, path, &mut |_| {}) { Ok(i) => println!("exported {path}: {}", i.line()), Err(e) => { eprintln!("export failed: {e}"); std::process::exit(1); } }
        }
        "speed" => {
            let div = num(2, 16);
            let khz = d.raw(10 << 28 | (div & 0x3F_FFFF));
            println!("{}", if div == 0 { "SD link: bit-banged GPIO".to_string() } else { format!("SD link: SPI2 hardware, divider {div}, {:.2} MHz", khz as f64 / 1000.0) });
        }
        "bench" => {
            // read 128 blocks (4 x 32 through the shared buffer) from the tape area at each divider
            let divs: Vec<u32> = if a.len() > 2 { a[2..].iter().filter_map(|x| x.parse().ok()).collect() } else { vec![0, 32, 16, 12, 10, 8] };
            for div in divs {
                d.raw(10 << 28 | div);
                let t = Instant::now(); let (mut sum, mut st) = (0u64, 0u32);
                for k in 0..4u32 { let r = d.raw(2 << 28 | 32 << 22 | (2048 + 32 * k)); st |= r >> 24; sum += (r & 0xFF_FFFF) as u64; }
                let s = t.elapsed().as_secs_f64();
                let link = if div == 0 { "bit-bang      ".to_string() } else { format!("SPI2 {:>5.2} MHz", 187.5 / div as f64) };
                println!("{link}: 128 blocks in {:>6.1} ms = {:>6.0} KB/s, status {st}, sum {sum}", s * 1000.0, 64.0 / s);
            }
            d.raw(10 << 28 | 16);
        }
        "web" => web::run(d, a.get(2).map(|s| s.as_str()).unwrap_or("/root/tapes"), a.get(3).and_then(|s| s.parse().ok()).unwrap_or(8081)),
        "lib" => tui::run(&d, a.get(2).map(|s| s.as_str()).unwrap_or("/root/tapes"), a.iter().any(|x| x == "--once")),
        _ => eprintln!("usage: duo-tape status|load|format YES|rewind|wtm|fsr N|bsr N|write FILE [RECSZ]|read FILE|dir\n       | mount FILE.tap | export FILE.tap | lib [DIR] [--once] | web [DIR] [PORT] | speed DIV | bench [DIV...]   (drive)\n       | mktap OUT.tap FILE... [--rec N] | info FILE.tap...      (files only)"),
    }
}
