// Timestamp edges of the Duo's LED (GPIO bank 0x03022000, bit 24) by busy-polling the data register
// through /dev/mem, read-only. Usage: duo-edges SECONDS  -> interval stats in ms.
use std::os::raw::{c_int, c_long, c_void};
use std::{fs::File, os::fd::AsRawFd, time::{Duration, Instant}};
extern "C" { fn mmap(a: *mut c_void, l: usize, p: c_int, f: c_int, fd: c_int, o: c_long) -> *mut c_void; }
const PROT_READ: c_int = 1; const MAP_SHARED: c_int = 1;

fn main() {
    let secs: f64 = std::env::args().nth(1).and_then(|s| s.parse().ok()).unwrap_or(10.0);
    let f = File::open("/dev/mem").expect("open /dev/mem");
    let p = unsafe { mmap(std::ptr::null_mut(), 4096, PROT_READ, MAP_SHARED, f.as_raw_fd(), 0x0302_2000) };
    assert!(p as isize != -1, "mmap failed");
    let dr = p as *const u32;
    let rd = || unsafe { std::ptr::read_volatile(dr) } & (1 << 24) != 0;
    let t0 = Instant::now(); let end = Duration::from_secs_f64(secs);
    let mut last = rd(); let mut edges: Vec<f64> = Vec::new(); let mut polls: u64 = 0;
    while t0.elapsed() < end {
        let v = rd(); polls += 1;
        if v != last { edges.push(t0.elapsed().as_secs_f64() * 1e3); last = v; }
    }
    let iv: Vec<f64> = edges.windows(2).map(|w| w[1] - w[0]).collect();
    if iv.is_empty() { println!("edges={} (no intervals)", edges.len()); return; }
    let n = iv.len() as f64; let mean = iv.iter().sum::<f64>() / n;
    let sd = (iv.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / n).sqrt();
    let mn = iv.iter().cloned().fold(f64::MAX, f64::min); let mx = iv.iter().cloned().fold(0.0, f64::max);
    println!("edges={} intervals={} mean={:.3}ms sd={:.3}ms min={:.3} max={:.3} spread={:.3}ms polls/s={:.0}",
        edges.len(), iv.len(), mean, sd, mn, mx, mx - mn, polls as f64 / secs);
    // Each edge vs the ideal grid (least-squares line through all edges): a sampler that is
    // preempted only ever sees edges late, so early/late asymmetry shows who is jittering.
    let k: Vec<f64> = (0..edges.len()).map(|i| i as f64).collect();
    let (mk, me) = (k.iter().sum::<f64>() / k.len() as f64, edges.iter().sum::<f64>() / edges.len() as f64);
    let slope = k.iter().zip(&edges).map(|(a, b)| (a - mk) * (b - me)).sum::<f64>() / k.iter().map(|a| (a - mk).powi(2)).sum::<f64>();
    let dev: Vec<f64> = k.iter().zip(&edges).map(|(a, b)| b - (me + slope * (a - mk))).collect();
    let base = dev.iter().cloned().fold(f64::MAX, f64::min);
    let late: Vec<f64> = dev.iter().map(|d| d - base).collect(); // lateness vs the earliest-seen edge
    let mut sorted = late.clone(); sorted.sort_by(|a, b| a.partial_cmp(b).unwrap());
    println!("grid period={:.4}ms  lateness vs earliest edge: median={:.3}ms max={:.3}ms; edges within 0.1 ms of grid: {}/{}",
        slope, sorted[sorted.len() / 2], sorted[sorted.len() - 1], late.iter().filter(|&&x| x < 0.1).count(), late.len());
}
