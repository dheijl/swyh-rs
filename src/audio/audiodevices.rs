//! Audio device enumeration and capture.
//!
//! Wraps `cpal` devices with [`Device`] and [`DeviceKind`], enumerates available output
//! devices, and sets up the input stream callbacks that feed captured samples to all
//! registered HTTP streaming clients.

use crate::{
    audio::{rwstream::AudioSamples, samples_conv::downmix_to_stereo},
    enums::messages::MessageType,
    fl,
    globals::statics::{RUN_RMS_MONITOR, get_clients_fast, get_config, get_msgchannel},
    utils::ui_logger::{LogCategory, ui_log},
};
use cpal::{
    BufferSize, Error, ErrorKind, InputCallbackInfo, Sample, SampleFormat, SizedSample,
    SupportedBufferSize, SupportedStreamConfig,
    traits::{DeviceTrait, HostTrait},
};
use crossbeam_channel::{Receiver, Sender};
use dasp_sample::ToSample;
use log::{debug, warn};
use std::sync::{Arc, Once, atomic::Ordering};

/// A [`cpal::Device`] with either a default input or default output config.
///
/// The internal device may be retrieved via [`AsRef::as_ref`].
pub struct Device {
    /// Indicates if `cpal::Device` is primarily output or input.
    kind: DeviceKind,
    /// Device name as reported by the backend.
    name: String,
    /// Default stream config based on [`DeviceKind`].
    stream_config: SupportedStreamConfig,
}

/// Type indicating whether a device is being treated as input or output.
pub enum DeviceKind {
    /// An input device such as S/PDIF in or a microphone.
    Input(cpal::Device),
    /// An output device such as speakers.
    Output(cpal::Device),
}

impl AsRef<cpal::Device> for DeviceKind {
    #[inline]
    fn as_ref(&self) -> &cpal::Device {
        match self {
            Self::Input(device) | Self::Output(device) => device,
        }
    }
}

impl DeviceKind {
    /// Returns the default [`cpal::SupportedStreamConfig`] regardless of device type.
    #[inline]
    pub fn default_config_any(&self) -> Result<cpal::SupportedStreamConfig, cpal::Error> {
        match self {
            DeviceKind::Input(device) => device.default_input_config(),
            DeviceKind::Output(device) => device.default_output_config(),
        }
    }

    /// Find a [`SupportedStreamConfig`] matching the given sample rate, format, and channel count.
    pub fn find_config(
        &self,
        wanted_rate: u32,
        wanted_fmt: SampleFormat,
        wanted_channels: u16,
    ) -> Option<SupportedStreamConfig> {
        let pred = |range: &cpal::SupportedStreamConfigRange| {
            range.sample_format() == wanted_fmt
                && range.channels() == wanted_channels
                && range.min_sample_rate() <= wanted_rate
                && range.max_sample_rate() >= wanted_rate
        };
        let found = match self {
            DeviceKind::Input(device) => device.supported_input_configs().ok()?.find(pred),
            DeviceKind::Output(device) => device.supported_output_configs().ok()?.find(pred),
        };
        found.map(|range| range.with_sample_rate(wanted_rate))
    }
}

///
/// get the cpal 0.16.0 compatible device name from the cpal::Device
///
fn get_device_name(device: &cpal::Device) -> Result<String, cpal::Error> {
    let desc = device.description()?;
    Ok(desc.name().to_string() + "-" + desc.driver().unwrap_or(""))
}

impl Device {
    /// Construct a [`Device`] from a [`cpal::Device`].
    ///
    /// Devices may support both input and output.
    /// This defaults to output if both are present on one device.
    pub fn from_device(device: cpal::Device) -> Result<Self, Error> {
        let name = get_device_name(&device).unwrap_or_else(|e| {
            debug!("Unable to retrieve device name due to:\n\t{e}");
            "Unknown/unnamed".into()
        });

        // Only use the default config for output or input
        // Prefer output if a device supports both
        let (kind, stream_config) = if let Ok(conf) = device.default_output_config() {
            debug!("    Default output stream config:\n      {conf:?}");
            (DeviceKind::Output(device), conf)
        } else {
            // If there's no output AND no input then return the error.
            let conf = device.default_input_config()?;
            debug!("    Default input stream config:\n      {conf:?}");
            (DeviceKind::Input(device), conf)
        };
        Ok(Self {
            kind,
            name,
            stream_config,
        })
    }

    /// Device name as reported by the operating system, or a reasonable default if the
    /// name can't be retrieved.
    #[must_use]
    pub fn name(&self) -> &str {
        self.name.as_str()
    }

    /// Default stream config
    #[must_use]
    pub fn default_config(&self) -> &SupportedStreamConfig {
        &self.stream_config
    }

    /// Find a [`SupportedStreamConfig`] matching the given sample rate, format, and channel count.
    pub fn find_config(
        &self,
        wanted_rate: u32,
        wanted_fmt: SampleFormat,
        wanted_channels: u16,
    ) -> Option<SupportedStreamConfig> {
        self.kind
            .find_config(wanted_rate, wanted_fmt, wanted_channels)
    }
}

impl AsRef<cpal::Device> for Device {
    /// Reference to the internal [`cpal::Device`].
    fn as_ref(&self) -> &cpal::Device {
        self.kind.as_ref()
    }
}

impl TryFrom<DeviceKind> for Device {
    type Error = Error;

    #[inline]
    fn try_from(kind: DeviceKind) -> Result<Self, Self::Error> {
        let name = get_device_name(kind.as_ref()).unwrap_or_else(|_| "Unknown/unnamed".into());
        let stream_config = kind.default_config_any()?;
        Ok(Self {
            kind,
            name,
            stream_config,
        })
    }
}

/// Type indicating whether a stream config is for input or output.
#[cfg(debug_assertions)]
#[derive(Debug)]
enum ConfigType {
    Input,
    Output,
}

/// Log all supported stream configs for both input and output devices.
#[cfg(debug_assertions)]
fn log_stream_configs(
    // Iterator returned by [cpal::Device::supported_input_configs] or [cpal::Device::supported_output_configs].
    configs: Result<impl Iterator<Item = cpal::SupportedStreamConfigRange>, cpal::Error>,
    cfg_type: ConfigType,
    // Device index in relation to the iterator returned by [cpal::Host::devices]
    device_index: usize,
) {
    match configs {
        Ok(configs) => {
            let mut configs = configs.peekable();
            if configs.peek().is_some() {
                debug!("    All supported {cfg_type:?} stream configs:");
                for (config_index, config) in configs.enumerate() {
                    debug!(
                        "      {}.{}. {:?}",
                        device_index + 1,
                        config_index + 1,
                        config
                    );
                }
            }
        }
        Err(e) => {
            debug!("Error retrieving {cfg_type:?} stream configs: {e:?}");
        }
    }
}

/// Enumerate all output (and loopback-capable input) devices across every available CPAL host.
#[must_use]
pub fn get_output_audio_devices() -> Vec<Device> {
    let mut result = Vec::new();
    debug!("Supported hosts:\n  {:?}", cpal::ALL_HOSTS);
    let available_hosts = cpal::available_hosts();
    debug!("Available hosts:\n  {available_hosts:?}");

    for host_id in available_hosts {
        debug!("{}", host_id.name());
        let Ok(host) = cpal::host_from_id(host_id).inspect_err(|e| {
            ui_log(
                LogCategory::Error,
                &format!("Failed to open audio host {}: {e}", host_id.name()),
            );
        }) else {
            continue;
        };

        let default_out = host
            .default_output_device()
            .and_then(|e| get_device_name(&e).ok());
        debug!("  Default Output Device:\n    {default_out:?}");

        let default_in = host
            .default_input_device()
            .and_then(|e| get_device_name(&e).ok());
        debug!("  Default Input Device:\n    {default_in:?}");

        let Ok(devices) = host.devices().inspect_err(|e| {
            ui_log(
                LogCategory::Error,
                &format!("Failed to enumerate devices for {}: {e}", host_id.name()),
            );
        }) else {
            continue;
        };
        debug!("  Devices: ");
        for (device_index, device) in devices.enumerate() {
            debug!(
                "  {}. \"{}\"",
                device_index + 1,
                get_device_name(&device).unwrap_or_default()
            );
            // List all of the supported stream configs per device.
            #[cfg(debug_assertions)]
            log_stream_configs(
                device.supported_output_configs(),
                ConfigType::Output,
                device_index,
            );
            #[cfg(debug_assertions)]
            log_stream_configs(
                device.supported_input_configs(),
                ConfigType::Input,
                device_index,
            );
            if let Ok(device) = Device::from_device(device) {
                result.push(device);
            } else {
                debug!("  Device seems to not support either input or output.");
            }
        }
    }

    result
}

/// Returns the system default output device, or `None` if unavailable.
#[must_use]
pub fn get_default_audio_output_device() -> Option<Device> {
    // audio hosts
    let default_host = cpal::default_host();
    default_host
        .default_output_device()
        .and_then(|device| DeviceKind::Output(device).try_into().ok())
}

/// Translates the configured capture buffer (`buffer_ms`, 0 = backend default) into the
/// CPAL `BufferSize` to request, clamped to the range the device reports (if any).
///
/// A fixed buffer works around the ALSA PulseAudio plugin (e.g. PulseAudio in a QEMU/KVM
/// VM without PipeWire) waking CPAL's capture thread far too often with CPAL's default buffer.
#[must_use]
pub fn capture_buffer_size(
    buffer_ms: u32,
    supported: &SupportedBufferSize,
    sample_rate: u32,
) -> BufferSize {
    if buffer_ms == 0 {
        return BufferSize::Default;
    }
    let frames = sample_rate.saturating_mul(buffer_ms) / 1000;
    debug_assert!(
        frames > 0,
        "zero-frame capture buffer: {buffer_ms} ms at {sample_rate} Hz"
    );
    match *supported {
        SupportedBufferSize::Range { min, max } if min <= max => {
            BufferSize::Fixed(frames.clamp(min, max))
        }
        _ => BufferSize::Fixed(frames),
    }
}

/// Captures audio from an *output* device by opening it as a loopback input stream.
/// The stream callback converts samples to f32 and fans them out to all registered HTTP clients.
/// `capture_buffer_ms` > 0 requests a fixed capture buffer (see [`capture_buffer_size`]);
/// if the device rejects it, capture falls back to the backend default buffer.
pub fn capture_output_audio(
    device_wrap: &Device,
    audio_cfg: &SupportedStreamConfig,
    capture_buffer_ms: u32,
    capture_sender: Sender<AudioSamples>,
) -> Option<cpal::Stream> {
    let device = device_wrap.as_ref();
    ui_log(
        LogCategory::Info,
        &fl!(
            "audio-capturing-from",
            "name" = get_device_name(device).expect("Could not get default audio device name")
        ),
    );
    ui_log(
        LogCategory::Info,
        &fl!("audio-default-config", "cfg" = format!("{audio_cfg:?}")),
    );
    let channels = audio_cfg.channels();
    if channels != 2 {
        // The streaming pipeline is stereo-only, so non-stereo input is downmixed here.
        ui_log(
            LogCategory::Info,
            &fl!("audio-downmix", "channels" = channels.to_string()),
        );
    }
    let mut stream_cfg = audio_cfg.config();
    stream_cfg.buffer_size = capture_buffer_size(
        capture_buffer_ms,
        audio_cfg.buffer_size(),
        audio_cfg.sample_rate(),
    );
    if let BufferSize::Fixed(frames) = stream_cfg.buffer_size {
        ui_log(
            LogCategory::Info,
            &fl!(
                "audio-capture-buffer",
                "ms" = capture_buffer_ms,
                "frames" = frames
            ),
        );
    }
    let sample_format = audio_cfg.sample_format();
    let (fmt, mut result) = build_capture_stream(
        device,
        stream_cfg,
        sample_format,
        channels,
        capture_sender.clone(),
    )?;
    if let Err(e) = &result
        && stream_cfg.buffer_size != BufferSize::Default
    {
        ui_log(
            LogCategory::Warning,
            &fl!("audio-capture-buffer-fallback", "error" = e.to_string()),
        );
        stream_cfg.buffer_size = BufferSize::Default;
        (_, result) =
            build_capture_stream(device, stream_cfg, sample_format, channels, capture_sender)?;
    }
    log_stream_result(result, fmt)
}

/// Builds the input stream for `sample_format`, returning the format label for logging
/// together with the build result, or `None` for sample formats swyh-rs can't capture.
fn build_capture_stream(
    device: &cpal::Device,
    stream_cfg: cpal::StreamConfig,
    sample_format: SampleFormat,
    channels: u16,
    capture_sender: Sender<AudioSamples>,
) -> Option<(&'static str, Result<cpal::Stream, Error>)> {
    let f32_samples: Vec<f32> = Vec::with_capacity(16384);
    let mut stereo_samples: Vec<f32> = Vec::with_capacity(16384);
    let built = match sample_format {
        SampleFormat::F32 => (
            "F32",
            device.build_input_stream(
                stream_cfg,
                move |data, info: &InputCallbackInfo| {
                    wave_reader_f32(data, channels, &mut stereo_samples, &capture_sender, info)
                },
                capture_err_fn,
                None,
            ),
        ),
        SampleFormat::I16 => (
            "I16",
            build_typed_input_stream::<i16>(
                device,
                stream_cfg,
                channels,
                f32_samples,
                stereo_samples,
                capture_sender,
            ),
        ),
        SampleFormat::U16 => (
            "U16",
            build_typed_input_stream::<u16>(
                device,
                stream_cfg,
                channels,
                f32_samples,
                stereo_samples,
                capture_sender,
            ),
        ),
        SampleFormat::I24 => (
            "I24",
            build_typed_input_stream::<cpal::I24>(
                device,
                stream_cfg,
                channels,
                f32_samples,
                stereo_samples,
                capture_sender,
            ),
        ),
        SampleFormat::U24 => (
            "U24",
            build_typed_input_stream::<cpal::U24>(
                device,
                stream_cfg,
                channels,
                f32_samples,
                stereo_samples,
                capture_sender,
            ),
        ),
        SampleFormat::I32 => (
            "I32",
            build_typed_input_stream::<i32>(
                device,
                stream_cfg,
                channels,
                f32_samples,
                stereo_samples,
                capture_sender,
            ),
        ),
        _ => return None,
    };
    Some(built)
}

/// Logs the outcome of a `build_input_stream` call under the given format label
/// and collapses it to the `Option<Stream>` the caller returns.
fn log_stream_result(result: Result<cpal::Stream, Error>, fmt: &str) -> Option<cpal::Stream> {
    match result {
        Ok(stream) => {
            ui_log(LogCategory::Info, &fl!("audio-capture-format", "fmt" = fmt));
            Some(stream)
        }
        Err(e) => {
            ui_log(
                LogCategory::Error,
                &fl!(
                    "err-capture-format-stream",
                    "fmt" = fmt,
                    "error" = e.to_string()
                ),
            );
            None
        }
    }
}

/// Builds an input stream for any sample format handled by the generic [`wave_reader`]
/// (i.e. every format except the specially-optimized F32 path).
fn build_typed_input_stream<T>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    channels: u16,
    mut f32_samples: Vec<f32>,
    mut stereo_samples: Vec<f32>,
    capture_sender: Sender<AudioSamples>,
) -> Result<cpal::Stream, Error>
where
    T: SizedSample + ToSample<f32>,
{
    device.build_input_stream(
        config,
        move |data: &[T], info: &InputCallbackInfo| {
            wave_reader::<T>(
                data,
                channels,
                &mut f32_samples,
                &mut stereo_samples,
                &capture_sender,
                info,
            )
        },
        capture_err_fn,
        None,
    )
}

/// `capture_err_fn` - called when it's impossible to start/continue streaming
fn capture_err_fn(err: cpal::Error) {
    if err.kind() == ErrorKind::Xrun {
        warn!("Audio capture error: {err}");
    } else {
        ui_log(
            LogCategory::Error,
            &fl!("err-capture-stream", "error" = err.to_string()),
        );
    }
    if err.kind() == cpal::ErrorKind::DeviceNotAvailable {
        get_msgchannel()
            .0
            .send(MessageType::CaptureAborted)
            .expect("Message Channel disconnected.");
    }
}

/// helper functions for generic and specialized wave reader
fn capture_started() {
    ui_log(LogCategory::Info, &fl!("audio-capture-receiving"));
    if get_config().monitor_rms {
        RUN_RMS_MONITOR.store(true, Ordering::Relaxed);
    }
}

/// Runs on a dedicated thread: receives capture buffers sent by [`distribute_samples`]
/// from the CPAL callback and fans them out to all connected clients, and to the RMS
/// monitor thread if it's enabled.
pub fn run_sample_distributor(
    capture_receiver: &Receiver<AudioSamples>,
    rms_sender: &Sender<AudioSamples>,
) {
    while let Ok(shared_samples) = capture_receiver.recv() {
        get_clients_fast()
            .iter()
            .for_each(|(_, client)| client.write(Arc::clone(&shared_samples)));
        if RUN_RMS_MONITOR.load(Ordering::Relaxed) {
            let _ = rms_sender.send(shared_samples);
        }
    }
}

/// Hand the captured f32 audio samples chunk off to the sample distributor thread
/// (see [`run_sample_distributor`]), which fans it out to all HTTP client threads
/// and the RMS monitor thread. Keeps that O(clients) work off this real-time
/// CPAL callback thread.
fn distribute_samples(f32_samples: &[f32], capture_sender: &Sender<AudioSamples>) {
    let shared_samples = AudioSamples::from(f32_samples);
    // don't blow up memory if the distributor thread stalls for some reason
    if capture_sender.len() < 10_000 {
        let _ = capture_sender.send(shared_samples);
    } else {
        #[cfg(debug_assertions)]
        debug!("Distributor channel overflow, dropping CPAL audio chunk!");
    }
}

static ONFIRSTCALL: Once = Once::new();

/// `wave_reader` - the generic captured audio input stream reader.
/// Calls `distribute_samples` to feed all the threads needing them.
/// Non-stereo input is downmixed via [`downmix_to_stereo`] before distribution.
fn wave_reader<T>(
    samples: &[T],
    channels: u16,
    f32_samples: &mut Vec<f32>,
    stereo_samples: &mut Vec<f32>,
    capture_sender: &Sender<AudioSamples>,
    _info: &InputCallbackInfo,
) where
    T: Sample + ToSample<f32>,
{
    ONFIRSTCALL.call_once(capture_started);
    f32_samples.clear();
    f32_samples.extend(samples.iter().map(|x: &T| T::to_sample::<f32>(*x)));
    if channels == 2 {
        distribute_samples(f32_samples, capture_sender);
    } else {
        downmix_to_stereo(f32_samples, channels, stereo_samples);
        distribute_samples(stereo_samples, capture_sender);
    }
}

/// Specialized version of the generic `wave_reader` above for the "default" f32 case with Alsa/WasApi/PipeWire/Pulse.
/// It bypasses the samples conversion iterator.
fn wave_reader_f32(
    samples: &[f32],
    channels: u16,
    stereo_samples: &mut Vec<f32>,
    capture_sender: &Sender<AudioSamples>,
    _info: &InputCallbackInfo,
) {
    ONFIRSTCALL.call_once(capture_started);
    if channels == 2 {
        distribute_samples(samples, capture_sender);
    } else {
        downmix_to_stereo(samples, channels, stereo_samples);
        distribute_samples(stereo_samples, capture_sender);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RANGE: SupportedBufferSize = SupportedBufferSize::Range { min: 64, max: 4096 };

    #[test]
    fn zero_ms_keeps_backend_default() {
        assert_eq!(capture_buffer_size(0, &RANGE, 48000), BufferSize::Default);
        assert_eq!(
            capture_buffer_size(0, &SupportedBufferSize::Unknown, 48000),
            BufferSize::Default
        );
    }

    #[test]
    fn ms_converted_to_frames_per_sample_rate() {
        assert_eq!(
            capture_buffer_size(20, &RANGE, 48000),
            BufferSize::Fixed(960)
        );
        assert_eq!(
            capture_buffer_size(20, &RANGE, 44100),
            BufferSize::Fixed(882)
        );
        assert_eq!(
            capture_buffer_size(40, &RANGE, 48000),
            BufferSize::Fixed(1920)
        );
        assert_eq!(
            capture_buffer_size(40, &RANGE, 96000),
            BufferSize::Fixed(3840)
        );
    }

    #[test]
    fn clamped_to_device_range() {
        // 40 ms at 192 kHz = 7680 frames > max
        assert_eq!(
            capture_buffer_size(40, &RANGE, 192000),
            BufferSize::Fixed(4096)
        );
        let big_min = SupportedBufferSize::Range {
            min: 2048,
            max: 8192,
        };
        assert_eq!(
            capture_buffer_size(20, &big_min, 48000),
            BufferSize::Fixed(2048)
        );
    }

    #[test]
    fn unknown_or_inverted_range_uses_unclamped_frames() {
        assert_eq!(
            capture_buffer_size(20, &SupportedBufferSize::Unknown, 48000),
            BufferSize::Fixed(960)
        );
        let inverted = SupportedBufferSize::Range { min: 4096, max: 64 };
        assert_eq!(
            capture_buffer_size(20, &inverted, 48000),
            BufferSize::Fixed(960)
        );
    }

    #[test]
    fn huge_values_saturate_instead_of_overflowing() {
        assert_eq!(
            capture_buffer_size(u32::MAX, &SupportedBufferSize::Unknown, 384000),
            BufferSize::Fixed(u32::MAX / 1000)
        );
    }
}
