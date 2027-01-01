//! FLAC encoding pipeline.
//!
//! [`FlacWriter`] implements [`std::io::Write`] and feeds encoded bytes into a crossbeam channel.
//! [`FlacChannel`] owns a background encoding thread that reads captured f32 samples,
//! encodes them with `flac-bound`, and injects near-silence bursts when no samples arrive.

use crate::{
    audio::{rwstream::AudioSamples, samples_conv::samples_to_i32},
    enums::streaming::{BitDepth, Dither},
    fl,
    globals::statics::THREAD_STACK,
    utils::ui_logger::{LogCategory, ui_log},
};
use crossbeam_channel::{Receiver, Sender, unbounded};
use fastrand::Rng;
use flac_bound::{FlacEncoder, WriteWrapper};
use std::{
    io::{Error, ErrorKind, Write},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering::Relaxed},
    },
    time::Duration,
};

const NOISE_PERIOD_MS: u64 = 250; // milliseconds

/// Samples per channel in a FLAC frame: the libFLAC default for our compression level,
/// set explicitly because `max_encoded_chunks` depends on it
const FLAC_BLOCK_SIZE: u32 = 1152;

/// The number of encoded chunks (one FLAC frame each) in `backlog_ms` of audio.
///
/// If more are waiting the client reads too slowly (or not at all), and the encoder ends
/// with an error, which disconnects the client once it has read what is still queued.
/// A client that doesn't read at all is disconnected by the server's write timeout.
fn max_encoded_chunks(sample_rate: u32, backlog_ms: u64) -> usize {
    (u64::from(sample_rate) * backlog_ms / (1000 * u64::from(FLAC_BLOCK_SIZE))) as usize
}

/// the flacwriter receives the data from the encoder
/// and writes them to the flac output channel
pub(crate) struct FlacWriter {
    flac_out: Sender<Vec<u8>>,
    /// Max number of chunks waiting in `flac_out`. Not a bounded channel, because
    /// that allocates room for all of them up front.
    max_chunks: usize,
    /// Set when `flac_out` was full: a chunk is lost, so nothing may follow it
    overflowed: bool,
}

impl FlacWriter {
    #[must_use]
    pub(crate) fn new(flac_out: Sender<Vec<u8>>, max_chunks: usize) -> FlacWriter {
        FlacWriter {
            flac_out,
            max_chunks,
            overflowed: false,
        }
    }
}

impl Write for FlacWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let aborted = |msg| Err(Error::new(ErrorKind::ConnectionAborted, msg));
        if self.overflowed {
            return aborted("FlacWriter channel overflow");
        }
        // this is the only sender, so the channel can't fill up after this check
        if self.flac_out.len() >= self.max_chunks {
            self.overflowed = true;
            ui_log(LogCategory::Error, &fl!("err-client-too-slow"));
            return aborted("FlacWriter channel overflow");
        }
        match self.flac_out.send(buf.to_vec()) {
            Ok(()) => Ok(buf.len()),
            Err(_) => aborted("FlacWriter channel disconnected"),
        }
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// a FlacChannel is set up by the channelstream
/// the ChannelStream writes the captured f32 samples
/// to the samples_in channel for encoding
#[derive(Clone)]
pub(crate) struct FlacChannel {
    /// The encoded data. The encoder thread owns the only `Sender`, so this
    /// disconnects when the encoder ends for whatever reason, and a reader is
    /// never left waiting for data that will not come.
    pub(crate) flac_in: Receiver<Vec<u8>>,
    active: Arc<AtomicBool>,
}

impl FlacChannel {
    /// Start encoding the samples from `samples_rdr` in a separate thread.
    /// The encoder ends if more than `max_backlog_ms` of encoded audio is waiting to be read.
    /// If the encoder can't be started this is logged, and `flac_in` is disconnected.
    #[must_use]
    pub(crate) fn start(
        samples_rdr: Receiver<AudioSamples>,
        sample_rate: u32,
        bits_per_sample: BitDepth,
        channels: u16,
        use_dither: Dither,
        max_backlog_ms: u64,
    ) -> FlacChannel {
        let (flac_out, flac_in): (Sender<Vec<u8>>, Receiver<Vec<u8>>) = unbounded();
        let max_chunks = max_encoded_chunks(sample_rate, max_backlog_ms);
        let active = Arc::new(AtomicBool::new(true));
        let l_active = active.clone();
        let spawned = std::thread::Builder::new()
            .name("flac_encoder".into())
            .stack_size(THREAD_STACK)
            .spawn(move || {
                let ended_normally = run_encoder(
                    &samples_rdr,
                    FlacWriter::new(flac_out, max_chunks),
                    &l_active,
                    sample_rate,
                    bits_per_sample,
                    channels,
                    use_dither,
                );
                // a failure has already been logged
                if ended_normally {
                    ui_log(LogCategory::Info, &fl!("flac-encoder-exit"));
                }
            });
        if let Err(e) = spawned {
            ui_log(
                LogCategory::Error,
                &fl!("err-flac-spawn", "error" = format!("{e:?}")),
            );
        }
        FlacChannel { flac_in, active }
    }

    /// Tell the encoder thread to stop.
    pub(crate) fn stop(&self) {
        self.active.store(false, Relaxed);
    }
}

/// The encoder thread: encode samples until `active` is cleared or an error occurs.
/// Returns `false` after an error, which has then been logged.
fn run_encoder(
    samples_rdr: &Receiver<AudioSamples>,
    mut writer: FlacWriter,
    active: &AtomicBool,
    sr: u32,
    bd: BitDepth,
    ch: u16,
    use_dither: Dither,
) -> bool {
    let mut outw = WriteWrapper(&mut writer);
    let Some(enc) = FlacEncoder::new() else {
        ui_log(LogCategory::Error, &fl!("err-flac-cant-start"));
        return false;
    };
    let mut enc = match enc
        .channels(ch as u32)
        .bits_per_sample(bd as u32)
        .sample_rate(sr)
        .compression_level(1)
        .blocksize(FLAC_BLOCK_SIZE) // after the compression level
        .set_limit_min_bitrate(true)
        .init_write(&mut outw)
    {
        Ok(enc) => enc,
        Err(e) => {
            ui_log(
                LogCategory::Error,
                &fl!("err-flac-start-error", "error" = format!("{e:?}")),
            );
            return false;
        }
    };
    // create the random generator for the white noise
    let mut rng = fastrand::Rng::with_seed(79);
    // init NOISE feature and preallocate the noise buffer
    const DIVISOR: u64 = 1000 / NOISE_PERIOD_MS;
    let noise_bufsize = ((sr * u32::from(ch)) / DIVISOR as u32) as usize;
    let mut noise_buf: Vec<i32> = vec![0; noise_bufsize];
    // read and FLAC encode samples
    let mut time_out = Duration::from_millis(NOISE_PERIOD_MS);
    let mut i32_samples = Vec::<i32>::with_capacity(16384);
    let mut ended_normally = true;
    while active.load(Relaxed) {
        if let Ok(f32_samples) = samples_rdr.recv_timeout(time_out) {
            time_out = Duration::from_millis(NOISE_PERIOD_MS);
            samples_to_i32(&f32_samples, &mut i32_samples, bd, use_dither);
            if enc
                .process_interleaved(&i32_samples, (i32_samples.len() / ch as usize) as u32)
                .is_err()
            {
                ui_log(LogCategory::Warning, &fl!("flac-encoder-end"));
                ended_normally = false;
                break;
            }
        } else if active.load(Relaxed) {
            time_out = Duration::from_millis(NOISE_PERIOD_MS * 2);
            // if no samples for a certain time: send very faint near silence bursts
            fill_noise_buffer(&mut rng, &mut noise_buf);
            if enc
                .process_interleaved(&noise_buf, (noise_buf.len() / ch as usize) as u32)
                .is_err()
            {
                ui_log(LogCategory::Warning, &fl!("flac-encoder-silence-end"));
                ended_normally = false;
                break;
            }
        }
    }
    let _ = enc.finish(); // thread stopped, for whatever reason
    ended_normally
}

/// Lowest noise sample value (inclusive), in LSB of the output bit depth.
const NOISE_MIN: i32 = -4;
/// Highest noise sample value (exclusive), in LSB of the output bit depth.
const NOISE_MAX: i32 = 4;

/// Fill the pre-allocated noise buffer with very faint white noise:
/// uniformly distributed integers in `[NOISE_MIN, NOISE_MAX)` LSB.
///
/// The samples are right-justified, so the amplitude in LSB is the same for
/// every bit depth (and thus ~48 dB quieter at 24 bit than at 16 bit).
/// The range size is a power of two, so `fastrand` never needs to reject a draw.
fn fill_noise_buffer(rng: &mut Rng, noise_buf: &mut [i32]) {
    noise_buf
        .iter_mut()
        .for_each(|s| *s = rng.i32(NOISE_MIN..NOISE_MAX));
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{thread::sleep, time::Instant};

    const NOISE_VALUES: usize = (NOISE_MAX - NOISE_MIN) as usize;

    /// one 250 ms burst of 48 kHz stereo, the typical real-world noise buffer
    fn noise_burst(rng: &mut Rng) -> Vec<i32> {
        let mut buf = vec![0; 48_000 * 2 / 4];
        fill_noise_buffer(rng, &mut buf);
        buf
    }

    /// receive encoded data until the encoder disconnects, `false` if it never does
    fn drains_and_disconnects(flac: &FlacChannel) -> bool {
        use crossbeam_channel::RecvTimeoutError::{Disconnected, Timeout};
        loop {
            match flac.flac_in.recv_timeout(Duration::from_secs(5)) {
                Ok(_) => {}
                Err(Disconnected) => return true,
                Err(Timeout) => return false,
            }
        }
    }

    #[test]
    fn reader_is_disconnected_when_encoder_cannot_start() {
        let (_tx, rx) = unbounded();
        // far above the maximum sample rate, so rejected by the encoder
        let flac = FlacChannel::start(rx, u32::MAX, BitDepth::Bits16, 2, Dither::NoDither, 30_000);
        assert!(drains_and_disconnects(&flac));
    }

    #[test]
    fn encoder_produces_flac_and_disconnects_when_stopped() {
        let (tx, rx) = unbounded();
        let flac = FlacChannel::start(rx, 48_000, BitDepth::Bits16, 2, Dither::NoDither, 30_000);
        tx.send(AudioSamples::from(vec![0.1f32; 48_000])).unwrap();
        let first = flac.flac_in.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(first.starts_with(b"fLaC"), "{first:02x?}");
        // the STREAMINFO block starts with the min and max block size
        let info = flac.flac_in.recv_timeout(Duration::from_secs(5)).unwrap();
        let size = (FLAC_BLOCK_SIZE as u16).to_be_bytes();
        let header = [first, info].concat();
        assert_eq!(header[8..12], [size, size].concat(), "{header:02x?}");
        flac.stop();
        assert!(drains_and_disconnects(&flac));
    }

    #[test]
    fn max_encoded_chunks_depends_on_rate_and_backlog() {
        assert_eq!(max_encoded_chunks(44_100, 30_000), 1148);
        assert_eq!(max_encoded_chunks(48_000, 30_000), 1250);
        assert_eq!(max_encoded_chunks(96_000, 30_000), 2500);
        assert_eq!(max_encoded_chunks(192_000, 30_000), 5000);
        // 30 s + 30 s of upfront buffering
        assert_eq!(max_encoded_chunks(48_000, 60_000), 2500);
        // the largest possible upfront buffering must not overflow
        let backlog_ms = 30_000 + u64::from(u32::MAX);
        assert_eq!(max_encoded_chunks(192_000, backlog_ms), 715_832_882);
    }

    #[test]
    fn encoder_ends_when_the_client_is_too_slow() {
        let (tx, rx) = unbounded();
        let flac = FlacChannel::start(rx, 48_000, BitDepth::Bits16, 2, Dither::NoDither, 30_000);
        // more input than fits in the output channel, which nobody reads
        let chunk = AudioSamples::from(vec![0.1f32; 4096 * 2]);
        let max_chunks = max_encoded_chunks(48_000, 30_000);
        for _ in 0..max_chunks {
            // fails if the encoder has already ended
            let _ = tx.send(chunk.clone());
        }
        // the encoder thread owns the only receiver, so sending fails once it has ended
        let start = Instant::now();
        while tx.send(AudioSamples::from(vec![])).is_ok() {
            assert!(
                start.elapsed() < Duration::from_secs(30),
                "the encoder is still running"
            );
            sleep(Duration::from_millis(10));
        }
        // what was already encoded can still be read, and then the stream ends
        assert_eq!(flac.flac_in.len(), max_chunks);
        assert!(drains_and_disconnects(&flac));
    }

    #[test]
    fn writer_refuses_data_after_an_overflow() {
        let (flac_out, flac_in) = unbounded();
        let mut writer = FlacWriter::new(flac_out, 1);
        assert!(writer.write(b"1").is_ok());
        assert!(writer.write(b"2").is_err());
        // there is room again, but accepting more would leave a gap in the stream
        assert_eq!(flac_in.recv().unwrap(), b"1");
        assert!(writer.write(b"3").is_err());
        assert!(flac_in.is_empty());
    }

    #[test]
    fn noise_stays_within_range() {
        let mut rng = Rng::with_seed(79);
        let buf = noise_burst(&mut rng);
        assert!(buf.iter().all(|&s| (NOISE_MIN..NOISE_MAX).contains(&s)));
    }

    #[test]
    fn noise_is_not_silent() {
        let mut rng = Rng::with_seed(79);
        let buf = noise_burst(&mut rng);
        let nonzero = buf.iter().filter(|&&s| s != 0).count();
        // 7 of the 8 values are non-zero
        assert!(
            nonzero > buf.len() * 3 / 4,
            "only {nonzero} non-zero samples"
        );
    }

    #[test]
    fn noise_is_uniformly_distributed() {
        let mut rng = Rng::with_seed(79);
        let buf = noise_burst(&mut rng);
        let mut counts = [0usize; NOISE_VALUES];
        for &s in &buf {
            counts[(s - NOISE_MIN) as usize] += 1;
        }
        let expected = buf.len() / NOISE_VALUES; // 3000, std dev ~51
        for (i, &c) in counts.iter().enumerate() {
            let value = i as i32 + NOISE_MIN;
            assert!(
                c.abs_diff(expected) < expected / 10,
                "value {value} occurs {c} times, expected ~{expected}: {counts:?}"
            );
        }
    }

    #[test]
    fn noise_samples_are_uncorrelated() {
        let mut rng = Rng::with_seed(79);
        let buf = noise_burst(&mut rng);
        let n = buf.len() as f64;
        let mean = buf.iter().map(|&s| f64::from(s)).sum::<f64>() / n;
        let var = buf
            .iter()
            .map(|&s| (f64::from(s) - mean).powi(2))
            .sum::<f64>()
            / n;
        // lag-1 and lag-2 (same channel in stereo) autocorrelation should be ~0
        for lag in [1, 2] {
            let cov = buf
                .iter()
                .zip(&buf[lag..])
                .map(|(&a, &b)| (f64::from(a) - mean) * (f64::from(b) - mean))
                .sum::<f64>()
                / (n - lag as f64);
            let r = cov / var;
            // std error is 1/sqrt(n) ~ 0.0091
            assert!(r.abs() < 0.05, "lag-{lag} autocorrelation {r} too high");
        }
    }

    #[test]
    fn successive_bursts_differ() {
        let mut rng = Rng::with_seed(79);
        let first = noise_burst(&mut rng);
        let second = noise_burst(&mut rng);
        assert_ne!(first, second);
    }
}
