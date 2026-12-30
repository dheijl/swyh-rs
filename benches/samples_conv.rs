//! Criterion benchmarks comparing the SIMD (`wide::u8x16::shuffle`, i.e. PSHUFB on
//! SSSE3 / `vqtbl1q_u8` on NEON) byte-pack implementations against a scalar
//! reference, measuring `samples_to_i32` throughput at 16-bit and 24-bit depth, and
//! comparing its `extend_from_slice` output loop against a rejected write-in-place
//! alternative and its thread-local dither RNG against one RNG per buffer.
//!
//! Run with:
//!   cargo bench --bench samples_conv
//!
//! The scalar byte-pack reference functions below are the per-sample
//! `to_le_bytes`/`to_be_bytes` copies that `samples_conv.rs` used as its fallback
//! before the byte-pack moved to `wide`. They are kept here as a baseline.
//! `samples_to_i32` / `f32_to_i32` have no scalar fallback — they always use
//! `wide::f32x4` — so `bench_samples_to_i32` measures only the production SIMD path.

use criterion::{BenchmarkId, Criterion, Throughput, criterion_group, criterion_main};
use std::hint::black_box;
use swyh_rs::audio::samples_conv::{
    f32_to_i32, i32_to_i16be, i32_to_i16le, i32_to_i24be, i32_to_i24le, samples_to_i32,
};
use swyh_rs::enums::streaming::{BitDepth, Dither};
use wide::{f32x4, i32x4};

// ---------------------------------------------------------------------------
// Scalar reference implementations (always compiled regardless of CPU target)
// ---------------------------------------------------------------------------

#[inline(never)]
fn scalar_i32_to_i16le(i32_array: &[i32; 4], buf: &mut [u8]) {
    buf[0..=1].copy_from_slice(&(i32_array[0] as i16).to_le_bytes());
    buf[2..=3].copy_from_slice(&(i32_array[1] as i16).to_le_bytes());
    buf[4..=5].copy_from_slice(&(i32_array[2] as i16).to_le_bytes());
    buf[6..=7].copy_from_slice(&(i32_array[3] as i16).to_le_bytes());
}

#[inline(never)]
fn scalar_i32_to_i16be(i32_array: &[i32; 4], buf: &mut [u8]) {
    buf[0..=1].copy_from_slice(&(i32_array[0] as i16).to_be_bytes());
    buf[2..=3].copy_from_slice(&(i32_array[1] as i16).to_be_bytes());
    buf[4..=5].copy_from_slice(&(i32_array[2] as i16).to_be_bytes());
    buf[6..=7].copy_from_slice(&(i32_array[3] as i16).to_be_bytes());
}

#[inline(never)]
fn scalar_i32_to_i24le(i32_array: &[i32; 4], buf: &mut [u8]) {
    buf[0..=2].copy_from_slice(&i32_array[0].to_le_bytes()[..=2]);
    buf[3..=5].copy_from_slice(&i32_array[1].to_le_bytes()[..=2]);
    buf[6..=8].copy_from_slice(&i32_array[2].to_le_bytes()[..=2]);
    buf[9..=11].copy_from_slice(&i32_array[3].to_le_bytes()[..=2]);
}

#[inline(never)]
fn scalar_i32_to_i24be(i32_array: &[i32; 4], buf: &mut [u8]) {
    buf[0..=2].copy_from_slice(&i32_array[0].to_be_bytes()[1..]);
    buf[3..=5].copy_from_slice(&i32_array[1].to_be_bytes()[1..]);
    buf[6..=8].copy_from_slice(&i32_array[2].to_be_bytes()[1..]);
    buf[9..=11].copy_from_slice(&i32_array[3].to_be_bytes()[1..]);
}

// ---------------------------------------------------------------------------
// TPDF dither: scalar-multiply variant vs. SIMD-multiply variant
// ---------------------------------------------------------------------------

// Old approach (superseded): each element gets its own scalar multiply before
// the four values are packed into an f32x4 — four scalar MULSSs.
#[inline(always)]
fn tpdf_dither_scalar_mul() -> f32x4 {
    f32x4::from_array([
        (fastrand::f32() - fastrand::f32()) * 65536.0_f32,
        (fastrand::f32() - fastrand::f32()) * 65536.0_f32,
        (fastrand::f32() - fastrand::f32()) * 65536.0_f32,
        (fastrand::f32() - fastrand::f32()) * 65536.0_f32,
    ])
}

// Superseded approach: pack the raw diffs into an f32x4 first, then multiply the
// whole register by a splat — one SIMD MULPS instead of four scalar MULSSs. Still
// 8 separate `fastrand::f32()` calls though, each paying its own thread-local dispatch.
#[inline(always)]
fn tpdf_dither_simd_mul() -> f32x4 {
    let diffs = f32x4::from_array([
        fastrand::f32() - fastrand::f32(),
        fastrand::f32() - fastrand::f32(),
        fastrand::f32() - fastrand::f32(),
        fastrand::f32() - fastrand::f32(),
    ]);
    diffs * f32x4::splat(65536.0_f32)
}

// Superseded production approach: one `fastrand::fill` call draws 32 bytes (4 MWC192X
// u64s) in a single thread-local dispatch; each u64 is split into two u32 halves and
// scaled to [0, 1) via a per-lane scalar multiply, then the four diffs are packed into
// an f32x4 (four scalar SUBSSs) before the final SIMD multiply by the LSB constant.
#[inline(always)]
fn tpdf_dither_batched_fill() -> f32x4 {
    const MUL: f32 = 1.0 / (1u32 << 31) as f32;

    let mut buf = [0u8; 32];
    fastrand::fill(&mut buf);

    let mut u = [0.0f32; 8];
    for (i, w) in buf.as_chunks::<8>().0.iter().enumerate() {
        let word = u64::from_ne_bytes(*w);
        u[2 * i] = ((word as u32) >> 1) as f32 * MUL;
        u[2 * i + 1] = ((word >> 32) as u32 >> 1) as f32 * MUL;
    }

    let diffs = f32x4::from_array([u[0] - u[1], u[2] - u[3], u[4] - u[5], u[6] - u[7]]);
    diffs * f32x4::splat(65536.0_f32)
}

// Superseded production approach (before the full-SIMD load below): same
// `fastrand::fill` draw, but the two u32 halves of
// each word are collected into separate u1/u2 lanes and subtracted as a single SIMD
// SUBPS, with the `[0, 1)` scale and `· LSB` factor folded into one combined splat
// constant (2^-15) applied after the subtract.
#[inline(always)]
fn tpdf_dither_vectorized_diff() -> f32x4 {
    const COMBINED_SCALE: f32 = 65536.0_f32 / (1u32 << 31) as f32;

    let mut buf = [0u8; 32];
    fastrand::fill(&mut buf);

    let mut u1 = [0.0f32; 4];
    let mut u2 = [0.0f32; 4];
    for (i, w) in buf.as_chunks::<8>().0.iter().enumerate() {
        let word = u64::from_ne_bytes(*w);
        u1[i] = ((word as u32) >> 1) as f32;
        u2[i] = ((word >> 32) as u32 >> 1) as f32;
    }

    (f32x4::from_array(u1) - f32x4::from_array(u2)) * f32x4::splat(COMBINED_SCALE)
}

// Current production approach (mirrors samples_conv.rs `tpdf_dither_lanes_16`): same
// 32-byte `fastrand::fill` draw, but the bytes are loaded directly as two
// i32x4 of signed draws, so there is no scalar u64 splitting or shifting. The signed offset
// cancels in the subtract; the scale is 65536 / 2^32 = 2^-16.
#[inline(always)]
fn tpdf_dither_signed_simd() -> f32x4 {
    const SCALE: f32x4 = f32x4::splat(65536.0_f32 / (1u64 << 32) as f32);

    let mut buf = [[0u8; 16]; 2];
    fastrand::fill(buf.as_flattened_mut());

    let a = f32x4::from_i32x4(i32x4::from_ne_bytes(buf[0]));
    let b = f32x4::from_i32x4(i32x4::from_ne_bytes(buf[1]));
    (a - b) * SCALE
}

fn bench_tpdf_dither(c: &mut Criterion) {
    const N: usize = 4096; // lanes per iteration (N/4 dither calls)
    let mut g = c.benchmark_group("tpdf_dither_16");
    g.throughput(Throughput::Elements(N as u64));

    g.bench_function("scalar_mul", |b| {
        b.iter(|| {
            let mut acc = f32x4::splat(0.0_f32);
            for _ in 0..N / 4 {
                acc += black_box(tpdf_dither_scalar_mul());
            }
            black_box(acc)
        })
    });

    g.bench_function("simd_mul", |b| {
        b.iter(|| {
            let mut acc = f32x4::splat(0.0_f32);
            for _ in 0..N / 4 {
                acc += black_box(tpdf_dither_simd_mul());
            }
            black_box(acc)
        })
    });

    g.bench_function("batched_fill", |b| {
        b.iter(|| {
            let mut acc = f32x4::splat(0.0_f32);
            for _ in 0..N / 4 {
                acc += black_box(tpdf_dither_batched_fill());
            }
            black_box(acc)
        })
    });

    g.bench_function("vectorized_diff", |b| {
        b.iter(|| {
            let mut acc = f32x4::splat(0.0_f32);
            for _ in 0..N / 4 {
                acc += black_box(tpdf_dither_vectorized_diff());
            }
            black_box(acc)
        })
    });

    g.bench_function("signed_simd", |b| {
        b.iter(|| {
            let mut acc = f32x4::splat(0.0_f32);
            for _ in 0..N / 4 {
                acc += black_box(tpdf_dither_signed_simd());
            }
            black_box(acc)
        })
    });

    g.finish();
}

// ---------------------------------------------------------------------------
// byte-pack benchmarks: one 4-sample chunk, SIMD vs scalar
// ---------------------------------------------------------------------------

fn bench_byte_pack(c: &mut Criterion) {
    let arr: [i32; 4] = [0x00010203, 0x04050607, 0x08090A0B, 0x0C0D0E0F];
    let mut buf16 = [0u8; 8];
    let mut buf24 = [0u8; 12];

    macro_rules! pack_group {
        ($name:expr, $simd_fn:expr, $scalar_fn:expr, $buf:expr) => {{
            let mut g = c.benchmark_group($name);
            g.bench_function("simd", |b| {
                b.iter(|| $simd_fn(black_box(&arr), black_box(&mut $buf)))
            });
            g.bench_function("scalar", |b| {
                b.iter(|| $scalar_fn(black_box(&arr), black_box(&mut $buf)))
            });
            g.finish();
        }};
    }

    pack_group!("i32_to_i16le", i32_to_i16le, scalar_i32_to_i16le, buf16);
    pack_group!("i32_to_i16be", i32_to_i16be, scalar_i32_to_i16be, buf16);
    pack_group!("i32_to_i24le", i32_to_i24le, scalar_i32_to_i24le, buf24);
    pack_group!("i32_to_i24be", i32_to_i24be, scalar_i32_to_i24be, buf24);
}

// ---------------------------------------------------------------------------
// byte-pack throughput: process a large buffer of N chunks
// ---------------------------------------------------------------------------

fn bench_byte_pack_buffer(c: &mut Criterion) {
    const CHUNKS: usize = 1024; // 4096 samples
    let i32_data: Vec<[i32; 4]> = (0..CHUNKS)
        .map(|i| {
            let b = (i * 4) as i32;
            [b, b + 1, b + 2, b + 3]
        })
        .collect();

    let mut buf16 = vec![0u8; CHUNKS * 8];
    let mut buf24 = vec![0u8; CHUNKS * 12];

    let mut g = c.benchmark_group("buffer_i16le");
    g.throughput(Throughput::Elements((CHUNKS * 4) as u64));
    g.bench_function("simd", |b| {
        b.iter(|| {
            for (chunk, out) in i32_data.iter().zip(buf16.as_chunks_mut::<8>().0.iter_mut()) {
                i32_to_i16le(black_box(chunk), black_box(out));
            }
        })
    });
    g.bench_function("scalar", |b| {
        b.iter(|| {
            for (chunk, out) in i32_data.iter().zip(buf16.as_chunks_mut::<8>().0.iter_mut()) {
                scalar_i32_to_i16le(black_box(chunk), black_box(out));
            }
        })
    });
    g.finish();

    let mut g = c.benchmark_group("buffer_i24le");
    g.throughput(Throughput::Elements((CHUNKS * 4) as u64));
    g.bench_function("simd", |b| {
        b.iter(|| {
            for (chunk, out) in i32_data
                .iter()
                .zip(buf24.as_chunks_mut::<12>().0.iter_mut())
            {
                i32_to_i24le(black_box(chunk), black_box(out));
            }
        })
    });
    g.bench_function("scalar", |b| {
        b.iter(|| {
            for (chunk, out) in i32_data
                .iter()
                .zip(buf24.as_chunks_mut::<12>().0.iter_mut())
            {
                scalar_i32_to_i24le(black_box(chunk), black_box(out));
            }
        })
    });
    g.finish();
}

// ---------------------------------------------------------------------------
// samples_to_i32 throughput: measures the real production path (f32x4 SIMD)
//   Cases: 16-bit with dither, 16-bit without dither, 24-bit.
//   Note: at 24-bit the use_dither flag is ignored by f32_to_i32; both 24-bit
//   cases should compile to identical code and show equal throughput.
// ---------------------------------------------------------------------------

fn bench_samples_to_i32(c: &mut Criterion) {
    const N: usize = 4096;
    let samples: Vec<f32> = (0..N).map(|i| (i as f32 / N as f32) * 2.0 - 1.0).collect();
    let mut out = Vec::with_capacity(N);

    let mut g = c.benchmark_group("samples_to_i32");
    g.throughput(Throughput::Elements(N as u64));

    let cases: &[(BitDepth, Dither, &str)] = &[
        (BitDepth::Bits16, Dither::Dither, "16bit_dither"),
        (BitDepth::Bits16, Dither::NoDither, "16bit_nodither"),
        (BitDepth::Bits24, Dither::NoDither, "24bit_nodither"),
        (BitDepth::Bits24, Dither::Dither, "24bit_dither_ignored"),
    ];

    for &(bd, use_dither, label) in cases {
        g.bench_with_input(BenchmarkId::new("simd", label), label, |b, _| {
            b.iter(|| samples_to_i32(black_box(&samples), black_box(&mut out), bd, use_dither))
        });
    }
    g.finish();
}

// ---------------------------------------------------------------------------
// samples_to_i32 output strategy: the production extend_from_slice-per-chunk loop vs.
// a rejected pre-sized, write-in-place alternative. Kept so the measurement that
// decided it (in-place was 3-14% slower at 16 bits, a wash at 24 bits) is reproducible.
// ---------------------------------------------------------------------------

// Rejected approach: resize() the output once, then write each quantized chunk straight
// into its [i32; 4] slot via as_chunks_mut. Meant to avoid extend_from_slice's per-chunk
// capacity check + len update, but the resize() zero-fill pass costs more than that
// always-predicted branch. Generic over the quantizer like the production loop, so each
// case is monomorphized with a constant bd/dither and the `f32_to_i32` match folds away.
#[inline(always)]
fn quantize_chunks_inplace<Q: Fn(f32x4) -> [i32; 4]>(
    f32_samples: &[f32],
    i32_samples: &mut Vec<i32>,
    quantize: Q,
) {
    i32_samples.resize(f32_samples.len(), 0);
    let (chunks, remainder) = f32_samples.as_chunks::<4>();
    let (out_chunks, out_remainder) = i32_samples.as_chunks_mut::<4>();
    chunks
        .iter()
        .zip(out_chunks.iter_mut())
        .for_each(|(chunk, out)| *out = quantize(f32x4::from_array(*chunk)));
    if !remainder.is_empty() {
        let mut tail = [0.0f32; 4];
        tail[..remainder.len()].copy_from_slice(remainder);
        out_remainder.copy_from_slice(&quantize(f32x4::from_array(tail))[..remainder.len()]);
    }
}

fn samples_to_i32_inplace(
    f32_samples: &[f32],
    i32_samples: &mut Vec<i32>,
    bd: BitDepth,
    use_dither: Dither,
) {
    i32_samples.clear();
    match (bd, use_dither) {
        (BitDepth::Bits16, Dither::Dither) => {
            quantize_chunks_inplace(f32_samples, i32_samples, |v| {
                f32_to_i32(BitDepth::Bits16, v, Dither::Dither)
            })
        }
        (BitDepth::Bits16, Dither::NoDither) => {
            quantize_chunks_inplace(f32_samples, i32_samples, |v| {
                f32_to_i32(BitDepth::Bits16, v, Dither::NoDither)
            })
        }
        (BitDepth::Bits24, _) => quantize_chunks_inplace(f32_samples, i32_samples, |v| {
            f32_to_i32(BitDepth::Bits24, v, Dither::NoDither)
        }),
    }
}

fn bench_samples_to_i32_extend_vs_inplace(c: &mut Criterion) {
    // 962 ≈ one 10 ms stereo callback at 48 kHz; 4098 = a larger buffer. Both have a
    // 2-sample tail so the remainder path is included.
    const SIZES: [usize; 2] = [962, 4098];
    let cases: &[(BitDepth, Dither, &str)] = &[
        (BitDepth::Bits16, Dither::Dither, "16bit_dither"),
        (BitDepth::Bits16, Dither::NoDither, "16bit_nodither"),
        (BitDepth::Bits24, Dither::NoDither, "24bit"),
    ];

    for n in SIZES {
        let samples: Vec<f32> = (0..n).map(|i| (i as f32 / n as f32) * 2.0 - 1.0).collect();
        // Capacity is reused across iterations, as in production.
        let mut out = Vec::with_capacity(n);

        let mut g = c.benchmark_group(format!("samples_to_i32_out_{n}"));
        g.throughput(Throughput::Elements(n as u64));
        for &(bd, use_dither, label) in cases {
            g.bench_with_input(BenchmarkId::new("extend", label), label, |b, _| {
                b.iter(|| samples_to_i32(black_box(&samples), black_box(&mut out), bd, use_dither))
            });
            g.bench_with_input(BenchmarkId::new("inplace", label), label, |b, _| {
                b.iter(|| {
                    samples_to_i32_inplace(black_box(&samples), black_box(&mut out), bd, use_dither)
                })
            });
        }
        g.finish();
    }
}

// ---------------------------------------------------------------------------
// Dither RNG scope: fastrand's thread-local RNG on every 4-sample chunk (production) vs.
// one local `Rng` per buffer, forked from the thread-local one on entry.
// `threadlocal` and `per_buffer` share the loop and quantizer below, so they differ only
// in where the RNG lives; `production` is a control that should match `threadlocal`.
// ---------------------------------------------------------------------------

/// Same loop as the production `quantize_chunks`, but `FnMut` so that the quantizer can
/// own mutable RNG state.
#[inline(always)]
fn quantize_chunks_mut<Q: FnMut(f32x4) -> [i32; 4]>(
    f32_samples: &[f32],
    i32_samples: &mut Vec<i32>,
    mut quantize: Q,
) {
    let (chunks, remainder) = f32_samples.as_chunks::<4>();
    for chunk in chunks {
        i32_samples.extend_from_slice(&quantize(f32x4::from_array(*chunk)));
    }
    if remainder.len() == 2 {
        let tail = f32x4::from_array([remainder[0], remainder[1], 0.0, 0.0]);
        i32_samples.extend_from_slice(&quantize(tail)[0..2]);
    }
}

/// Same math as the production `f32x4_to_i32x4_16_dither`, with the dither passed in.
#[inline(always)]
fn quantize_16_with_dither(v: f32x4, dither: f32x4) -> [i32; 4] {
    let scaled =
        v.fast_min(f32x4::splat(1.0)).fast_max(f32x4::splat(-1.0)) * f32x4::splat(2_147_483_648.0);
    let pre_quant = scaled + dither + f32x4::splat(32_768.0);
    (pre_quant.round_int() >> BitDepth::Bits16.shift_value()).to_array()
}

/// Same as `tpdf_dither_signed_simd`, drawing from an explicit RNG.
#[inline(always)]
fn tpdf_dither_signed_simd_rng(rng: &mut fastrand::Rng) -> f32x4 {
    const SCALE: f32x4 = f32x4::splat(65536.0_f32 / (1u64 << 32) as f32);

    let mut buf = [[0u8; 16]; 2];
    rng.fill(buf.as_flattened_mut());

    let a = f32x4::from_i32x4(i32x4::from_ne_bytes(buf[0]));
    let b = f32x4::from_i32x4(i32x4::from_ne_bytes(buf[1]));
    (a - b) * SCALE
}

#[inline(never)]
fn samples_to_i32_dither_threadlocal(f32_samples: &[f32], i32_samples: &mut Vec<i32>) {
    i32_samples.clear();
    quantize_chunks_mut(f32_samples, i32_samples, |v| {
        quantize_16_with_dither(v, tpdf_dither_signed_simd())
    });
}

#[inline(never)]
fn samples_to_i32_dither_per_buffer(f32_samples: &[f32], i32_samples: &mut Vec<i32>) {
    i32_samples.clear();
    let mut rng = fastrand::Rng::new();
    quantize_chunks_mut(f32_samples, i32_samples, |v| {
        quantize_16_with_dither(v, tpdf_dither_signed_simd_rng(&mut rng))
    });
}

fn bench_dither_rng_scope(c: &mut Criterion) {
    // Same sizes as the output strategy benchmark: a 10 ms callback and a larger buffer.
    const SIZES: [usize; 2] = [962, 4098];

    for n in SIZES {
        let samples: Vec<f32> = (0..n).map(|i| (i as f32 / n as f32) * 2.0 - 1.0).collect();
        let mut out = Vec::with_capacity(n);

        let mut g = c.benchmark_group(format!("dither_rng_scope_{n}"));
        g.throughput(Throughput::Elements(n as u64));
        g.bench_function("production", |b| {
            b.iter(|| {
                samples_to_i32(
                    black_box(&samples),
                    black_box(&mut out),
                    BitDepth::Bits16,
                    Dither::Dither,
                )
            })
        });
        g.bench_function("threadlocal", |b| {
            b.iter(|| samples_to_i32_dither_threadlocal(black_box(&samples), black_box(&mut out)))
        });
        g.bench_function("per_buffer", |b| {
            b.iter(|| samples_to_i32_dither_per_buffer(black_box(&samples), black_box(&mut out)))
        });
        g.finish();
    }
}

criterion_group!(
    benches,
    bench_tpdf_dither,
    bench_byte_pack,
    bench_byte_pack_buffer,
    bench_samples_to_i32,
    bench_samples_to_i32_extend_vs_inplace,
    bench_dither_rng_scope,
);
criterion_main!(benches);
