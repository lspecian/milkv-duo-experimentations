// Same kernels as duo-vector (Rust, hand-encoded RVV 0.7.1), as plain C.
// Built twice with T-Head's Xuantie GCC 10.2:
//   scalar: -march=rv64gc            vector: -march=rv64gcv0p7_xthead
// and left to the compiler's auto-vectorizer. See build.sh.
#include <stdint.h>
#include <stdio.h>
#include <time.h>

#define N 4096
#define REPS 20000

static float af[N], bf[N];
static int32_t ai[N], bi[N], ci[N];

__attribute__((noinline)) float dot_f32(const float *restrict a, const float *restrict b, int n) {
    float s = 0.0f;
    for (int i = 0; i < n; i++) s += a[i] * b[i];
    return s;
}

__attribute__((noinline)) void add_i32(const int32_t *restrict a, const int32_t *restrict b,
                                       int32_t *restrict c, int n) {
    for (int i = 0; i < n; i++) c[i] = a[i] + b[i];
}

#ifdef USE_INTRIN
#include <riscv_vector.h>
// Vendor intrinsics (T-Head GCC 10.2). Whole e32m4 chunks for the dot product,
// like the Rust version, because 0.7.1 zeroes tail lanes.
__attribute__((noinline)) float dot_f32_intrin(const float *a, const float *b, int n) {
    size_t vl = vsetvlmax_e32m4();
    vfloat32m4_t acc = vfmv_v_f_f32m4(0.0f, vl);
    for (int i = 0; i < n; i += vl)
        acc = vfmacc_vv_f32m4(acc, vle32_v_f32m4(a + i, vl), vle32_v_f32m4(b + i, vl), vl);
    vfloat32m1_t zero = vfmv_v_f_f32m1(0.0f, vsetvlmax_e32m1());
    vfloat32m1_t sum = vfredusum_vs_f32m4_f32m1(zero, acc, zero, vl);
    return vfmv_f_s_f32m1_f32(sum);
}

__attribute__((noinline)) void add_i32_intrin(const int32_t *a, const int32_t *b, int32_t *c, int n) {
    for (int i = 0; i < n;) {
        size_t vl = vsetvl_e32m1(n - i);
        vse32_v_i32m1(c + i, vadd_vv_i32m1(vle32_v_i32m1(a + i, vl), vle32_v_i32m1(b + i, vl), vl), vl);
        i += vl;
    }
}
#define DOT dot_f32_intrin
#define ADD add_i32_intrin
#else
#define DOT dot_f32
#define ADD add_i32
#endif

static double now(void) {
    struct timespec t;
    clock_gettime(CLOCK_MONOTONIC, &t);
    return t.tv_sec + t.tv_nsec * 1e-9;
}

int main(void) {
    for (int i = 0; i < N; i++) {
        af[i] = (float)(i % 7); bf[i] = (float)(i % 5);
        ai[i] = i * 3 - 7;      bi[i] = 1000 - i;
    }
    volatile float sink;
    float d = DOT(af, bf, N);
    ADD(ai, bi, ci, N);
    int ok = 1;
    for (int i = 0; i < N; i++) if (ci[i] != ai[i] + bi[i]) ok = 0;
    printf("  dot = %.0f (expect 24570)  add %s\n", d, ok ? "ok" : "WRONG");

    double t = now();
    for (int r = 0; r < REPS; r++) sink = DOT(af, bf, N);
    t = now() - t;
    printf("  dot f32: %7.1f ms  %6.0f MFLOP/s\n", t * 1e3, 2.0 * N * REPS / t / 1e6);

    t = now();
    for (int r = 0; r < REPS; r++) ADD(ai, bi, ci, N);
    t = now() - t;
    printf("  add i32: %7.1f ms  %6.0f Mop/s\n", t * 1e3, (double)N * REPS / t / 1e6);
    (void)sink;
    return 0;
}
