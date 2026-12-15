//! Tiny Prometheus exporter for the Milk-V Duo. Standard library only.
//! Serves GET /metrics on 0.0.0.0:8080 (override with first arg, e.g. 0.0.0.0:9100).

use std::fmt::Write as _;
use std::fs::{self, OpenOptions};
use std::io::{BufRead, BufReader, Read, Write};
use std::os::raw::{c_int, c_ulong};
use std::os::unix::io::AsRawFd;
use std::net::{TcpListener, TcpStream};
use std::time::Duration;

const DASHBOARD: &str = include_str!("dashboard.html");

extern "C" {
    fn ioctl(fd: c_int, req: c_ulong, ...) -> c_int;
}

const I2C_SLAVE: c_ulong = 0x0703;

// Mailbox to FreeRTOS on the second core (our firmware build, see ../duo-mbox and ../fip).
const RTOS_SEND_WAIT: c_ulong = 0x4008_7202; // _IOW('r', 2, unsigned long)
const CMD_TICKS: u8 = 0x11; // reply: xTaskGetTickCount() at 200 Hz
const CMD_BLINK: u8 = 0x12; // param: LED half-period ms (0 = stop); reply: toggles so far
#[repr(C, packed)]
struct Cmdqu { ip_id: u8, cmd_and_block: u8, mstime: u16, param: u32 }
#[repr(C, align(8))]
struct Aligned(Cmdqu);

fn mbox(cmd: u8, param: u32) -> Option<u32> {
    let f = OpenOptions::new().read(true).write(true).open("/dev/cvi-rtos-cmdqu").ok()?;
    let mut c = Aligned(Cmdqu { ip_id: 0, cmd_and_block: cmd, mstime: 100, param });
    let r = unsafe { ioctl(f.as_raw_fd(), RTOS_SEND_WAIT, &mut c as *mut Aligned) };
    if r < 0 { None } else { Some(c.0.param) }
}

/// Blink half-period last set through this server (FreeRTOS boots with the blink off).
static BLINK_MS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

fn rtos_json(toggles: Option<u32>) -> String {
    let ms = BLINK_MS.load(std::sync::atomic::Ordering::Relaxed);
    match mbox(CMD_TICKS, 0) {
        Some(t) => format!("{{\"ok\":true,\"ticks\":{t},\"hz\":200,\"blink_ms\":{ms},\"toggles\":{}}}",
            toggles.map(|x| x.to_string()).unwrap_or_else(|| "null".into())),
        None => "{\"ok\":false}".into(),
    }
}

/// Sensirion CRC-8 (poly 0x31, init 0xFF).
fn crc8(d: &[u8]) -> u8 {
    let mut c = 0xFFu8;
    for &x in d {
        c ^= x;
        for _ in 0..8 {
            c = if c & 0x80 != 0 { (c << 1) ^ 0x31 } else { c << 1 };
        }
    }
    c
}

/// One SHT3x single-shot measurement (high repeatability, no clock stretching)
/// on /dev/i2c-0 at 0x44 (GP0 = SCL, GP1 = SDA). Returns (°C, %RH); None if absent.
fn sht3x() -> Option<(f64, f64)> {
    let mut f = OpenOptions::new().read(true).write(true).open("/dev/i2c-0").ok()?;
    if unsafe { ioctl(f.as_raw_fd(), I2C_SLAVE, 0x44 as c_ulong) } < 0 {
        return None;
    }
    f.write_all(&[0x24, 0x00]).ok()?;
    std::thread::sleep(Duration::from_millis(20));
    let mut b = [0u8; 6];
    f.read_exact(&mut b).ok()?;
    if crc8(&b[0..2]) != b[2] || crc8(&b[3..5]) != b[5] {
        return None;
    }
    let t = u16::from_be_bytes([b[0], b[1]]) as f64;
    let h = u16::from_be_bytes([b[3], b[4]]) as f64;
    Some((-45.0 + 175.0 * t / 65535.0, 100.0 * h / 65535.0))
}

fn read(path: &str) -> Option<String> {
    fs::read_to_string(path).ok()
}

fn metrics() -> String {
    let mut out = String::new();

    if let Some(t) = read("/sys/class/thermal/thermal_zone0/temp")
        .and_then(|s| s.trim().parse::<f64>().ok())
    {
        out += "# HELP duo_temperature_celsius SoC temperature (thermal_zone0).\n";
        out += "# TYPE duo_temperature_celsius gauge\n";
        let _ = writeln!(out, "duo_temperature_celsius {}", t / 1000.0);
    }

    if let Some(t) = mbox(CMD_TICKS, 0) {
        out += "# HELP duo_rtos_uptime_seconds FreeRTOS uptime on the second core (tick count / 200 Hz, via mailbox).\n";
        out += "# TYPE duo_rtos_uptime_seconds counter\n";
        let _ = writeln!(out, "duo_rtos_uptime_seconds {:.3}", t as f64 / 200.0);
    }

    if let Some((t, h)) = sht3x() {
        out += "# HELP duo_room_temperature_celsius Air temperature from the SHT3x on I2C bus 0.\n";
        out += "# TYPE duo_room_temperature_celsius gauge\n";
        let _ = writeln!(out, "duo_room_temperature_celsius {t:.2}");
        out += "# HELP duo_room_humidity_percent Relative humidity from the SHT3x on I2C bus 0.\n";
        out += "# TYPE duo_room_humidity_percent gauge\n";
        let _ = writeln!(out, "duo_room_humidity_percent {h:.1}");
    }

    if let Some(up) = read("/proc/uptime")
        .and_then(|s| s.split_whitespace().next().and_then(|v| v.parse::<f64>().ok()))
    {
        out += "# HELP duo_uptime_seconds Seconds since boot.\n";
        out += "# TYPE duo_uptime_seconds counter\n";
        let _ = writeln!(out, "duo_uptime_seconds {up}");
    }

    if let Some(la) = read("/proc/loadavg") {
        let v: Vec<&str> = la.split_whitespace().collect();
        if v.len() >= 3 {
            out += "# HELP duo_load Load average.\n# TYPE duo_load gauge\n";
            for (w, val) in ["1m", "5m", "15m"].iter().zip(&v[..3]) {
                let _ = writeln!(out, "duo_load{{window=\"{w}\"}} {val}");
            }
        }
    }

    if let Some(mi) = read("/proc/meminfo") {
        out += "# HELP duo_memory_bytes Memory from /proc/meminfo.\n# TYPE duo_memory_bytes gauge\n";
        for line in mi.lines() {
            let mut it = line.split_whitespace();
            let (Some(k), Some(v)) = (it.next(), it.next()) else { continue };
            let k = k.trim_end_matches(':');
            if matches!(k, "MemTotal" | "MemFree" | "MemAvailable" | "Buffers" | "Cached") {
                if let Ok(kb) = v.parse::<u64>() {
                    let _ = writeln!(out, "duo_memory_bytes{{kind=\"{k}\"}} {}", kb * 1024);
                }
            }
        }
    }

    out
}

fn esc(s: &str) -> String {
    s.chars().flat_map(|c| match c {
        '"' => vec!['\\', '"'],
        '\\' => vec!['\\', '\\'],
        c if (c as u32) < 0x20 => vec![' '],
        c => vec![c],
    }).collect()
}

/// Process list for the dashboard's top panel, as JSON. Raw CPU ticks only:
/// the browser turns them into %CPU from the difference between two polls.
fn top() -> String {
    let total: u64 = read("/proc/stat")
        .and_then(|s| s.lines().next().map(|l| l.split_whitespace().skip(1).filter_map(|v| v.parse::<u64>().ok()).sum()))
        .unwrap_or(0);
    let release = read("/proc/sys/kernel/osrelease").unwrap_or_default();
    let mut out = format!(
        "{{\"kernel\":\"Linux {}\",\"arch\":\"{}\",\"total\":{total},\"procs\":[",
        esc(release.trim()),
        std::env::consts::ARCH
    );
    let mut first = true;
    for e in fs::read_dir("/proc").into_iter().flatten().flatten() {
        let name = e.file_name();
        let Some(pid) = name.to_str().and_then(|n| n.parse::<u32>().ok()) else { continue };
        let Some(stat) = read(&format!("/proc/{pid}/stat")) else { continue };
        let (Some(a), Some(b)) = (stat.find('('), stat.rfind(')')) else { continue };
        let comm = &stat[a + 1..b];
        let f: Vec<&str> = stat[b + 1..].split_whitespace().collect();
        if f.len() < 22 {
            continue;
        }
        let ticks = f[11].parse::<u64>().unwrap_or(0) + f[12].parse::<u64>().unwrap_or(0);
        let rss_kb = f[21].parse::<u64>().unwrap_or(0) * 4;
        let kthread = read(&format!("/proc/{pid}/cmdline")).map_or(true, |c| c.is_empty());
        let _ = write!(
            out,
            "{}{{\"pid\":{pid},\"cmd\":\"{}\",\"s\":\"{}\",\"t\":{ticks},\"rss\":{rss_kb},\"k\":{kthread}}}",
            if first { "" } else { "," },
            esc(comm),
            f[0]
        );
        first = false;
    }
    out += "]}";
    out
}

fn handle(mut s: TcpStream) {
    let _ = s.set_read_timeout(Some(Duration::from_secs(2)));
    let mut line = String::new();
    if BufReader::new(&s).read_line(&mut line).is_err() {
        return;
    }
    let path = line.split_whitespace().nth(1).unwrap_or("");
    let (status, ctype, body) = match path {
        "/metrics" => ("200 OK", "text/plain; version=0.0.4", metrics()),
        "/" => ("200 OK", "text/html; charset=utf-8", DASHBOARD.to_string()),
        "/top" => ("200 OK", "application/json", top()),
        "/rtos" => ("200 OK", "application/json", rtos_json(None)),
        p if p.starts_with("/rtos/blink?ms=") => {
            match p["/rtos/blink?ms=".len()..].parse::<u32>() {
                Ok(ms) if ms <= 10_000 => {
                    let t = mbox(CMD_BLINK, ms);
                    if t.is_some() { BLINK_MS.store(ms, std::sync::atomic::Ordering::Relaxed); }
                    ("200 OK", "application/json", rtos_json(t))
                }
                _ => ("400 Bad Request", "text/plain", "ms must be 0..=10000\n".to_string()),
            }
        }
        _ => ("404 Not Found", "text/plain", "not found\n".to_string()),
    };
    let _ = write!(
        s,
        "HTTP/1.1 {status}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
}

fn main() {
    let addr = std::env::args().nth(1).unwrap_or_else(|| "0.0.0.0:8080".into());
    let listener = TcpListener::bind(&addr).expect("bind");
    eprintln!("duo-metrics listening on {addr}");
    for s in listener.incoming().flatten() {
        handle(s);
    }
}
