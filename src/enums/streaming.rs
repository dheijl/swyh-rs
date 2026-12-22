//! Streaming-related enumerations and the [`StreamingContext`] helper struct.
//!
//! Covers [`StreamingFormat`] (LPCM/WAV/RF64/FLAC), [`BitDepth`], [`StreamSize`],
//! [`Endian`], and [`StreamingState`], plus [`StreamingContext`] which aggregates
//! all per-connection streaming parameters.

use ecow::{EcoString, eco_format};
use serde::{Deserialize, Serialize};
use std::{convert::From, fmt, str::FromStr};
use tiny_http_dh::Request;

use crate::{
    globals::statics::get_config, rendercontrol::WavData, server::query_params::StreamingParams,
};

/// streaming state
#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum StreamingState {
    Started,
    Ended,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Serialize, Deserialize)]
pub enum StreamingFormat {
    Lpcm,
    Wav,
    Flac,
    Rf64,
}

impl StreamingFormat {
    pub const ALL: [StreamingFormat; 4] = [
        StreamingFormat::Lpcm,
        StreamingFormat::Wav,
        StreamingFormat::Flac,
        StreamingFormat::Rf64,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            StreamingFormat::Lpcm => "lpcm",
            StreamingFormat::Wav => "wav",
            StreamingFormat::Flac => "flac",
            StreamingFormat::Rf64 => "rf64",
        }
    }
}

impl fmt::Display for StreamingFormat {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for StreamingFormat {
    type Err = ();

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.to_ascii_lowercase().as_str() {
            "lpcm" | "raw" => Ok(StreamingFormat::Lpcm),
            "wav" => Ok(StreamingFormat::Wav),
            "flac" => Ok(StreamingFormat::Flac),
            "rf64" => Ok(StreamingFormat::Rf64),
            _ => Err(()),
        }
    }
}

impl StreamingFormat {
    pub fn needs_wav_hdr(self) -> bool {
        self == StreamingFormat::Wav || self == StreamingFormat::Rf64
    }

    pub fn dlna_audio_string(self, bps: BitDepth) -> String {
        match self {
            StreamingFormat::Flac => "audio/FLAC".to_string(),
            StreamingFormat::Wav | StreamingFormat::Rf64 => "audio/wave;codec=1 (WAV)".to_string(),
            StreamingFormat::Lpcm => {
                if bps == BitDepth::Bits16 {
                    "audio/L16 (LPCM)".to_string()
                } else {
                    "audio/L24 (LPCM)".to_string()
                }
            }
        }
    }
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Serialize, Deserialize)]
pub enum StreamSize {
    NoneChunked,
    U32maxChunked,
    U32maxNotChunked,
    U64maxChunked,
    U64maxNotChunked,
}

/// Body-size parameters for a tiny-http response, see [`StreamSize::values`].
#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub struct BodySize {
    /// Declared `Content-Length`, `None` if unknown.
    pub content_length: Option<usize>,
    /// Content length from which tiny-http switches to chunked transfer.
    pub chunk_threshold: usize,
}

impl StreamSize {
    /// The tiny-http content length and chunked threshold for this stream size.
    ///
    /// The "NotChunked" variants set the content length to MAX-1 and the threshold to MAX
    /// so tiny-http never triggers chunked transfer (threshold must exceed content length).
    #[must_use]
    pub const fn values(self) -> BodySize {
        let (content_length, chunk_threshold) = match self {
            StreamSize::NoneChunked => (None, 8192),
            StreamSize::U32maxChunked => (Some(u32::MAX as usize), 8192),
            StreamSize::U32maxNotChunked => (Some((u32::MAX - 1) as usize), u32::MAX as usize),
            StreamSize::U64maxChunked => (Some(u64::MAX as usize), 8192),
            StreamSize::U64maxNotChunked => (Some((u64::MAX - 1) as usize), u64::MAX as usize),
        };
        BodySize {
            content_length,
            chunk_threshold,
        }
    }
}

impl StreamSize {
    pub const ALL: [StreamSize; 5] = [
        StreamSize::U64maxNotChunked,
        StreamSize::NoneChunked,
        StreamSize::U64maxChunked,
        StreamSize::U32maxNotChunked,
        StreamSize::U32maxChunked,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            StreamSize::NoneChunked => "NoneChunked",
            StreamSize::U32maxChunked => "U32maxChunked",
            StreamSize::U32maxNotChunked => "U32maxNotChunked",
            StreamSize::U64maxChunked => "U64maxChunked",
            StreamSize::U64maxNotChunked => "U64maxNotChunked",
        }
    }
}

impl fmt::Display for StreamSize {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for StreamSize {
    type Err = ();

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.to_ascii_lowercase().as_str() {
            "nonechunked" => Ok(StreamSize::NoneChunked),
            "u32maxchunked" => Ok(StreamSize::U32maxChunked),
            "u32maxnotchunked" => Ok(StreamSize::U32maxNotChunked),
            "u64maxchunked" => Ok(StreamSize::U64maxChunked),
            "u64maxnotchunked" => Ok(StreamSize::U64maxNotChunked),
            _ => Ok(StreamSize::NoneChunked),
        }
    }
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Serialize, Deserialize)]
pub enum BitDepth {
    Bits24 = 24,
    Bits16 = 16,
}

impl BitDepth {
    /// Right-shift applied to an `i32` sample to extract the target bit depth.
    /// `i32 >> 8` yields 24 significant bits; `i32 >> 16` yields 16.
    pub const fn shift_value(&self) -> u8 {
        match self {
            BitDepth::Bits24 => 8u8,
            BitDepth::Bits16 => 16u8,
        }
    }

    /// Number of bytes per sample in the output stream.
    pub const fn bytes(self) -> usize {
        match self {
            BitDepth::Bits16 => 2,
            BitDepth::Bits24 => 3,
        }
    }
}

impl From<u16> for BitDepth {
    fn from(bps: u16) -> Self {
        match bps {
            16 => BitDepth::Bits16,
            24 => BitDepth::Bits24,
            _ => BitDepth::Bits16,
        }
    }
}

impl fmt::Display for BitDepth {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            BitDepth::Bits16 => f.write_str("16"),
            BitDepth::Bits24 => f.write_str("24"),
        }
    }
}

impl FromStr for BitDepth {
    type Err = ();

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "16" => Ok(BitDepth::Bits16),
            "24" => Ok(BitDepth::Bits24),
            _ => Ok(BitDepth::Bits16),
        }
    }
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Serialize, Deserialize)]
pub enum Endian {
    Little,
    Big,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Serialize, Deserialize)]
pub enum Dither {
    Dither,
    NoDither,
}

impl From<bool> for Dither {
    fn from(use_dither: bool) -> Self {
        if use_dither {
            Dither::Dither
        } else {
            Dither::NoDither
        }
    }
}

/// All per-connection streaming parameters, fully initialised in one shot by [`StreamingContext::new`].
#[derive(Debug)]
pub struct StreamingContext {
    pub sample_rate: u32,
    pub sample_format: cpal::SampleFormat,
    pub bits_per_sample: BitDepth,
    pub streaming_format: StreamingFormat,
    pub buffering_delay_msec: u32,
    pub latency_reduction_delay_msec: u32,
    pub latency_reduction_msec: u32,
    pub remote_addr: EcoString, // ip:port
    pub remote_ip: EcoString,   // ip only
    pub chunksize: usize,
    pub streamsize: Option<usize>,
    pub url: EcoString,
    pub use_dither: Dither,
    /// See `StreamingParams::slim` — this connection is a SlimProto
    /// client's own `strm`-triggered fetch.
    pub slim: bool,
}

impl StreamingContext {
    /// Build a fully-initialised `StreamingContext` from config, a live request, and its parsed URL params.
    pub fn new(wd: WavData, rq: &Request, params: &StreamingParams) -> StreamingContext {
        let url = EcoString::from(rq.url());
        let remote_addr = eco_format!("{}", rq.remote_addr().unwrap());
        let mut remote_ip = remote_addr.clone();
        if let Some(i) = remote_addr.find(':') {
            remote_ip.truncate(i);
        }
        let cfg = get_config();
        let streaming_format = params
            .fmt
            .or(cfg.streaming_format)
            .unwrap_or(StreamingFormat::Flac);
        let bits_per_sample = params
            .bd
            .unwrap_or(BitDepth::from(cfg.bits_per_sample.unwrap_or(16)));
        let body_size = params
            .ss
            .unwrap_or_else(|| cfg.stream_size_for(streaming_format).unwrap())
            .values();
        // tiny_http can't use chunked transfer-encoding for HTTP/1.0 (it didn't
        // exist before 1.1), and without a declared Content-Length it falls back
        // to buffering the *entire* response body into memory via `read_to_end()`
        // before writing anything at all — fatal for a live/infinite audio
        // stream, which never returns EOF (verified against tiny_http 0.12's
        // `Response::raw_print`). SlimProto requests arrive as HTTP/1.0 because
        // *we* put that request line in the `strm` packet (`slimproto/strm.rs`):
        // squeezelite sends the server-supplied header verbatim (`stream_sock()`
        // / `send_header()` in its `stream.c`). It must stay 1.0: squeezelite
        // treats everything after the response headers as raw body and has no
        // chunked-decoding support. So force one of the "NotChunked" variants (a
        // large declared size, same trick already used for the WAV/RF64 headers'
        // own "infinite" size fields) whenever nothing more specific was already
        // requested.
        let body_size = if body_size.content_length.is_none() && *rq.http_version() <= (1, 0) {
            StreamSize::U64maxNotChunked.values()
        } else {
            body_size
        };

        StreamingContext {
            sample_rate: wd.sample_rate,
            sample_format: wd.sample_format,
            bits_per_sample,
            streaming_format,
            buffering_delay_msec: cfg.buffering_delay_msec.unwrap_or(0),
            latency_reduction_delay_msec: cfg.latency_reduction_delay_msec.unwrap_or(0),
            latency_reduction_msec: cfg.latency_reduction_msec.unwrap_or(0),
            remote_addr,
            remote_ip,
            chunksize: body_size.chunk_threshold,
            streamsize: body_size.content_length,
            url,
            use_dither: Dither::from(cfg.use_dither.unwrap_or(true)),
            slim: params.slim,
        }
    }

    #[inline]
    pub fn needs_wav_hdr(&self) -> bool {
        self.streaming_format.needs_wav_hdr()
    }

    /// Byte length of the WAV/RF64 header prepended to this stream, or 0 for LPCM/FLAC.
    #[inline]
    pub const fn wav_header_size(&self) -> usize {
        match self.streaming_format {
            StreamingFormat::Wav => 44,
            StreamingFormat::Rf64 => 80,
            _ => 0,
        }
    }

    /// Build a `Content-Range` header value for a 206 response starting at `start`.
    /// Falls back to a large sentinel when `streamsize` is unknown (chunked), keeping
    /// the header RFC 7233-compliant (last-byte-pos must be a concrete value).
    pub fn content_range_value(&self, start: usize) -> String {
        let size = self.streamsize.unwrap_or(usize::MAX - 1);
        format!("bytes {start}-{}/{size}", size.saturating_sub(1))
    }

    pub fn dlna_audio_string(&self) -> String {
        self.streaming_format
            .dlna_audio_string(self.bits_per_sample)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stream_size_values() {
        const U32: usize = u32::MAX as usize;
        const U64: usize = u64::MAX as usize;
        for (size, content_length, chunk_threshold) in [
            (StreamSize::NoneChunked, None, 8192),
            (StreamSize::U32maxChunked, Some(U32), 8192),
            (StreamSize::U32maxNotChunked, Some(U32 - 1), U32),
            (StreamSize::U64maxChunked, Some(U64), 8192),
            (StreamSize::U64maxNotChunked, Some(U64 - 1), U64),
        ] {
            let expected = BodySize {
                content_length,
                chunk_threshold,
            };
            assert_eq!(size.values(), expected, "{size}");
        }
    }
}
