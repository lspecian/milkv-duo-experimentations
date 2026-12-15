//! Vector tests for the Milk-V Duo's T-Head C906 (RVV draft 0.7.1, "XTheadVector").
//!
//! No compiler here can emit 0.7.1 vector code, so every vector instruction is
//! hand-encoded as a raw `.word`. Base (scalar) instructions are normal assembly.
use std::arch::asm;
use std::hint::black_box;
use std::time::Instant;

// Integer register numbers used in the encodings.
const ZERO: u32 = 0;
const T0: u32 = 5;
const T1: u32 = 6;
const A0: u32 = 10;
const A1: u32 = 11;
const A2: u32 = 12;
const A3: u32 = 13;

/// vtype for RVV 0.7.1: vlmul in bits [1:0], vsew in bits [4:2] (vediv [6:5] = 0).
const fn vtype07(sew: u32, lmul: u32) -> u32 {
    let vsew = match sew { 8 => 0, 16 => 1, 32 => 2, _ => 3 };
    let vlmul = match lmul { 1 => 0, 2 => 1, 4 => 2, _ => 3 };
    (vsew << 2) | vlmul
}
/// vtype for ratified RVV 1.0: vlmul in [2:0], vsew in [5:3] (ta/ma = 0).
const fn vtype10(sew: u32, lmul: u32) -> u32 {
    let vsew = match sew { 8 => 0, 16 => 1, 32 => 2, _ => 3 };
    let vlmul = match lmul { 1 => 0, 2 => 1, 4 => 2, _ => 3 };
    (vsew << 3) | vlmul
}

/// vsetvli rd, rs1, vtype
const fn vsetvli(rd: u32, rs1: u32, vtype: u32) -> u32 {
    (vtype << 20) | (rs1 << 15) | (0b111 << 12) | (rd << 7) | 0x57
}
/// vle.v vd, (rs1)  -- unit-stride load of SEW-wide elements, unmasked
const fn vle(vd: u32, rs1: u32) -> u32 {
    (1 << 25) | (rs1 << 15) | (0b111 << 12) | (vd << 7) | 0x07
}
/// vse.v vs3, (rs1)
const fn vse(vs3: u32, rs1: u32) -> u32 {
    (1 << 25) | (rs1 << 15) | (0b111 << 12) | (vs3 << 7) | 0x27
}
/// Generic unmasked OP-V instruction.
const fn opv(funct6: u32, vs2: u32, vs1: u32, funct3: u32, vd: u32) -> u32 {
    (funct6 << 26) | (1 << 25) | (vs2 << 20) | (vs1 << 15) | (funct3 << 12) | (vd << 7) | 0x57
}
const OPIVV: u32 = 0b000;
const OPFVV: u32 = 0b001;
const OPIVI: u32 = 0b011;
/// vadd.vv vd, vs2, vs1
const fn vadd_vv(vd: u32, vs2: u32, vs1: u32) -> u32 { opv(0b000000, vs2, vs1, OPIVV, vd) }
/// vfmacc.vv vd, vs1, vs2   (vd += vs1 * vs2)
const fn vfmacc_vv(vd: u32, vs1: u32, vs2: u32) -> u32 { opv(0b101100, vs2, vs1, OPFVV, vd) }
/// vmv.v.i vd, 0
const fn vmv_v_0(vd: u32) -> u32 { opv(0b010111, 0, 0, OPIVI, vd) }
/// vfredsum.vs vd, vs2, vs1   (vd[0] = sum(vs2) + vs1[0])
const fn vfredsum_vs(vd: u32, vs2: u32, vs1: u32) -> u32 { opv(0b000001, vs2, vs1, OPFVV, vd) }

/// vsetvli t0, zero, VT (vl = VLMAX), then read back vl and the vtype CSR.
macro_rules! vlmax {
    ($vt:expr) => {{
        let vl: usize;
        let vtype: usize;
        unsafe {
            asm!(".word {i}", "csrr {t}, 0xc21",
                 i = const vsetvli(T0, ZERO, $vt), t = out(reg) vtype, out("t0") vl,
                 options(nostack));
        }
        (vl, vtype)
    }};
}

/// c[i] = a[i] + b[i], strip-mined with e32 m1.
fn add_i32_vec(a: &[i32], b: &[i32], c: &mut [i32]) {
    assert!(a.len() == b.len() && b.len() == c.len() && !a.is_empty());
    unsafe {
        asm!(
            "2:",
            ".word {setvl}",
            ".word {lda}",
            ".word {ldb}",
            ".word {add}",
            ".word {st}",
            "slli t1, t0, 2",
            "add a1, a1, t1",
            "add a2, a2, t1",
            "add a3, a3, t1",
            "sub a0, a0, t0",
            "bnez a0, 2b",
            setvl = const vsetvli(T0, A0, vtype07(32, 1)),
            lda = const vle(1, A1),
            ldb = const vle(2, A2),
            add = const vadd_vv(3, 1, 2),
            st = const vse(3, A3),
            inout("a0") a.len() => _, inout("a1") a.as_ptr() => _,
            inout("a2") b.as_ptr() => _, inout("a3") c.as_mut_ptr() => _,
            out("t0") _, out("t1") _, options(nostack),
        );
    }
}

/// Dot product with e32 m4 (16 floats per instruction on VLEN=128).
/// n must be a multiple of `vlmax_m4`: 0.7.1 zeroes tail elements, which would
/// wipe accumulator lanes on a short last chunk.
fn dot_f32_vec(a: &[f32], b: &[f32], vlmax_m4: usize) -> f32 {
    assert!(a.len() == b.len() && !a.is_empty() && a.len() % vlmax_m4 == 0);
    let mut out = 0f32;
    unsafe {
        asm!(
            ".word {setmax}",
            ".word {zacc}",
            "2:",
            ".word {lda}",
            ".word {ldb}",
            ".word {fma}",
            "slli t1, t0, 2",
            "add a1, a1, t1",
            "add a2, a2, t1",
            "sub a0, a0, t0",
            "bnez a0, 2b",
            ".word {zres}",
            ".word {red}",
            "li t1, 1",
            ".word {set1}",
            ".word {st}",
            setmax = const vsetvli(T0, ZERO, vtype07(32, 4)),
            zacc = const vmv_v_0(8),
            lda = const vle(16, A1),
            ldb = const vle(20, A2),
            fma = const vfmacc_vv(8, 16, 20),
            zres = const vmv_v_0(24),
            red = const vfredsum_vs(24, 8, 24),
            set1 = const vsetvli(T0, T1, vtype07(32, 1)),
            st = const vse(24, A3),
            inout("a0") a.len() => _, inout("a1") a.as_ptr() => _,
            inout("a2") b.as_ptr() => _, in("a3") &mut out as *mut f32,
            out("t0") _, out("t1") _, options(nostack),
        );
    }
    out
}

fn dot_f32_scalar(a: &[f32], b: &[f32]) -> f32 {
    let mut s = 0f32;
    for i in 0..a.len() {
        s += a[i] * b[i];
    }
    s
}

fn add_i32_scalar(a: &[i32], b: &[i32], c: &mut [i32]) {
    for i in 0..a.len() {
        c[i] = a[i].wrapping_add(b[i]);
    }
}

fn time<F: FnMut()>(reps: usize, mut f: F) -> f64 {
    f(); // warm caches
    let t = Instant::now();
    for _ in 0..reps {
        f();
    }
    t.elapsed().as_secs_f64()
}

fn main() {
    println!("== 1. Does vsetvli run, and what is VLEN? (RVV 0.7.1 encoding)");
    let mut vlmax_e32m4 = 0;
    for &(sew, lmul) in &[(8, 1), (16, 1), (32, 1), (64, 1), (32, 4), (32, 8)] {
        let (vl, vtype) = match (sew, lmul) {
            (8, 1) => vlmax!(vtype07(8, 1)),
            (16, 1) => vlmax!(vtype07(16, 1)),
            (32, 1) => vlmax!(vtype07(32, 1)),
            (64, 1) => vlmax!(vtype07(64, 1)),
            (32, 4) => vlmax!(vtype07(32, 4)),
            _ => vlmax!(vtype07(32, 8)),
        };
        if (sew, lmul) == (32, 4) {
            vlmax_e32m4 = vl;
        }
        println!("  e{sew:<2} m{lmul}: vl = {vl:<3}  vtype = {vtype:#x}  -> VLEN = {} bits", vl * sew / lmul);
    }

    println!("\n== 2. The same request in ratified RVV 1.0 encoding (e32 m1)");
    let (vl, vtype) = vlmax!(vtype10(32, 1));
    println!(
        "  vtype field {:#x}: vl = {vl}, vtype = {vtype:#x}, vill = {}",
        vtype10(32, 1),
        vtype >> 63
    );
    println!("  (0.7.1 reads those bits as SEW=128: unsupported, so vill is set and vl = 0)");

    println!("\n== 3. Correctness");
    let n = 4096;
    let ai: Vec<i32> = (0..n as i32).map(|i| i * 3 - 7).collect();
    let bi: Vec<i32> = (0..n as i32).map(|i| 1000 - i).collect();
    let mut cv = vec![0i32; n];
    let mut cs = vec![0i32; n];
    add_i32_vec(&ai, &bi, &mut cv);
    add_i32_scalar(&ai, &bi, &mut cs);
    let odd = 1003; // also a length that isn't a multiple of VLMAX
    let mut cv_odd = vec![0i32; odd];
    add_i32_vec(&ai[..odd], &bi[..odd], &mut cv_odd);
    println!(
        "  vadd i32, n={n}: {} | n={odd} (short last chunk): {}",
        if cv == cs { "matches scalar" } else { "MISMATCH" },
        if cv_odd[..] == cs[..odd] { "matches scalar" } else { "MISMATCH" }
    );
    // Small integers in f32: every product and partial sum is exact, so the
    // vector (reordered) sum must equal the scalar sum bit for bit.
    let af: Vec<f32> = (0..n).map(|i| (i % 7) as f32).collect();
    let bf: Vec<f32> = (0..n).map(|i| (i % 5) as f32).collect();
    let dv = dot_f32_vec(&af, &bf, vlmax_e32m4);
    let ds = dot_f32_scalar(&af, &bf);
    println!("  vfmacc dot f32, n={n}: vector {dv} scalar {ds} -> {}", if dv == ds { "matches" } else { "MISMATCH" });
    let mut bad = 0;
    for _ in 0..2000 {
        if dot_f32_vec(black_box(&af), black_box(&bf), vlmax_e32m4) != ds {
            bad += 1;
        }
    }
    println!("  2000 repeats (context switches may hit vector state): {bad} wrong");

    println!("\n== 3b. Tail policy: what happens to elements past vl?");
    // Fill v4 with -1 at VLMAX, run vadd v4 = v4 + v4 with vl = 2, store all 4 lanes.
    let mut lanes = [0i32; 4];
    unsafe {
        asm!(
            ".word {setmax}",
            ".word {ones}",
            "li t1, 2",
            ".word {set2}",
            ".word {add}",
            ".word {setmax}",
            ".word {st}",
            setmax = const vsetvli(T0, ZERO, vtype07(32, 1)),
            ones = const opv(0b010111, 0, 0b11111, OPIVI, 4), // vmv.v.i v4, -1
            set2 = const vsetvli(T0, T1, vtype07(32, 1)),
            add = const vadd_vv(4, 4, 4),
            st = const vse(4, A3),
            in("a3") lanes.as_mut_ptr(), out("t0") _, out("t1") _, options(nostack),
        );
    }
    println!(
        "  after vl=2 op on [-1,-1,-1,-1]: {lanes:?} -> tail {}",
        if lanes[2] == 0 && lanes[3] == 0 { "ZEROED (0.7.1 policy)" } else if lanes[2] == -1 { "undisturbed" } else { "other" }
    );

    println!("\n== 4. Speed (n={n}, 16 KB per array, fits in L1)");
    let reps = 20000;
    let flops = 2.0 * n as f64 * reps as f64;
    let ts = time(reps, || { black_box(dot_f32_scalar(black_box(&af), black_box(&bf))); });
    let tv = time(reps, || { black_box(dot_f32_vec(black_box(&af), black_box(&bf), vlmax_e32m4)); });
    println!("  dot f32 scalar: {:7.1} ms  {:6.0} MFLOP/s", ts * 1e3, flops / ts / 1e6);
    println!("  dot f32 vector: {:7.1} ms  {:6.0} MFLOP/s  ({:.1}x)", tv * 1e3, flops / tv / 1e6, ts / tv);
    let ops = n as f64 * reps as f64;
    let ts = time(reps, || { add_i32_scalar(black_box(&ai), black_box(&bi), black_box(&mut cs)); });
    let tv = time(reps, || { add_i32_vec(black_box(&ai), black_box(&bi), black_box(&mut cv)); });
    println!("  add i32 scalar: {:7.1} ms  {:6.0} Mop/s", ts * 1e3, ops / ts / 1e6);
    println!("  add i32 vector: {:7.1} ms  {:6.0} Mop/s  ({:.1}x)", tv * 1e3, ops / tv / 1e6, ts / tv);
}
