//! Background helper threads for the GUI build.
//!
//! [`run_ssdp_updater`] periodically discovers DLNA/OpenHome renderers via SSDP.
//! [`run_rms_monitor`] computes per-channel RMS values using SSE SIMD and updates
//! the GUI level meter (dBFS + peak hold) at 10 Hz.

#![cfg(feature = "gui")]
use std::{sync::atomic::Ordering, thread, time::Duration};

use crossbeam_channel::{Receiver, RecvTimeoutError, Sender};
use ecow::EcoString;
use fltk::app;
use hashbrown::HashMap;
use log::info;
use wide::f32x4;

use crate::{
    audio::rwstream::AudioSamples,
    enums::messages::MessageType,
    globals::statics::{ONE_MINUTE, RUN_RMS_MONITOR},
    rendercontrol::{Renderer, WavData, discover, new_agent},
    ui::level_meter::{LevelMeter, PeakHold, rms_to_dbfs},
};

/// run the `ssdp_updater` - thread that periodically runs ssdp discovery
/// and detects new renderers
/// send any new renderers to the main thread on the Crossbeam ssdp channel
/// `kick_rx` can be used to trigger an immediate discovery instead of waiting for the interval
pub fn run_ssdp_updater(
    ssdp_tx: &Sender<MessageType>,
    ssdp_interval_mins: f64,
    kick_rx: Receiver<()>,
) {
    let agent = new_agent();
    // the hashmap used to detect new renderers
    let mut rmap: HashMap<EcoString, Renderer> = HashMap::new();
    let mut first_discovery = true;
    loop {
        let renderers = discover(&agent, &rmap).unwrap_or_default();
        for r in &renderers {
            rmap.entry(r.location.clone()).or_insert_with(|| {
                info!(
                    "Found new renderer {} {}  at {}",
                    r.controller.dev_name, r.dev_model, r.controller.remote_addr
                );
                ssdp_tx
                    .send(MessageType::SsdpMessage(Box::new(r.clone())))
                    .expect("Message Channel disconnected.");
                app::awake();
                r.clone()
            });
        }
        // the first ssdp discovery sometimes fails on Linux, so run it twice in a row
        if !first_discovery {
            // wait for the interval OR wake early if a kick is received
            let _ = kick_rx.recv_timeout(Duration::from_millis(
                (ssdp_interval_mins * ONE_MINUTE) as u64,
            ));
        } else {
            thread::sleep(Duration::from_millis(100_u64));
            first_discovery = false;
        }
    }
}

/// compute the left and right channel RMS value for every 100 ms period
/// and show the values in the UI
/// sums left and right channel samples, 4 samples at a time (SSE SIMD)
/// the wave_reader makes sure that we always have stereo (2 channels)
pub fn run_rms_monitor(wd: WavData, rms_receiver: &Receiver<AudioSamples>, mut meter: LevelMeter) {
    // compute # of samples needed to get a 10 Hz refresh rate
    let samples_per_update = ((wd.sample_rate * u32::from(wd.channels)) / 10) as usize;
    let mut total_samples = 0usize;
    let mut ch_sum = f32x4::splat(0f32);
    let mut channel_drained = false;
    let mut peaks = [PeakHold::default(); 2];
    loop {
        // avoid the Crossbeam spin loops in Backoff
        if !RUN_RMS_MONITOR.load(Ordering::Relaxed) {
            if !channel_drained {
                // drain the channel and reset RMS values
                while rms_receiver.try_recv().is_ok() {}
                channel_drained = true;
                ch_sum = f32x4::splat(0f32);
                total_samples = 0;
                peaks.iter_mut().for_each(PeakHold::reset);
            }
            thread::sleep(Duration::from_millis(250));
            continue;
        }
        channel_drained = false;
        match rms_receiver.recv_timeout(Duration::from_millis(500)) {
            // update RMS value with new samples
            Ok(samples) => {
                // chunk samples and multiply-accumulate with SIMD f32x4
                total_samples += samples.len();
                let (chunks, remainder) = samples.as_chunks::<4>();
                ch_sum = chunks.iter().fold(ch_sum, |acc, x| {
                    let f4 = f32x4::from_array(*x);
                    f4.mul_add(f4, acc)
                });
                debug_assert!(remainder.is_empty() || remainder.len() == 2);
                if remainder.len() == 2 {
                    let f4 = f32x4::from([remainder[0], remainder[1], 0.0, 0.0]);
                    ch_sum = f4.mul_add(f4, ch_sum);
                }
            }
            // no samples: clear the meter and reset accumulators
            Err(RecvTimeoutError::Timeout) => {
                ch_sum = f32x4::splat(0f32);
                total_samples = 0;
                peaks.iter_mut().for_each(PeakHold::reset);
                if meter.is_active() {
                    meter.reset();
                    app::awake();
                }
            }
            // channel gone: exit
            Err(RecvTimeoutError::Disconnected) => {
                break;
            }
        }
        // compute and show current RMS values if enough samples collected
        if total_samples >= samples_per_update {
            let rms = ch_sum.to_array();
            let samples_per_channel = (total_samples / wd.channels as usize) as f32;
            // compute rms in dBFS (full scale = 1.0)
            let rms_db = [
                rms_to_dbfs(((rms[0] + rms[2]) / samples_per_channel).sqrt()),
                rms_to_dbfs(((rms[1] + rms[3]) / samples_per_channel).sqrt()),
            ];
            let peak_db = [peaks[0].update(rms_db[0]), peaks[1].update(rms_db[1])];
            ch_sum = f32x4::splat(0f32);
            total_samples = 0;
            meter.set_levels(rms_db, peak_db);
            app::awake();
        }
    }
}
