//! SIMD-accelerated sample format conversion utilities.
//!
//! Converts captured f32 audio samples to integer PCM formats (i16/i24, little/big endian)
//! using SSE2 f32x4 SIMD registers via the `wide` crate.
//!
//! # Quantization quality
//!
//! The audio paths (FLAC and LPCM) use unbiased round-to-nearest quantization with explicit
//! ±1.0 clamping at the f32 boundary, plus triangular-PDF (TPDF) dither at 16 bits to
//! decorrelate quantization noise from the signal. This follows the AES recommendation
//! (Lipshitz/Wannamaker/Vanderkooy 1992, JAES Vol 40 No 5). At 24 bits the residual
//! quantization noise floor (~−141 dBFS) is below the threshold of audibility on any
//! consumer playback chain, so dither is skipped.

use wide::{f32x4, i32x4, u8x16};

use crate::enums::streaming::{BitDepth, Dither};

/// conversion constant for f32 sample to i32
const F32_TO_I32: f32 = (i32::MAX as f32) + 1.0;
/// XMM register constant
const F32_TO_I32_SIMD: f32x4 = f32x4::splat(F32_TO_I32);
/// f32 clamp rails — applied before quantization so out-of-range samples (which WASAPI
/// shared-mode mixing can produce on intersample peaks) clip to full scale instead of
/// relying on `wide`'s post-conversion saturation. Makes the stereo passthrough path
/// behave identically to the downmix path, which already clamps.
const CLAMP_HI: f32x4 = f32x4::splat(1.0);
const CLAMP_LO: f32x4 = f32x4::splat(-1.0);

/// One LSB at 16-bit, expressed in the post-multiply (i32-scaled) f32 domain.
/// `F32_TO_I32 / 2^15 == 2^31 / 2^15 == 2^16 == 65536.0`.
const LSB_AT_16BIT_POST_MULT: f32 = 65536.0;

/// Half-LSB nudge at 16-bit, applied in the post-multiply f32 domain before
/// `round_int + arithmetic shift`. Without this, the composition `round_int(x) >> 16`
/// is floor-after-round (the shift floors toward −∞), introducing a constant
/// −0.5 LSB DC bias regardless of sign — defeating the whole purpose of
/// round-to-nearest. Adding 32768 before the shift converts floor-shift into
/// round-to-nearest-shift.
const HALF_LSB_16_SIMD: f32x4 = f32x4::splat(32_768.0);
/// Half-LSB nudge at 24-bit (= 2^7). Same logic as the 16-bit case; the bias would
/// be ~−178 dBFS so it's inaudible, but applying the nudge anyway keeps both code
/// paths unbiased and the math symmetric.
const HALF_LSB_24_SIMD: f32x4 = f32x4::splat(128.0);

/// Generate one f32x4 of triangular-PDF (TPDF) dither for 16-bit quantization, in the
/// post-multiply f32 domain, from 32 bytes (4 MWC192X `u64`s) of `fastrand`'s per-thread
/// RNG. Tests make it deterministic with `fastrand::seed()`. Each lane is
/// `(u1 − u2) · LSB`, with u1, u2 uniform over an interval of width 1. Peak amplitude
/// ±1 LSB, mean 0, triangular density on (−1, 1) LSB.
///
/// The 32 bytes are loaded directly as two `i32x4`s of signed draws, uniform on
/// [−2³¹, 2³¹). Being signed rather than [0, 1) makes no difference: the common offset
/// cancels in the subtract. The `2^-32` range scale and the `· LSB` factor are folded
/// into one splat constant applied after the subtract.
///
/// Lane `i` subtracts 32-bit halves of two *different* MWC192X words. The two halves of
/// any one word land in neighbouring lanes (i.e. the L and R samples of a frame), so
/// their independence matters between channels; both are covered by
/// `test_tpdf_dither_draws_are_uncorrelated`.
///
/// Draws entropy via one `fastrand::fill` call rather than 8 separate `fastrand::f32()`
/// calls. `fastrand::f32()` does not inline across the crate boundary in this build
/// (confirmed via disassembly: each call is a real `call` through the GOT, re-entering
/// the thread-local `Cell` take/replace guard every time), so 8 calls pay that dispatch
/// 8 times; `fill()` pays it once and then just loops the plain `#[inline]` MWC192X step
/// inside `fastrand` itself (widening multiply + add + xor, see `Rng::gen_u64`) with no
/// further dispatch.
#[inline(always)]
fn tpdf_dither_lanes_16() -> f32x4 {
    // 65536 / 2^32 == 2^-16 exactly
    const SCALE: f32x4 = f32x4::splat(LSB_AT_16BIT_POST_MULT / (1u64 << 32) as f32);

    let mut buf = [[0u8; 16]; 2];
    fastrand::fill(buf.as_flattened_mut());

    let [buf1, buf2] = buf;
    let u1 = f32x4::from_i32x4(i32x4::from_ne_bytes(buf1));
    let u2 = f32x4::from_i32x4(i32x4::from_ne_bytes(buf2));
    (u1 - u2) * SCALE
}

/// Convert an f32 sample slice to i32, 4 samples at a time, using `quantize`.
///
/// Generic over the quantizer rather than taking a `bd`/`use_dither` pair, so that each
/// caller below gets its own monomorphized copy of this loop with a *specific* function
/// item baked in at the call to `quantize`. That's a guarantee from the language's
/// monomorphization model — every instantiation is a distinct, statically-known call,
/// with no data to branch on inside the loop body — rather than a hope that the
/// optimizer's loop-invariant-code-motion pass notices `bd`/`use_dither` don't change
/// and hoists a branch out on its own (which only happens at `-O1`+, and even then is a
/// heuristic, not something the type system enforces).
#[inline(always)]
fn quantize_chunks<Q: Fn(f32x4) -> [i32; 4]>(
    f32_samples: &[f32],
    i32_samples: &mut Vec<i32>,
    quantize: Q,
) {
    // extend_from_slice per chunk is deliberate: i32_samples has ample capacity
    let (chunks, remainder) = f32_samples.as_chunks::<4>();
    chunks.iter().for_each(|chunk| {
        let f32_array = f32x4::from_array(*chunk);
        let i_array = quantize(f32_array);
        i32_samples.extend_from_slice(&i_array);
    });
    if remainder.len() == 2 {
        let f32_array = f32x4::from_array([remainder[0], remainder[1], 0.0, 0.0]);
        let i_array = quantize(f32_array);
        i32_samples.extend_from_slice(&i_array[0..2]);
    }
}

/// convert f32 samples to i32 for flac encoding
/// but scaled to i16 or i24 according to shift (8 or 16)
/// using SIMD SSE xmm registers (with the wide crate).
pub fn samples_to_i32(
    f32_samples: &[f32],
    i32_samples: &mut Vec<i32>,
    bd: BitDepth,
    use_dither: Dither,
) {
    debug_assert!(
        f32_samples.len() & 1 == 0,
        "Number of FLAC samples should always be even!"
    );
    i32_samples.clear();
    match (bd, use_dither) {
        (BitDepth::Bits16, Dither::Dither) => {
            quantize_chunks(f32_samples, i32_samples, f32x4_to_i32x4_16_dither);
        }
        (BitDepth::Bits16, Dither::NoDither) => {
            quantize_chunks(f32_samples, i32_samples, f32x4_to_i32x4_16);
        }
        (BitDepth::Bits24, _) => {
            quantize_chunks(f32_samples, i32_samples, f32x4_to_i32x4_24);
        }
    }
}

/// Convert 4 f32 samples in an f32x4 to 4 i32 samples (using SIMD), scaled to the
/// requested bit depth. Steps: clamp ±1.0 → multiply by 2³¹ → add TPDF dither (16-bit
/// only) → round-to-nearest → arithmetic right-shift.
///
/// At 24 bits the dither is skipped: the residual quantization noise floor at 24 bits
/// (~−141 dBFS) is below audibility on any consumer playback chain, so dither would
/// add only noise without perceptual benefit.
///
/// This dispatches to the three quantizers below ([`f32x4_to_i32x4_16_dither`],
/// [`f32x4_to_i32x4_16`], [`f32x4_to_i32x4_24`]) via a plain `match`, not a stored `fn`
/// pointer — being `#[inline(always)]`, the match (and the chosen branch's body) inlines
/// straight into the caller, so in a loop where `bd`/`use_dither` don't change, the
/// compiler's loop-invariant-code-motion pass hoists the match out on its own, leaving a
/// branch-free per-iteration body. A stored `fn` pointer would prevent that inlining and
/// force a real indirect call on every chunk instead.
///
/// Only used by the flac "fill_noise_buffer()" and the tests now.
#[inline(always)]
pub fn f32_to_i32(bd: BitDepth, f32_simd: f32x4, use_dither: Dither) -> [i32; 4] {
    match (bd, use_dither) {
        (BitDepth::Bits16, Dither::Dither) => f32x4_to_i32x4_16_dither(f32_simd),
        (BitDepth::Bits16, Dither::NoDither) => f32x4_to_i32x4_16(f32_simd),
        (BitDepth::Bits24, _) => f32x4_to_i32x4_24(f32_simd),
    }
}

/// Clamp to ±1.0 and scale into the post-multiply (i32-domain) f32 range. Shared by
/// all three quantizers below.
#[inline(always)]
fn clamp_and_scale(f32_simd: f32x4) -> f32x4 {
    f32_simd.fast_min(CLAMP_HI).fast_max(CLAMP_LO) * F32_TO_I32_SIMD
}

/// `round_int` saturates out-of-range inputs and maps NaN to 0 (per the `wide` crate's
/// documented contract — it wraps the underlying SSE `CVTPS2DQ` to give defined
/// behaviour). Defence in depth against any path that bypasses the clamp.
///
/// 16-bit, dithered: adds TPDF dither plus the half-LSB nudge that converts the
/// subsequent `round_int + arithmetic-shift` into true round-to-nearest. Without the
/// nudge, `>> N` floors toward −∞ and re-introduces a constant −0.5 LSB DC bias even
/// though `round_int` itself rounds correctly.
#[inline(always)]
pub(crate) fn f32x4_to_i32x4_16_dither(f32_simd: f32x4) -> [i32; 4] {
    let pre_quant = clamp_and_scale(f32_simd) + tpdf_dither_lanes_16() + HALF_LSB_16_SIMD;
    (pre_quant.round_int() >> BitDepth::Bits16.shift_value()).to_array()
}

/// 16-bit, undithered: same as [`f32x4_to_i32x4_16_dither`] minus the dither term.
#[inline(always)]
pub(crate) fn f32x4_to_i32x4_16(f32_simd: f32x4) -> [i32; 4] {
    let pre_quant = clamp_and_scale(f32_simd) + HALF_LSB_16_SIMD;
    (pre_quant.round_int() >> BitDepth::Bits16.shift_value()).to_array()
}

/// 24 bits: dither is skipped — the residual quantization noise floor (~−141 dBFS) is
/// below the threshold of audibility on any consumer playback chain.
#[inline(always)]
pub(crate) fn f32x4_to_i32x4_24(f32_simd: f32x4) -> [i32; 4] {
    let pre_quant = clamp_and_scale(f32_simd) + HALF_LSB_24_SIMD;
    (pre_quant.round_int() >> BitDepth::Bits24.shift_value()).to_array()
}

/// Byte-shuffle masks for the four `i32_to_i*` functions, indexing into the
/// little-endian byte image of 4 i32s. `u8x16::shuffle` lowers to a single PSHUFB on
/// SSSE3 and `vqtbl1q_u8` on AArch64 (scalar fallback elsewhere); a 0xFF index yields 0
/// on every path, so the unused tail bytes are don't-cares.
const PACK_I16LE: u8x16 = u8x16::from_array([
    0, 1, 4, 5, 8, 9, 12, 13, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF,
]);
/// Low 2 bytes of each i32, byte-swapped.
const PACK_I16BE: u8x16 = u8x16::from_array([
    1, 0, 5, 4, 9, 8, 13, 12, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF,
]);
/// Low 3 bytes of each i32, LE.
const PACK_I24LE: u8x16 = u8x16::from_array([
    0, 1, 2, 4, 5, 6, 8, 9, 10, 12, 13, 14, 0xFF, 0xFF, 0xFF, 0xFF,
]);
/// Low 3 bytes of each i32, BE (dropping the MSB).
const PACK_I24BE: u8x16 = u8x16::from_array([
    2, 1, 0, 6, 5, 4, 10, 9, 8, 14, 13, 12, 0xFF, 0xFF, 0xFF, 0xFF,
]);

/// Load 4 i32s as 16 LE bytes, shuffle with `mask`, store the first `buf.len()` bytes.
/// `to_le_bytes` is a no-op on x86_64/AArch64 (compiles to one `MOVDQU`) and keeps the
/// masks correct on big-endian targets. The stores compile to `MOVQ` (8 B) for i16, or
/// `MOVQ` + `PSHUFD`/`MOVD` (12 B) for i24.
#[inline(always)]
fn pack_i32x4(i32_array: &[i32; 4], mask: u8x16, buf: &mut [u8]) {
    let le: [[u8; 4]; 4] = i32_array.map(i32::to_le_bytes);
    // [[u8; 4]; 4] flattens to exactly 16 bytes, so the unwrap is statically infallible
    let bytes = u8x16::from_array(*le.as_flattened().as_array::<16>().unwrap());
    buf.copy_from_slice(&bytes.shuffle(mask).to_array()[..buf.len()]);
}

#[inline(always)]
pub fn i32_to_i16le(i32_array: &[i32; 4], buf: &mut [u8]) {
    assert!(buf.len() == 8);
    pack_i32x4(i32_array, PACK_I16LE, buf);
}

#[inline(always)]
pub fn i32_to_i24le(i32_array: &[i32; 4], buf: &mut [u8]) {
    assert!(buf.len() == 12);
    pack_i32x4(i32_array, PACK_I24LE, buf);
}

#[inline(always)]
pub fn i32_to_i16be(i32_array: &[i32; 4], buf: &mut [u8]) {
    assert!(buf.len() == 8);
    pack_i32x4(i32_array, PACK_I16BE, buf);
}

#[inline(always)]
pub fn i32_to_i24be(i32_array: &[i32; 4], buf: &mut [u8]) {
    assert!(buf.len() == 12);
    pack_i32x4(i32_array, PACK_I24BE, buf);
}

/// Downmix coefficient for the center, side, and rear channels when folding multichannel
/// audio into stereo. -3 dB ≈ 0.7071, the ITU-R BS.775 / ATSC A/52 stereo-downmix value.
const DOWNMIX_ATTEN: f32 = std::f32::consts::FRAC_1_SQRT_2;

/// Downmix interleaved multichannel f32 samples to interleaved stereo (L,R,L,R,...).
///
/// `channels` is the number of channels per frame in the input. The function assumes
/// standard WAVE channel order (FL, FR, FC, LFE, BL, BR, SL, SR, ...). Channels beyond
/// the 8th in WAVE order are summed equally into both L and R as a best-effort fallback.
///
/// Coefficients follow ITU-R BS.775 (also used by Blu-ray players and ffmpeg's default `-ac 2` downmix):
///   L = FL + 0.7071·FC + 0.7071·BL + 0.7071·SL
///   R = FR + 0.7071·FC + 0.7071·BR + 0.7071·SR
/// LFE is dropped. The result is hard-clamped to ±1.0 to prevent integer overflow when
/// the f32 samples are later converted to i16/i24 by `samples_to_i32`.
///
/// Special cases:
/// - 1 channel: duplicated to L=R (SIMD).
/// - 2 channels: copied unchanged (never called by the current code in audiodevices).
/// - 6 channels (5.1): branch-free fast path.
/// - 8 channels (7.1): branch-free fast path.
///
/// `stereo` is cleared and refilled, reusing its allocation across calls.
pub fn downmix_to_stereo(samples: &[f32], channels: u16, stereo: &mut Vec<f32>) {
    stereo.clear();
    match channels {
        0 => {}
        2 => stereo.extend_from_slice(samples),
        1 => {
            stereo.reserve(samples.len() * 2);
            let (chunks, remainder) = samples.as_chunks::<4>();
            for chunk in chunks {
                let v = f32x4::from_array(*chunk);
                stereo.extend_from_slice(v.interleave_low(v).as_array()); // [a,a,b,b]
                stereo.extend_from_slice(v.interleave_high(v).as_array()); // [c,c,d,d]
            }
            for &s in remainder {
                stereo.push(s);
                stereo.push(s);
            }
        }
        // WAVE 5.1: FL FR FC LFE(drop) BL BR
        6 => {
            stereo.reserve(samples.len() / 3);
            for frame in samples.as_chunks::<6>().0 {
                let l = (frame[0] + DOWNMIX_ATTEN * (frame[2] + frame[4])).clamp(-1.0, 1.0);
                let r = (frame[1] + DOWNMIX_ATTEN * (frame[2] + frame[5])).clamp(-1.0, 1.0);
                stereo.push(l);
                stereo.push(r);
            }
        }
        // WAVE 7.1: FL FR FC LFE(drop) BL BR SL SR
        8 => {
            stereo.reserve(samples.len() / 4);
            for frame in samples.as_chunks::<8>().0 {
                let l =
                    (frame[0] + DOWNMIX_ATTEN * (frame[2] + frame[4] + frame[6])).clamp(-1.0, 1.0);
                let r =
                    (frame[1] + DOWNMIX_ATTEN * (frame[2] + frame[5] + frame[7])).clamp(-1.0, 1.0);
                stereo.push(l);
                stereo.push(r);
            }
        }
        n => {
            let n = n as usize;
            let frames = samples.len() / n;
            stereo.reserve(frames * 2);
            for frame in samples.chunks_exact(n) {
                // Standard WAVE channel order: FL, FR, FC, LFE, BL, BR, SL, SR.
                let fl = frame[0];
                let fr = frame[1];
                let fc = if n >= 3 { frame[2] } else { 0.0 };
                // frame[3] is LFE — intentionally dropped.
                let bl = if n >= 5 { frame[4] } else { 0.0 };
                let br = if n >= 6 { frame[5] } else { 0.0 };
                let sl = if n >= 7 { frame[6] } else { 0.0 };
                let sr = if n >= 8 { frame[7] } else { 0.0 };
                let mut l = fl + DOWNMIX_ATTEN * (fc + bl + sl);
                let mut r = fr + DOWNMIX_ATTEN * (fc + br + sr);
                // Any extra channels beyond standard 7.1 are mixed equally into both sides.
                if n > 8 {
                    for &extra in &frame[8..] {
                        l += DOWNMIX_ATTEN * extra;
                        r += DOWNMIX_ATTEN * extra;
                    }
                }
                stereo.push(l.clamp(-1.0, 1.0));
                stereo.push(r.clamp(-1.0, 1.0));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Pearson correlation coefficient of a set of `(x, y)` pairs.
    fn correlation(pairs: &[(f64, f64)]) -> f64 {
        let count = pairs.len() as f64;
        let mean_x = pairs.iter().map(|p| p.0).sum::<f64>() / count;
        let mean_y = pairs.iter().map(|p| p.1).sum::<f64>() / count;
        let (mut cov, mut var_x, mut var_y) = (0.0, 0.0, 0.0);
        for (x, y) in pairs {
            let dx = x - mean_x;
            let dy = y - mean_y;
            cov += dx * dy;
            var_x += dx * dx;
            var_y += dy * dy;
        }
        cov / (var_x.sqrt() * var_y.sqrt())
    }

    #[test]
    fn test_f32_to_i32_i16_range() {
        // 16-bit conversion is dithered, so output is a random variable within
        // ±1 LSB of the deterministic round-to-nearest value. We assert the
        // tolerance band rather than exact equality.
        let arr = f32x4::from_array([1.0, -1.0, 0.5, 0.0]);
        let result = f32_to_i32(BitDepth::Bits16, arr, Dither::Dither);
        // For input 1.0: clamp leaves 1.0, multiply gives ≈ 2^31 (in f32). Adding
        // any dither in (−65536, +65536) plus the 32768 nudge then arithmetic-shifting
        // by 16 always lands at 32767 (positive dither saturates round_int to i32::MAX
        // → 32767; negative dither gives (2^31 − 32768) >> 16 = 32767). Symmetric for
        // −1.0. So [0]/[1] are deterministically i16::MAX / i16::MIN here; the ±1 LSB
        // band is only meaningfully exercised at [3] (input 0.0).
        assert!((result[0] - i16::MAX as i32).abs() <= 1);
        assert!((result[1] - i16::MIN as i32).abs() <= 1);
        // 0.5 · 2^31 = 2^30; (2^30) >> 16 = 2^14 = 16384. With TPDF dither at
        // ±1 LSB the result is in {16383, 16384, 16385}.
        assert!((result[2] - (1 << 14)).abs() <= 1);
        assert!(result[3].abs() <= 1);
    }

    #[test]
    fn test_f32_to_i32_clamps_above_one() {
        // WASAPI shared-mode mixing can produce intersample peaks > 1.0. The clamp
        // must map these to full-scale, not let them wrap or drift via SIMD saturation.
        // At 24-bit (no dither) the result is exact; at 16-bit, all clamped-to-1.0
        // inputs always produce exactly i16::MAX (positive dither saturates round_int;
        // negative dither still floors to 32767 after the arithmetic shift).
        let arr = f32x4::from_array([1.05, 1.5, 100.0, f32::INFINITY]);
        let result_24 = f32_to_i32(BitDepth::Bits24, arr, Dither::NoDither);
        for v in result_24 {
            assert_eq!(v, 0x7F_FFFF);
        }
        let result_16 = f32_to_i32(BitDepth::Bits16, arr, Dither::Dither);
        for v in result_16 {
            assert!((v - i16::MAX as i32).abs() <= 1);
        }
    }

    #[test]
    fn test_f32_to_i32_clamps_below_neg_one() {
        let arr = f32x4::from_array([-1.05, -1.5, -100.0, f32::NEG_INFINITY]);
        let result_24 = f32_to_i32(BitDepth::Bits24, arr, Dither::NoDither);
        for v in result_24 {
            assert_eq!(v, -0x80_0000);
        }
        let result_16 = f32_to_i32(BitDepth::Bits16, arr, Dither::Dither);
        for v in result_16 {
            assert!((v - i16::MIN as i32).abs() <= 1);
        }
    }

    #[test]
    fn test_f32_to_i32_handles_nan() {
        // NaN cannot occur in practice (WASAPI does not produce NaN samples), but the
        // pipeline must not panic if it ever did. On x86, MINPS/MAXPS — which back
        // `fast_min`/`fast_max` — return the *second* operand when the first is NaN;
        // since our constants (CLAMP_HI, CLAMP_LO) are always the second operand, any
        // NaN is coerced to ±1.0 before quantization. The exact rail it lands on is
        // operand-order-dependent; we only assert the output stays inside the legal
        // i16 range.
        let arr = f32x4::from_array([f32::NAN, 0.0, 0.0, 0.0]);
        let result = f32_to_i32(BitDepth::Bits16, arr, Dither::Dither);
        assert!(
            result[0] >= i16::MIN as i32 && result[0] <= i16::MAX as i32,
            "NaN escaped clamp: {}",
            result[0]
        );
    }

    #[test]
    fn test_f32_to_i32_24bit_unchanged() {
        // 24-bit path is undithered and deterministic — known reference values must
        // continue to match exactly. This test guards against accidental dithering
        // creeping into the 24-bit path in the future.
        let arr = f32x4::from_array([1.0, -1.0, 0.5, 0.0]);
        let result = f32_to_i32(BitDepth::Bits24, arr, Dither::NoDither);
        // 1.0 · 2^31 saturates to i32::MAX, then >> 8 = 0x7FFFFF
        assert_eq!(result[0], 0x7F_FFFF);
        // -1.0 · 2^31 = -2^31, >> 8 = -0x80_0000 (sign-extended arithmetic shift)
        assert_eq!(result[1], -0x80_0000);
        // 0.5 · 2^31 = 2^30, >> 8 = 2^22
        assert_eq!(result[2], 1 << 22);
        assert_eq!(result[3], 0);
    }

    #[test]
    fn test_tpdf_dither_zero_mean() {
        // 10 000 dither samples at 16-bit should have mean within ±0.1 LSB of zero.
        // (Standard error of mean for U(-1,1)+U(-1,1) over N samples is √(2/3 N) LSB,
        // ≈ 0.0082 LSB at N=10 000 — 0.1 LSB is a comfortable bound.)
        fastrand::seed(0xDEAD_BEEF);
        let mut sum = 0.0f64;
        let mut count = 0u32;
        for _ in 0..2500 {
            let lanes = tpdf_dither_lanes_16().to_array();
            for v in lanes {
                sum += v as f64;
                count += 1;
            }
        }
        let mean_lsb = (sum / count as f64) / LSB_AT_16BIT_POST_MULT as f64;
        assert!(
            mean_lsb.abs() < 0.1,
            "TPDF dither mean drifted: {mean_lsb} LSB"
        );
    }

    #[test]
    fn test_tpdf_dither_peak_within_two_lsb() {
        // TPDF on (u1 - u2) has support (-1, 1) LSB. Allow a small epsilon for
        // floating-point boundary effects.
        fastrand::seed(42);
        for _ in 0..2500 {
            let lanes = tpdf_dither_lanes_16().to_array();
            for v in lanes {
                let abs_lsb = v.abs() / LSB_AT_16BIT_POST_MULT;
                assert!(
                    abs_lsb < 1.0 + 1e-6,
                    "TPDF dither out of range: {abs_lsb} LSB"
                );
            }
        }
    }

    #[test]
    fn test_tpdf_dither_seeded_deterministic() {
        // Regression guard: with a fixed seed the dither sequence must be reproducible.
        let tpdf_dither = |seed| {
            fastrand::seed(seed);
            std::array::from_fn::<_, 16, _>(|_| tpdf_dither_lanes_16().to_array())
        };
        assert_eq!(tpdf_dither(123), tpdf_dither(123));
    }

    #[test]
    fn test_tpdf_dither_draws_are_uncorrelated() {
        // Mirrors how `tpdf_dither_lanes_16` consumes its 32 random bytes: eight signed
        // 32-bit draws d[0..8], with lane i = d[i] - d[i + 4]. Two properties matter:
        //  (a) d[i] and d[i + 4] must be independent. If they were strongly correlated
        //      (in the limit, identical) the difference would collapse toward zero and
        //      the dither would do nothing.
        //  (b) d[2k] and d[2k + 1] are the two halves of a *single* MWC192X u64, and feed
        //      neighbouring lanes, i.e. the L and R samples of one frame. Correlation
        //      here would correlate the dither noise between the channels.
        let mut rng = fastrand::Rng::with_seed(0x5EED_F00D);
        let n = 200_000;
        let mut subtracted = Vec::with_capacity(n * 4);
        let mut word_halves = Vec::with_capacity(n * 4);
        for _ in 0..n {
            let mut buf = [0u8; 32];
            rng.fill(&mut buf);
            let (words, _) = buf.as_chunks::<4>();
            let d: [f64; 8] = std::array::from_fn(|i| f64::from(i32::from_ne_bytes(words[i])));
            for i in 0..4 {
                subtracted.push((d[i], d[i + 4]));
                word_halves.push((d[2 * i], d[2 * i + 1]));
            }
        }
        // Under true independence the standard error of the sample correlation is
        // ~1/sqrt(N) ≈ 0.0011 at N = 800 000. A 0.02 bound is ~18 SE — generous enough
        // to avoid flakiness from MWC192X's non-cryptographic mixing, while still
        // catching any gross structural correlation.
        let r = correlation(&subtracted);
        assert!(r.abs() < 0.02, "subtracted draws are correlated: r = {r}");
        let r = correlation(&word_halves);
        assert!(
            r.abs() < 0.02,
            "MWC192X word halves are correlated: r = {r}"
        );
    }

    #[test]
    fn test_tpdf_dither_neighbouring_lanes_are_uncorrelated() {
        // Same L/R concern as above, measured on the real dither output.
        fastrand::seed(0x5EED_F00D);
        let pairs: Vec<(f64, f64)> = (0..100_000)
            .flat_map(|_| {
                let v = tpdf_dither_lanes_16().to_array().map(f64::from);
                [(v[0], v[1]), (v[2], v[3])]
            })
            .collect();
        let r = correlation(&pairs);
        assert!(r.abs() < 0.02, "L/R dither is correlated: r = {r}");
    }

    #[test]
    fn test_f32_to_i32_16bit_dither_bounded_and_unbiased() {
        // The 16-bit dithered output is a random variable. Two checks:
        //  (a) The spread across many trials must be ≤ 3 LSBs — TPDF dither has open
        //      support (-1, 1) LSB, and after round_int the output lands in one of at
        //      most 3 adjacent integer values.
        //  (b) The mean across many trials must be close to the analytical
        //      round-to-nearest value `round(f · 2^15)`, because TPDF is zero-mean.
        //      With N=1000 the standard error of the mean is well below 0.1 LSB.
        let inputs = [0.1f32, -0.3, 0.5, -0.7];
        let arr = f32x4::from_array(inputs);
        let mut lane_samples: [Vec<i32>; 4] = Default::default();
        for _ in 0..1000 {
            let r = f32_to_i32(BitDepth::Bits16, arr, Dither::Dither);
            for i in 0..4 {
                lane_samples[i].push(r[i]);
            }
        }
        for i in 0..4 {
            let max = *lane_samples[i].iter().max().unwrap();
            let min = *lane_samples[i].iter().min().unwrap();
            assert!(
                max - min <= 2,
                "lane {i} spread too large: {min}..{max} (range {})",
                max - min
            );
            let mean: f64 = lane_samples[i].iter().map(|&v| v as f64).sum::<f64>()
                / lane_samples[i].len() as f64;
            let ref_val = (inputs[i] * 32_768.0_f32).round() as i32;
            assert!(
                (mean - ref_val as f64).abs() < 0.5,
                "lane {i} mean {mean} drifted from analytical reference {ref_val}"
            );
        }
    }

    #[test]
    fn test_downmix_stereo_passthrough() {
        let input = vec![0.1, -0.2, 0.3, -0.4];
        let mut out = Vec::new();
        downmix_to_stereo(&input, 2, &mut out);
        assert_eq!(out, input);
    }

    #[test]
    fn test_downmix_mono_to_stereo() {
        // 3 samples: all go through the scalar remainder path (< 4 samples per chunk)
        let input = vec![0.5, -0.5, 0.25];
        let mut out = Vec::new();
        downmix_to_stereo(&input, 1, &mut out);
        assert_eq!(out, vec![0.5, 0.5, -0.5, -0.5, 0.25, 0.25]);
    }

    #[test]
    fn test_downmix_mono_to_stereo_simd_exact() {
        // 4 samples: exercises exactly one SIMD chunk, no remainder
        let input = vec![0.1, 0.2, 0.3, 0.4];
        let mut out = Vec::new();
        downmix_to_stereo(&input, 1, &mut out);
        assert_eq!(out, vec![0.1, 0.1, 0.2, 0.2, 0.3, 0.3, 0.4, 0.4]);
    }

    #[test]
    fn test_downmix_mono_to_stereo_simd_with_remainder() {
        // 6 samples: one SIMD chunk (4) + scalar remainder (2)
        let input = vec![0.1, 0.2, 0.3, 0.4, 0.5, 0.6];
        let mut out = Vec::new();
        downmix_to_stereo(&input, 1, &mut out);
        assert_eq!(
            out,
            vec![0.1, 0.1, 0.2, 0.2, 0.3, 0.3, 0.4, 0.4, 0.5, 0.5, 0.6, 0.6]
        );
    }

    #[test]
    fn test_downmix_5_1_bs775() {
        // One frame: FL=0.1, FR=0.2, FC=0.3, LFE=0.9 (dropped), BL=0.4, BR=0.5
        let input = vec![0.1, 0.2, 0.3, 0.9, 0.4, 0.5];
        let mut out = Vec::new();
        downmix_to_stereo(&input, 6, &mut out);
        assert_eq!(out.len(), 2);
        let expected_l = 0.1 + DOWNMIX_ATTEN * (0.3 + 0.4);
        let expected_r = 0.2 + DOWNMIX_ATTEN * (0.3 + 0.5);
        assert!(
            (out[0] - expected_l).abs() < 1e-6,
            "L: {} vs {}",
            out[0],
            expected_l
        );
        assert!(
            (out[1] - expected_r).abs() < 1e-6,
            "R: {} vs {}",
            out[1],
            expected_r
        );
    }

    #[test]
    fn test_downmix_clamps_overflow() {
        // 5.1 frame engineered so L = 1.0 + 0.707*1.0 + 0.707*1.0 ≈ 2.41 → clamps to 1.0
        let input = vec![1.0, 1.0, 1.0, 0.0, 1.0, 1.0];
        let mut out = Vec::new();
        downmix_to_stereo(&input, 6, &mut out);
        assert_eq!(out, vec![1.0, 1.0]);
        // Negative side
        let input = vec![-1.0, -1.0, -1.0, 0.0, -1.0, -1.0];
        downmix_to_stereo(&input, 6, &mut out);
        assert_eq!(out, vec![-1.0, -1.0]);
    }

    #[test]
    fn test_downmix_frame_count() {
        // 12 samples / 6 channels = 2 frames → 2 stereo frames = 4 samples out
        let input = vec![0.0; 12];
        let mut out = Vec::new();
        downmix_to_stereo(&input, 6, &mut out);
        assert_eq!(out.len(), 4);
    }

    #[test]
    fn test_downmix_reuses_buffer() {
        // Calling twice with different inputs must clear any prior content.
        let mut out = vec![99.0, 99.0, 99.0];
        downmix_to_stereo(&[0.0; 6], 6, &mut out);
        assert_eq!(out, vec![0.0, 0.0]);
    }

    #[test]
    fn test_downmix_7_1_bs775() {
        // One frame: FL=0.1, FR=0.2, FC=0.1, LFE=0.0 (dropped), BL=0.1, BR=0.1, SL=0.1, SR=0.1
        // Values kept small to stay below the ±1.0 clamp.
        let input = vec![0.1f32, 0.2, 0.1, 0.0, 0.1, 0.1, 0.1, 0.1];
        let mut out = Vec::new();
        downmix_to_stereo(&input, 8, &mut out);
        assert_eq!(out.len(), 2);
        let expected_l = 0.1 + DOWNMIX_ATTEN * (0.1 + 0.1 + 0.1);
        let expected_r = 0.2 + DOWNMIX_ATTEN * (0.1 + 0.1 + 0.1);
        assert!(
            (out[0] - expected_l).abs() < 1e-6,
            "L: {} vs {}",
            out[0],
            expected_l
        );
        assert!(
            (out[1] - expected_r).abs() < 1e-6,
            "R: {} vs {}",
            out[1],
            expected_r
        );
    }

    #[test]
    fn test_downmix_beyond_8_channels() {
        // 9-channel frame: standard 7.1 + one extra channel at index 8.
        // Extra channel (0.5) is mixed equally into both sides with DOWNMIX_ATTEN.
        // FL=0.1, FR=0.2, FC=0.0, LFE=0.0, BL=0.0, BR=0.0, SL=0.0, SR=0.0, extra=0.5
        let input = vec![0.1f32, 0.2, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.5];
        let mut out = Vec::new();
        downmix_to_stereo(&input, 9, &mut out);
        assert_eq!(out.len(), 2);
        let expected_l = 0.1 + DOWNMIX_ATTEN * 0.5;
        let expected_r = 0.2 + DOWNMIX_ATTEN * 0.5;
        assert!(
            (out[0] - expected_l).abs() < 1e-6,
            "L: {} vs {}",
            out[0],
            expected_l
        );
        assert!(
            (out[1] - expected_r).abs() < 1e-6,
            "R: {} vs {}",
            out[1],
            expected_r
        );
    }

    #[test]
    fn test_downmix_zero_channels() {
        // 0-channel input: stereo output must be empty.
        let mut out = vec![1.0, 2.0];
        downmix_to_stereo(&[], 0, &mut out);
        assert!(out.is_empty());
    }

    #[test]
    fn test_i32_to_i16le_bytes() {
        // Known byte pattern: low 2 bytes of each i32, in LE order.
        let arr = [0x00010203_i32, 0x04050607, 0x08090A0B, 0x0C0D0E0F];
        let mut buf = [0u8; 8];
        i32_to_i16le(&arr, &mut buf);
        assert_eq!(buf, [0x03, 0x02, 0x07, 0x06, 0x0B, 0x0A, 0x0F, 0x0E]);
    }

    #[test]
    fn test_i32_to_i16be_bytes() {
        // Same values, bytes of low i16 in BE order.
        let arr = [0x00010203_i32, 0x04050607, 0x08090A0B, 0x0C0D0E0F];
        let mut buf = [0u8; 8];
        i32_to_i16be(&arr, &mut buf);
        assert_eq!(buf, [0x02, 0x03, 0x06, 0x07, 0x0A, 0x0B, 0x0E, 0x0F]);
    }

    #[test]
    fn test_i32_to_i24le_bytes() {
        // Low 3 bytes of each i32, in LE order.
        let arr = [0x00010203_i32, 0x04050607, 0x08090A0B, 0x0C0D0E0F];
        let mut buf = [0u8; 12];
        i32_to_i24le(&arr, &mut buf);
        assert_eq!(
            buf,
            [
                0x03, 0x02, 0x01, 0x07, 0x06, 0x05, 0x0B, 0x0A, 0x09, 0x0F, 0x0E, 0x0D
            ]
        );
    }

    #[test]
    fn test_i32_to_i24be_bytes() {
        // to_be_bytes()[1..] for each i32: drops MSB, emits remaining 3 in BE order.
        let arr = [0x00010203_i32, 0x04050607, 0x08090A0B, 0x0C0D0E0F];
        let mut buf = [0u8; 12];
        i32_to_i24be(&arr, &mut buf);
        assert_eq!(
            buf,
            [
                0x01, 0x02, 0x03, 0x05, 0x06, 0x07, 0x09, 0x0A, 0x0B, 0x0D, 0x0E, 0x0F
            ]
        );
    }

    #[test]
    fn test_i32_to_i16le_negative() {
        // Negative values exercise the sign-bit byte path.
        let arr = [-1_i32, -2, i16::MIN as i32, i16::MAX as i32];
        let mut buf = [0u8; 8];
        i32_to_i16le(&arr, &mut buf);
        let mut expected = [0u8; 8];
        expected[0..2].copy_from_slice(&(-1_i16).to_le_bytes());
        expected[2..4].copy_from_slice(&(-2_i16).to_le_bytes());
        expected[4..6].copy_from_slice(&i16::MIN.to_le_bytes());
        expected[6..8].copy_from_slice(&i16::MAX.to_le_bytes());
        assert_eq!(buf, expected);
    }

    #[test]
    fn test_i32_to_i24be_negative() {
        // Verify sign-byte handling: for -1 (0xFFFFFFFF), to_be_bytes()[1..] = [0xFF,0xFF,0xFF].
        let arr = [-1_i32, -1, -1, -1];
        let mut buf = [0u8; 12];
        i32_to_i24be(&arr, &mut buf);
        assert_eq!(buf, [0xFF; 12]);
    }

    #[test]
    fn test_samples_to_i32_remainder_path_16bit() {
        // 6 samples: one SIMD chunk of 4 + a 2-sample remainder. Exercises the
        // odd-tail branch in samples_to_i32 with dithered 16-bit output.
        let input = [0.25f32, -0.25, 0.5, -0.5, 0.1, -0.1];
        let mut out = Vec::new();
        samples_to_i32(&input, &mut out, BitDepth::Bits16, Dither::Dither);
        assert_eq!(out.len(), 6);
        for &v in &out {
            assert!(v >= i16::MIN as i32 && v <= i16::MAX as i32);
        }
        let ref4 = (0.1_f32 * 32_768.0).round() as i32;
        let ref5 = (-0.1_f32 * 32_768.0).round() as i32;
        assert!((out[4] - ref4).abs() <= 1);
        assert!((out[5] - ref5).abs() <= 1);
    }

    #[test]
    fn test_samples_to_i32_matches_per_chunk_and_reuses_buffer() {
        // 10 samples: two full chunks + a 2-sample remainder, including clamp/NaN cases.
        // Output must equal the per-chunk f32_to_i32 results, with the stale contents
        // of a reused, over-long buffer fully discarded.
        let input = [
            0.25f32,
            -0.25,
            1.5,
            -1.5,
            f32::NAN,
            0.0,
            0.999,
            -0.999,
            0.1,
            -0.1,
        ];
        for bd in [BitDepth::Bits16, BitDepth::Bits24] {
            // Reused buffer that starts longer than the output and full of junk.
            let mut out = vec![0x5A5A_5A5A; 32];
            samples_to_i32(&input, &mut out, bd, Dither::NoDither);
            let mut expected = Vec::new();
            for chunk in [&input[0..4], &input[4..8]] {
                let arr = f32x4::from_array(chunk.try_into().unwrap());
                expected.extend_from_slice(&f32_to_i32(bd, arr, Dither::NoDither));
            }
            let tail = f32x4::from_array([input[8], input[9], 0.0, 0.0]);
            expected.extend_from_slice(&f32_to_i32(bd, tail, Dither::NoDither)[0..2]);
            assert_eq!(out, expected);
        }
    }
}
