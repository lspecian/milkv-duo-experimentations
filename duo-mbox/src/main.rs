// Talk to FreeRTOS on the Duo's second C906 core through the cvi-rtos-cmdqu mailbox.
// Port of milkv-duo/duo-examples mailbox-test. Usage: duo-mbox [on|off|ping|ticks|blink MS|sd]
use std::{fs::OpenOptions, os::fd::AsRawFd, time::Instant};
use std::os::raw::{c_int, c_ulong};
extern "C" {
    fn ioctl(fd: c_int, req: c_ulong, ...) -> c_int;
    fn mmap(a: *mut std::ffi::c_void, l: usize, p: c_int, f: c_int, fd: c_int, o: i64) -> *mut std::ffi::c_void;
}

const SEND: c_ulong = 0x4008_7201;      // _IOW('r', 1, unsigned long)
const SEND_WAIT: c_ulong = 0x4008_7202; // _IOW('r', 2, unsigned long)
const CMD_TEST_A: u8 = 0x10; // our build: SD card init + read block 0; reply = status<<24 | byte sum
const CMD_TEST_B: u8 = 0x11; // our FreeRTOS build replies with xTaskGetTickCount() (200 Hz)
const CMD_TEST_C: u8 = 0x12; // our build: start LED blink, param = half-period ms (0 = stop); reply = toggles
const CMD_DUO_LED: u8 = 0x13;
const LED_ON: u32 = 2; const LED_OFF: u32 = 3; const LED_DONE: u32 = 4;

#[repr(C, packed)] #[derive(Clone, Copy)]
struct Cmdqu { ip_id: u8, cmd_and_block: u8, mstime: u16, param: u32 } // 8 bytes, like cmdqu_t

#[repr(C, align(8))] struct Aligned(Cmdqu);

fn send(fd: c_int, wait: bool, param: u32) -> (c_int, u32) { send_cmd(fd, CMD_DUO_LED, wait, param) }

fn send_cmd(fd: c_int, cmd: u8, wait: bool, param: u32) -> (c_int, u32) { send_cmd_t(fd, cmd, wait, param, 100) }

fn send_cmd_t(fd: c_int, cmd: u8, wait: bool, param: u32, ms: u16) -> (c_int, u32) {
    let mut c = Aligned(Cmdqu { ip_id: 0, cmd_and_block: cmd, mstime: ms, param });
    let r = unsafe { ioctl(fd, if wait { SEND_WAIT } else { SEND }, &mut c as *mut Aligned) };
    (r, c.0.param)
}

fn main() {
    let f = OpenOptions::new().read(true).write(true).open("/dev/cvi-rtos-cmdqu").expect("open mailbox");
    let fd = f.as_raw_fd();
    let arg = std::env::args().nth(1).unwrap_or_else(|| "ping".into());
    match arg.as_str() {
        "on" | "ping" => {
            let t = Instant::now();
            let (r, p) = send(fd, true, LED_ON);
            let us = t.elapsed().as_micros();
            println!("SEND_WAIT LED_ON -> ioctl={r} reply=0x{p:x} ({}) in {us} us",
                if p == LED_DONE { "FreeRTOS answered" } else { "no answer" });
            if arg == "ping" { std::thread::sleep(std::time::Duration::from_secs(2)); send(fd, false, LED_OFF); println!("SEND LED_OFF"); }
        }
        "off" => { let (r, _) = send(fd, false, LED_OFF); println!("SEND LED_OFF -> ioctl={r}"); }
        "ticks" => {
            let (r1, a) = send_cmd(fd, CMD_TEST_B, true, 0);
            std::thread::sleep(std::time::Duration::from_secs(1));
            let (r2, b) = send_cmd(fd, CMD_TEST_B, true, 0);
            println!("ioctl={r1},{r2} ticks {a} -> {b}: {} ticks in 1 s; FreeRTOS up {:.1} s", b.wrapping_sub(a), b as f64 / 200.0);
        }
        "blink" => {
            let ms: u32 = std::env::args().nth(2).and_then(|s| s.parse().ok()).unwrap_or(500);
            let (r, toggles) = send_cmd(fd, CMD_TEST_C, true, ms);
            println!("blink half-period {ms} ms -> ioctl={r}, toggles so far {toggles}");
        }
        "sd" => {
            let t = Instant::now();
            let (r, p) = send_cmd_t(fd, CMD_TEST_A, true, 0, 5000);
            let st = p >> 24;
            let what = ["ok", "CMD0 failed", "CMD8 failed", "ACMD41 timeout", "CMD17 failed", "no data token", "no 55AA signature"];
            println!("SD via FreeRTOS -> ioctl={r} status {st} ({}) block-0 byte sum {} in {} ms",
                what.get(st as usize).unwrap_or(&"?"), p & 0xFF_FFFF, t.elapsed().as_millis());
        }
        "probe" => {
            for (k, what) in [(0u32, "GPIO input read "), (1, "GPIO data write "), (2, "RAM read (cached)"), (3, "SPI2 register read")] {
                let (c, _) = shm_op(fd, 8, 1, k);
                println!("{what}: {:.1} cycles = {:.0} ns per access (700 MHz)", c as f64 / 1000.0, c as f64 / 1000.0 / 0.7);
            }
        }
        "shm" => shm_test(fd, std::env::args().nth(2).as_deref() == Some("sync")),
        _ => eprintln!("usage: duo-mbox [on|off|ping|ticks|blink MS|sd|shm|probe]"),
    }
}

// Shared-memory test: FreeRTOS buffer (op 1 gives its address) mapped through /dev/mem.
fn shm_op(fd: c_int, op: u32, cnt: u32, lba: u32) -> (u32, u128) {
    let t = Instant::now();
    let (_, r) = send_cmd_t(fd, CMD_TEST_A, true, op << 28 | (cnt & 0x3F) << 22 | (lba & 0x3F_FFFF), 20000);
    (r, t.elapsed().as_micros())
}

fn shm_test(fd: c_int, sync_only: bool) {
    let (addr, _) = shm_op(fd, 1, 0, 0);
    println!("FreeRTOS shared buffer at {addr:#x} (16 KB = 32 blocks)");
    let page = addr as i64 & !0xFFF; let off = (addr as i64 - page) as usize;
    let modes: &[bool] = if sync_only { &[true] } else { &[false, true] };
    for &sync in modes {
        let f = OpenOptions::new().read(true).write(true).custom_flags_sync(sync).open("/dev/mem").expect("/dev/mem");
        let p = unsafe { mmap(std::ptr::null_mut(), 0x6000, 3, 1, f.as_raw_fd(), page) } as *mut u8;
        assert!(p as isize != -1, "mmap");
        let buf = unsafe { p.add(off) };
        let rd = |n: usize| -> Vec<u8> { (0..n).map(|i| unsafe { std::ptr::read_volatile(buf.add(i)) }).collect() };
        let sum = |v: &[u8]| v.iter().map(|&x| x as u32).sum::<u32>();
        let expect = |seed: u32, n: usize| -> Vec<u8> { (0..n).map(|i| (i as u32 * 7 + seed) as u8).collect() };
        println!("--- Linux mapping {}", if sync { "O_SYNC" } else { "plain" });
        // Linux -> FreeRTOS
        for (op, label) in [(4u32, "invalidate  "), (5, "no invalidate")] {
            let seed = if op == 4 { 0x5A } else { 0xA5 };
            for i in 0..16384 { unsafe { std::ptr::write_volatile(buf.add(i), (i as u32 * 13 + seed) as u8) } }
            let want: u32 = (0..16384u32).map(|i| (i * 13 + seed) as u8 as u32).sum();
            let (r, _) = shm_op(fd, op, 32, 0);
            println!("Linux->RTOS {label}: linux wrote sum {want}, rtos read sum {r} {}", if r == want { "OK" } else { "MISMATCH" });
        }
        // FreeRTOS -> Linux
        for (op, seed, label) in [(6u32, 11u32, "fill + flush   "), (7, 22, "fill, no flush ")] {
            let (r, _) = shm_op(fd, op, 32, seed);
            let v = rd(16384); let bad = v.iter().zip(expect(seed, 16384)).filter(|(a, b)| *a != b).count();
            println!("RTOS->Linux {label}: rtos sum {r}, linux sum {}, wrong bytes {bad}/16384", sum(&v));
        }
        shm_op(fd, 6, 32, 0); // leave no dirty lines behind
    }
    // SD blocks into the buffer
    let f = OpenOptions::new().read(true).write(true).open("/dev/mem").unwrap();
    let p = unsafe { mmap(std::ptr::null_mut(), 0x6000, 3, 1, f.as_raw_fd(), page) } as *mut u8;
    let buf = unsafe { p.add(off) };
    for cnt in [1u32, 8, 32] {
        let (r, us) = shm_op(fd, 2, cnt, 0);
        let v: Vec<u8> = (0..cnt as usize * 512).map(|i| unsafe { std::ptr::read_volatile(buf.add(i)) }).collect();
        let ls: u32 = v.iter().map(|&x| x as u32).sum();
        println!("SD read {cnt:2} blocks from lba 0: status {} rtos sum {} linux sum {} {} in {} ms ({:.0} KB/s incl. mailbox){}",
            r >> 24, r & 0xFF_FFFF, ls & 0xFF_FFFF, if ls & 0xFF_FFFF == r & 0xFF_FFFF { "match" } else { "MISMATCH" },
            us / 1000, cnt as f64 * 512.0 / 1024.0 / (us as f64 / 1e6),
            if cnt == 1 { format!(", MBR sig {:02x}{:02x}", v[510], v[511]) } else { String::new() });
    }
}

trait SyncFlag { fn custom_flags_sync(&mut self, on: bool) -> &mut Self; }
impl SyncFlag for OpenOptions {
    fn custom_flags_sync(&mut self, on: bool) -> &mut Self {
        use std::os::unix::fs::OpenOptionsExt;
        self.custom_flags(if on { 0o4010000 } else { 0 })
    }
}
