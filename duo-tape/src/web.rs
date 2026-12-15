// The tape library in a browser: `duo-tape web [DIR] [PORT]` (default /root/tapes, 8081).
// std-only HTTP like duo-metrics. One worker thread owns the drive for long jobs (mount, export,
// list, rewind); state polls never wait on it and show the last known lamps plus job progress.
use crate::{tap, Drive, BUSY, EOM, ERR, TM};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::Instant;

unsafe impl Send for Drive {}

#[derive(Default)]
struct State { flags: u32, pos_kb: u32, mounted: String, job: String, log: Vec<String> }

struct App { dir: String, drive: Mutex<Drive>, st: Mutex<State> }

fn tapes_json(dir: &str) -> String {
    let mut v: Vec<String> = std::fs::read_dir(dir).map(|r| r.filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().to_string()).filter(|n| n.ends_with(".tap")).collect()).unwrap_or_default();
    v.sort();
    let items: Vec<String> = v.iter().filter_map(|n| tap::Info::of(&format!("{dir}/{n}")).ok().map(|i| format!("{{\"name\":{},\"files\":{},\"records\":{},\"bytes\":{}}}", js(n), i.files, i.records, i.bytes))).collect();
    format!("[{}]", items.join(","))
}
fn js(s: &str) -> String { format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\"")) }
fn safe(n: &str) -> bool { !n.is_empty() && n.len() < 80 && !n.starts_with('.') && n.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c)) }
fn unq(s: &str) -> String {
    let b = s.as_bytes(); let mut o = vec![]; let mut i = 0;
    while i < b.len() { if b[i] == b'%' && i + 2 < b.len() { if let Ok(x) = u8::from_str_radix(&s[i + 1..i + 3], 16) { o.push(x); i += 3; continue; } } o.push(if b[i] == b'+' { b' ' } else { b[i] }); i += 1; }
    String::from_utf8_lossy(&o).into()
}

fn log(app: &App, m: String) { let mut s = app.st.lock().unwrap(); s.log.push(m); let n = s.log.len(); if n > 40 { s.log.drain(..n - 40); } }
fn set_job(app: &App, j: String) { app.st.lock().unwrap().job = j; }
fn refresh(app: &App, d: &Drive) { let (f, v) = d.op(0, 0); let mut s = app.st.lock().unwrap(); s.flags = f; s.pos_kb = v; }

fn start(app: &Arc<App>, what: &str, arg: String) -> bool {
    if !app.st.lock().unwrap().job.is_empty() { return false; }
    set_job(app, format!("{what}…"));
    let app = app.clone(); let what = what.to_string();
    std::thread::spawn(move || {
        let d = app.drive.lock().unwrap();
        let t = Instant::now();
        match what.as_str() {
            "load" => { let (f, v) = d.op(1, 0); log(&app, if f & ERR != 0 { if f & BUSY != 0 { "load: drive busy".into() } else { format!("load: error {v}") } } else { "load: at load point".into() }); }
            "rewind" => {
                let start = app.st.lock().unwrap().pos_kb; let (f, ms) = d.op(3, 0);
                if f & ERR != 0 { log(&app, "rewind refused".into()); } else {
                    loop {
                        let (f, _) = d.op(0, 0);
                        let left = (ms as f64 - t.elapsed().as_millis() as f64).max(0.0);
                        { let mut s = app.st.lock().unwrap(); s.flags = f; s.pos_kb = (start as f64 * left / ms.max(1) as f64) as u32; s.job = format!("REWINDING {:.1} s", left / 1000.0); }
                        if f & BUSY == 0 { break; }
                        std::thread::sleep(std::time::Duration::from_millis(80));
                    }
                    log(&app, format!("rewind: {start} KB in {:.1} s (300 ips)", t.elapsed().as_secs_f64()));
                }
            }
            "mount" => {
                let r = tap::mount(&d, &format!("{}/{arg}", app.dir), &mut |done, total| { if done % 8 == 0 || done == total { set_job(&app, format!("MOUNTING {arg}: {done}/{total} items ({:.0}%)", done as f64 * 100.0 / total as f64)); refresh(&app, &d); } });
                match r {
                    Ok(n) => { app.st.lock().unwrap().mounted = arg.clone(); let _ = std::fs::write(format!("{}/.mounted", app.dir), &arg); log(&app, format!("mount {arg}: {n} items in {:.1} s", t.elapsed().as_secs_f64()));
                        let (_, ms) = d.op(3, 0); let t2 = Instant::now();
                        loop { let (f, _) = d.op(0, 0); if f & BUSY == 0 { break; } set_job(&app, format!("REWINDING after mount {:.1} s", (ms as f64 - t2.elapsed().as_millis() as f64).max(0.0) / 1000.0)); std::thread::sleep(std::time::Duration::from_millis(100)); } }
                    Err(e) => log(&app, format!("mount {arg}: {e}")),
                }
            }
            "export" => {
                let name = format!("export-{}.tap", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|x| x.as_secs()).unwrap_or(0));
                let r = tap::export(&d, &format!("{}/{name}", app.dir), &mut |n| { if n % 8 == 0 { set_job(&app, format!("EXPORTING: {n} items")); refresh(&app, &d); } });
                match r { Ok(i) => log(&app, format!("export {name}: {} in {:.1} s", i.line(), t.elapsed().as_secs_f64())), Err(e) => log(&app, format!("export: {e}")) }
            }
            "list" => {
                let (f, v) = d.op(1, 0);
                if f & ERR != 0 { log(&app, if f & BUSY != 0 { "list: drive busy (rewinding)".into() } else { format!("list: load error {v}") }); } else {
                    let (mut files, mut recs, mut bytes) = (0, 0u32, 0u64);
                    loop { let (f, v) = d.op(5, 0); if f & ERR != 0 || f & EOM != 0 { break; } if f & TM != 0 { files += 1; } else { recs += 1; bytes += v as u64; } if recs % 16 == 0 { set_job(&app, format!("LISTING: {recs} records")); } }
                    d.op(1, 0);
                    log(&app, format!("drive holds {files} files, {recs} records, {bytes} bytes"));
                }
            }
            _ => {}
        }
        refresh(&app, &d);
        set_job(&app, String::new());
    });
    true
}

fn reply(s: &mut TcpStream, code: &str, ctype: &str, body: &[u8], extra: &str) {
    let _ = write!(s, "HTTP/1.1 {code}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nCache-Control: no-store\r\n{extra}Connection: close\r\n\r\n", body.len());
    let _ = s.write_all(body);
}

fn handle(app: &Arc<App>, mut s: TcpStream) {
    let mut r = BufReader::new(s.try_clone().unwrap());
    let mut line = String::new(); if r.read_line(&mut line).is_err() { return; }
    let mut parts = line.split_whitespace(); let method = parts.next().unwrap_or(""); let target = parts.next().unwrap_or("/");
    let mut len = 0usize;
    loop { let mut h = String::new(); if r.read_line(&mut h).unwrap_or(0) == 0 || h == "\r\n" { break; } if let Some(v) = h.to_ascii_lowercase().strip_prefix("content-length:") { len = v.trim().parse().unwrap_or(0); } }
    let (path, q) = target.split_once('?').unwrap_or((target, ""));
    let name = q.split('&').find_map(|kv| kv.strip_prefix("name=")).map(unq).unwrap_or_default();
    match (method, path) {
        ("GET", "/") => reply(&mut s, "200 OK", "text/html; charset=utf-8", include_str!("web.html").as_bytes(), ""),
        ("GET", "/api/state") => {
            if let Ok(d) = app.drive.try_lock() { refresh(app, &d); }
            let st = app.st.lock().unwrap();
            let body = format!("{{\"flags\":{},\"pos_kb\":{},\"mounted\":{},\"job\":{},\"log\":[{}],\"tapes\":{}}}", st.flags, st.pos_kb, js(&st.mounted), js(&st.job), st.log.iter().map(|l| js(l)).collect::<Vec<_>>().join(","), tapes_json(&app.dir));
            drop(st);
            reply(&mut s, "200 OK", "application/json", body.as_bytes(), "");
        }
        ("POST", "/api/load") | ("POST", "/api/rewind") | ("POST", "/api/list") | ("POST", "/api/export") => {
            let ok = start(app, &path[5..], String::new());
            reply(&mut s, if ok { "202 Accepted" } else { "409 Conflict" }, "text/plain", if ok { b"started" } else { b"busy" }, "");
        }
        ("POST", "/api/mount") if safe(&name) && name.ends_with(".tap") => {
            let ok = start(app, "mount", name);
            reply(&mut s, if ok { "202 Accepted" } else { "409 Conflict" }, "text/plain", if ok { b"started" } else { b"busy" }, "");
        }
        ("POST", "/api/upload") if len > 0 && len <= 8 << 20 => {
            let mut body = vec![0u8; len]; if r.read_exact(&mut body).is_err() { return; }
            let base: String = name.chars().map(|c| if c.is_ascii_alphanumeric() || "._-".contains(c) { c } else { '_' }).collect();
            let base = base.trim_start_matches('.').to_string();
            let out = if base.ends_with(".tap") { base.clone() } else { format!("{}.tap", base) };
            if !safe(&out) { return reply(&mut s, "400 Bad Request", "text/plain", b"bad name", ""); }
            let items = if base.ends_with(".tap") && tap::parse_bytes(&body).is_ok() { tap::parse_bytes(&body).unwrap() }
                        else { let mut v: Vec<tap::Item> = body.chunks(4096).map(|c| tap::Item::Rec(c.to_vec())).collect(); v.push(tap::Item::Mark); v };
            let ok = tap::write_items(&format!("{}/{out}", app.dir), &items).is_ok();
            log(app, format!("library: added {out} ({} bytes)", body.len()));
            reply(&mut s, if ok { "200 OK" } else { "500 Internal Server Error" }, "text/plain", out.as_bytes(), "");
        }
        ("GET", p) if p.starts_with("/tapes/") && safe(&unq(&p[7..])) => {
            let n = unq(&p[7..]);
            match std::fs::read(format!("{}/{n}", app.dir)) {
                Ok(b) => reply(&mut s, "200 OK", "application/octet-stream", &b, &format!("Content-Disposition: attachment; filename=\"{n}\"\r\n")),
                Err(_) => reply(&mut s, "404 Not Found", "text/plain", b"no such tape", ""),
            }
        }
        _ => reply(&mut s, "404 Not Found", "text/plain", b"not found", ""),
    }
}

pub fn run(d: Drive, dir: &str, port: u16) {
    let _ = std::fs::create_dir_all(dir);
    let mounted = std::fs::read_to_string(format!("{dir}/.mounted")).unwrap_or_default().trim().to_string();
    let app = Arc::new(App { dir: dir.into(), drive: Mutex::new(d), st: Mutex::new(State { mounted, log: vec!["web library started".into()], ..Default::default() }) });
    let l = TcpListener::bind(("0.0.0.0", port)).expect("bind");
    eprintln!("duo-tape web: http://0.0.0.0:{port}/  library {dir}");
    for c in l.incoming().flatten() { let app = app.clone(); std::thread::spawn(move || handle(&app, c)); }
}
