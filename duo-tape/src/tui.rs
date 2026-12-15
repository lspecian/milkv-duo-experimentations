// The virtual tape library, terminal edition: plain ANSI escapes and raw mode through libc's termios
// (std only, like 2004's ncurses screen). Library = *.tap files in a directory; drive 0 = FreeRTOS.
use crate::{flags, tap, Drive, BOT, BUSY, EOT, ERR, READY, TM};
use std::io::{Read, Write};
use std::os::raw::{c_int, c_void};
use std::time::{Duration, Instant};

extern "C" {
    fn tcgetattr(fd: c_int, t: *mut c_void) -> c_int;
    fn tcsetattr(fd: c_int, act: c_int, t: *const c_void) -> c_int;
    fn cfmakeraw(t: *mut c_void);
    fn poll(fds: *mut PollFd, n: u64, ms: c_int) -> c_int;
}
#[repr(C)] struct PollFd { fd: c_int, events: i16, revents: i16 }

const REEL_BYTES: f64 = 46_080_000.0; // 2400 ft at 1600 bpi

struct Lib { dir: String, tapes: Vec<(String, String)>, sel: usize }
impl Lib {
    fn scan(&mut self) {
        let _ = std::fs::create_dir_all(&self.dir);
        let mut v: Vec<(String, String)> = std::fs::read_dir(&self.dir).map(|r| r.filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().to_string()).filter(|n| n.ends_with(".tap")).collect::<Vec<String>>()).unwrap_or_default()
            .into_iter().map(|n| { let i = tap::Info::of(&format!("{}/{n}", self.dir)).map(|i| format!("{:>3} files {:>8.1} KB", i.files, i.bytes as f64 / 1024.0)).unwrap_or_else(|e| e); (n, i) }).collect();
        v.sort();
        self.tapes = v;
        if self.sel >= self.tapes.len() { self.sel = self.tapes.len().saturating_sub(1); }
    }
}

struct Ui { lib: Lib, mounted: String, f: u32, pos_kb: u32, log: Vec<String>, busy_note: String }

fn light(on: bool, name: &str, col: &str) -> String {
    if on { format!("\x1b[1;30;{col}m {name} \x1b[0m") } else { format!("\x1b[2m {name} \x1b[0m") }
}

fn bar(frac: f64, w: usize) -> String {
    let n = ((frac.clamp(0.0, 1.0)) * w as f64).round() as usize;
    format!("{}{}", "█".repeat(n), "░".repeat(w - n))
}

fn frame(u: &Ui) -> String {
    let mut s = String::from("\x1b[H\x1b[2J");
    let at = |s: &mut String, r: usize, c: usize, t: &str| s.push_str(&format!("\x1b[{};{}H{}", r, c, t));
    at(&mut s, 1, 1, "\x1b[7m DUO VIRTUAL TAPE LIBRARY  ·  drive 0 = FreeRTOS on the 700 MHz C906             \x1b[0m");
    at(&mut s, 3, 2, &format!("\x1b[1mLIBRARY\x1b[0m  {}", u.lib.dir));
    if u.lib.tapes.is_empty() { at(&mut s, 5, 3, "(no .tap files: duo-tape mktap or x to export)"); }
    for (k, (n, i)) in u.lib.tapes.iter().enumerate().take(12) {
        let mark = if *n == u.mounted { "◉" } else { " " };
        let line = format!("{mark} {:<20.20} {i}", n);
        at(&mut s, 5 + k, 2, &if k == u.lib.sel { format!("\x1b[7m{line:<44}\x1b[0m") } else { format!("{line:<44}") });
    }
    let c = 49;
    at(&mut s, 3, c, "\x1b[1mDRIVE 0\x1b[0m");
    at(&mut s, 5, c, &format!("tape   {}", if u.mounted.is_empty() { "-" } else { &u.mounted }));
    at(&mut s, 7, c, &format!("{}{}{}", light(u.f & READY != 0, "READY", "42"), light(u.f & BOT != 0 && u.f & BUSY == 0, "BOT", "42"), light(u.f & TM != 0, "TM", "43")));
    at(&mut s, 8, c, &format!("{}{}{}", light(u.f & EOT != 0, "EOT", "41"), light(u.f & BUSY != 0, "BUSY", "43"), light(u.f & ERR != 0, "ERR", "41")));
    at(&mut s, 10, c, &format!("head   {:>8} KB", u.pos_kb));
    let frac = u.pos_kb as f64 * 1024.0 / REEL_BYTES;
    at(&mut s, 11, c, &format!("reel   {} {:.1}%", bar(frac * 20.0, 16), frac * 100.0));
    at(&mut s, 12, c, "       (bar = first 5% of a reel)");
    if !u.busy_note.is_empty() { at(&mut s, 14, c, &format!("\x1b[33m{}\x1b[0m", u.busy_note)); }
    at(&mut s, 18, 2, "\x1b[1mLOG\x1b[0m");
    for (k, l) in u.log.iter().rev().take(4).enumerate() { at(&mut s, 19 + k, 3, &format!("{l:.76}")); }
    at(&mut s, 24, 1, "\x1b[7m ↑↓ select  m mount  x export  r rewind  l load  d list drive  g refresh  q quit \x1b[0m");
    s
}

fn draw(u: &Ui) { let mut o = std::io::stdout(); let _ = o.write_all(frame(u).as_bytes()); let _ = o.flush(); }

fn refresh(d: &Drive, u: &mut Ui) { let (f, v) = d.op(0, 0); u.f = f; u.pos_kb = v; }

pub fn run(d: &Drive, dir: &str, once: bool) {
    let mut u = Ui { lib: Lib { dir: dir.into(), tapes: vec![], sel: 0 }, mounted: std::fs::read_to_string(format!("{dir}/.mounted")).unwrap_or_default().trim().into(), f: 0, pos_kb: 0, log: vec!["library started".into()], busy_note: String::new() };
    u.lib.scan(); refresh(d, &mut u);
    if once { print!("{}", frame(&u)); println!("\x1b[25;1H"); return; }
    let mut saved = [0u8; 128]; let mut raw: [u8; 128];
    unsafe { tcgetattr(0, saved.as_mut_ptr() as *mut c_void); raw = saved; cfmakeraw(raw.as_mut_ptr() as *mut c_void); tcsetattr(0, 0, raw.as_ptr() as *const c_void); }
    print!("\x1b[?25l"); // hide cursor
    let mut stdin = std::io::stdin();
    loop {
        draw(&u);
        let mut pfd = PollFd { fd: 0, events: 1, revents: 0 };
        if unsafe { poll(&mut pfd, 1, 1000) } <= 0 { refresh(d, &mut u); continue; }
        let mut k = [0u8; 8]; let n = stdin.read(&mut k).unwrap_or(0);
        let key = &k[..n];
        match key {
            b"q" | b"\x03" => break,
            b"\x1b[A" | b"k" => { if u.lib.sel > 0 { u.lib.sel -= 1; } }
            b"\x1b[B" | b"j" => { if u.lib.sel + 1 < u.lib.tapes.len() { u.lib.sel += 1; } }
            b"g" => { u.lib.scan(); refresh(d, &mut u); }
            b"l" => { let (f, v) = d.op(1, 0); u.log.push(if f & ERR != 0 { format!("load: error {v}") } else { "load: at load point".into() }); refresh(d, &mut u); }
            b"r" => {
                let start = u.pos_kb; let (f, ms) = d.op(3, 0);
                if f & ERR != 0 { u.log.push("rewind refused (busy?)".into()); continue; }
                let t = Instant::now();
                loop {
                    let (f, _) = d.op(0, 0); u.f = f;
                    let left = (ms as f64 - t.elapsed().as_millis() as f64).max(0.0);
                    u.pos_kb = (start as f64 * left / ms.max(1) as f64) as u32;
                    u.busy_note = format!("REWINDING  {:.1} s", left / 1000.0);
                    draw(&u);
                    if f & BUSY == 0 { break; }
                    std::thread::sleep(Duration::from_millis(80));
                }
                u.busy_note.clear(); refresh(d, &mut u);
                u.log.push(format!("rewind: {start} KB in {:.1} s (300 ips)", t.elapsed().as_secs_f64()));
            }
            b"m" => {
                let Some((name, _)) = u.lib.tapes.get(u.lib.sel).cloned() else { continue };
                let path = format!("{}/{name}", u.lib.dir); let t = Instant::now();
                let r = tap::mount(d, &path, &mut |done, total| {
                    if done % 16 == 0 || done == total { u.busy_note = format!("MOUNTING {name}  {} {done}/{total}", bar(done as f64 / total as f64, 10)); u.pos_kb = 0; draw(&u); }
                });
                u.busy_note.clear();
                match r {
                    Ok(n) => { u.mounted = name.clone(); let _ = std::fs::write(format!("{}/.mounted", u.lib.dir), &name); u.log.push(format!("mount {name}: {n} items in {:.1} s", t.elapsed().as_secs_f64()));
                        d.op(3, 0); loop { let (f, _) = d.op(0, 0); u.f = f; u.busy_note = "REWINDING after mount".into(); draw(&u); if f & BUSY == 0 { break; } std::thread::sleep(Duration::from_millis(100)); } u.busy_note.clear(); }
                    Err(e) => u.log.push(format!("mount {name}: {e}")),
                }
                refresh(d, &mut u);
            }
            b"x" => {
                let name = format!("export-{}.tap", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|x| x.as_secs()).unwrap_or(0));
                let path = format!("{}/{name}", u.lib.dir); let t = Instant::now();
                let r = tap::export(d, &path, &mut |n| { if n % 16 == 0 { u.busy_note = format!("EXPORTING  {n} items"); draw(&u); } });
                u.busy_note.clear();
                match r { Ok(i) => u.log.push(format!("export {name}: {} in {:.1} s", i.line(), t.elapsed().as_secs_f64())), Err(e) => u.log.push(format!("export: {e}")) }
                u.lib.scan(); refresh(d, &mut u);
            }
            b"d" => {
                let (f, v) = d.op(1, 0); if f & ERR != 0 { u.log.push(format!("list: load error {v}")); continue; }
                let (mut files, mut recs, mut bytes) = (0, 0u32, 0u64);
                loop { let (f, v) = d.op(5, 0); if f & ERR != 0 || f & crate::EOM != 0 { break; } if f & TM != 0 { files += 1; } else { recs += 1; bytes += v as u64; } }
                d.op(1, 0);
                u.log.push(format!("drive holds {files} files, {recs} records, {bytes} bytes [{}]", flags(f)));
                refresh(d, &mut u);
            }
            _ => {}
        }
    }
    unsafe { tcsetattr(0, 0, saved.as_ptr() as *const c_void); }
    print!("\x1b[?25h\x1b[0m\x1b[2J\x1b[H");
}
