//! `swyh-rs` — GUI entry point.
//!
//! A Rust clone of SWYH (<https://www.streamwhatyouhear.com>): captures the default
//! audio output device and streams it in LPCM, WAV, RF64, or FLAC format to DLNA/OpenHome/SqueezeLite
//! renderers discovered via SSDP/SlimProto.  Tested on Windows 10/11 and Ubuntu/Debian with Volumio, MoOde,
//! Harman-Kardon AVR, Sonos etc... renderers.

#![cfg(feature = "gui")]
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")] // to suppress console with debug output for release builds
use mimalloc::MiMalloc;
use swyh_rs::{
    audio::{
        audiodevices::{
            Device, capture_output_audio, get_default_audio_output_device,
            get_output_audio_devices, run_sample_distributor,
        },
        inject_silence::run_silence_injector,
        rwstream::AudioSamples,
    },
    enums::{messages::MessageType, streaming::StreamingState},
    fl,
    globals::{
        RendererKind,
        statics::{
            APP_DATE, APP_VERSION, SERVER_PORT, THREAD_STACK, get_clients, get_config_mut,
            get_msgchannel, get_renderers, get_renderers_mut, stop_clients_by_ip,
            update_config_with,
        },
    },
    rendercontrol::{
        StreamEndedAction, StreamInfo, WavData, after_stream_end, find_matching_upnp_renderer,
    },
    server::streaming_server::{StreamerFeedBack, bind_server, run_server},
    ui::{level_meter::LevelMeter, mainform::MainForm},
    utils::{
        configuration::Configuration,
        extra_threads::{run_rms_monitor, run_ssdp_updater},
        i18n,
        local_ip_address::{get_interfaces, get_local_addr},
        priority::raise_priority,
        ui_logger::*,
    },
};

#[global_allocator]
static GLOBAL: MiMalloc = MiMalloc;

use cpal::{SampleFormat, SupportedBufferSize, SupportedStreamConfig, traits::StreamTrait};
use crossbeam_channel::{Receiver, Sender, unbounded};
use fltk::{app, prelude::ButtonExt};
use log::{LevelFilter, debug, info};
#[cfg(any(debug_assertions, target_os = "linux"))]
use simplelog::{ColorChoice, CombinedLogger, ConfigBuilder, TermLogger, WriteLogger};
#[cfg(not(any(debug_assertions, target_os = "linux")))]
use simplelog::{CombinedLogger, ConfigBuilder, WriteLogger};
use std::{
    cell::Cell,
    fs::File,
    net::{IpAddr, Ipv4Addr},
    path::Path,
    rc::Rc,
    sync::atomic::Ordering,
    thread::{self},
    time::Duration,
};

pub const APP_NAME: &str = "SWYH-RS";

/// swyh-rs
///
/// - set up the fltk GUI
/// - setup and start audio capture
/// - start the streaming webserver
/// - start ssdp discovery of media renderers thread
/// - run the GUI, and show any renderers found in the GUI as buttons (to start/stop playing)
fn main() {
    // first initialize cpal audio to prevent COM reinitialize panic on Windows
    let ad = get_default_audio_output_device();
    // initialize config
    let config = {
        let mut conf = get_config_mut();
        if conf.sound_source.is_none()
            && let Some(ref dev) = ad
        {
            conf.sound_source = Some(dev.name().into());
            // logging is not set up yet
            if let Err(e) = conf.update_config() {
                eprintln!("Failed to save config: {e:#}");
            }
        }
        conf.clone()
    };
    // initialize i18n before any user-facing string is produced
    i18n::init(&config.language.clone().unwrap_or("en-US".to_string()));
    // if set: an app restart is required to apply the changes
    let config_changed: Rc<Cell<bool>> = Rc::new(Cell::new(false));

    setup_logging(&config);

    info!(
        "{} V {}(build: {}) - Running on {}, {}, {} - Logging started.",
        APP_NAME,
        APP_VERSION,
        APP_DATE.unwrap_or("beta"),
        std::env::consts::ARCH,
        std::env::consts::FAMILY,
        std::env::consts::OS
    );
    #[cfg(debug_assertions)]
    ui_log(LogCategory::Warning, &fl!("debug-build-warning"));

    if let Some(config_id) = &config.config_id
        && !config_id.is_empty()
    {
        ui_log(
            LogCategory::Info,
            &fl!("status-loaded-config", "id" = config_id),
        );
    }
    ui_log(LogCategory::Info, &format!("{config:?}"));
    info!("Config: {config:?}");

    let (mut audio_output_device, source_names) = select_audio_source(&config, ad);
    // without an audio device (e.g. a CI runner without ALSA) the GUI still
    // starts, only audio capture is skipped
    if audio_output_device.is_none() {
        ui_log(LogCategory::Error, &fl!("err-no-audio-device"));
    }
    let networks = get_interfaces();
    let local_addr = resolve_local_addr(&config, &networks);
    let (audio_cfg, wd) = build_wav_data(audio_output_device.as_ref(), &config);
    let capture_buffer_ms = config.capture_buffer_msec.unwrap_or(0);

    // we now have enough information to create the GUI with meaningful data
    let (ssdp_kick_tx, ssdp_kick_rx) = crossbeam_channel::unbounded::<()>();
    let mut mf = MainForm::create(
        &config,
        &config_changed,
        &source_names,
        &networks,
        local_addr,
        &wd,
        ssdp_kick_tx,
    );

    // raise process priority a bit to prevent audio stuttering under cpu load
    raise_priority();

    // the rms monitor channel
    let rms_channel = unbounded();

    // the capture -> distributor channel: decouples the CPAL callback from the
    // O(clients) fan-out and RMS dispatch (see run_sample_distributor)
    let capture_channel = unbounded();
    spawn_sample_distributor(capture_channel.clone().1, rms_channel.clone().0);

    // capture system audio
    debug!("Try capturing system audio");
    let mut stream: Option<cpal::Stream> = None;
    if let Some(ref dev) = audio_output_device {
        let capture_chan1 = capture_channel.clone();
        match capture_output_audio(dev, &audio_cfg, capture_buffer_ms, capture_chan1.0) {
            Some(s) => {
                stream = Some(s);
            }
            _ => {
                ui_log(LogCategory::Error, &fl!("err-capture-audio"));
            }
        }
    }
    if let Some(ref s) = stream {
        play_capture_stream(s);
    }

    // If silence injector is on, create a silence injector stream and keep it alive
    let _silence_stream = {
        if let Some(true) = config.inject_silence
            && let Some(ref dev) = audio_output_device
        {
            if let Some(stream) = run_silence_injector(dev) {
                ui_log(LogCategory::Info, &fl!("status-injecting-silence"));
                Some(stream)
            } else {
                ui_log(LogCategory::Error, &fl!("err-inject-silence"));
                None
            }
        } else {
            None
        }
    };

    // get the message channel
    let msg_tx = get_msgchannel().0.clone();
    let msg_rx = get_msgchannel().1.clone();

    // start the SSDP discovery update thread
    if config.ssdp_interval_mins > 0.0 {
        ui_log(LogCategory::Info, &fl!("status-starting-ssdp"));
        spawn_ssdp_updater(msg_tx.clone(), config.ssdp_interval_mins, ssdp_kick_rx);
    } else {
        ui_log(LogCategory::Info, &fl!("status-ssdp-interval-zero"));
    }

    // start the SlimProto (squeezelite) discovery responder and TCP control listener
    if config.enable_slimproto {
        ui_log(LogCategory::Info, &fl!("status-starting-slimproto"));
        spawn_slim_discovery();
        spawn_slim_server(local_addr);
    } else {
        ui_log(LogCategory::Info, &fl!("status-slimproto-disabled"));
    }

    // start the RMS monitor thread
    spawn_rms_monitor(wd, rms_channel.clone().1, mf.rms_meter.clone());

    // start the streaming webserver
    spawn_webserver(
        local_addr,
        config.server_port.unwrap_or(SERVER_PORT),
        wd,
        msg_tx.clone(),
    );

    // run the GUI event loop; app::awake() is used by threads to trigger UI updates
    while app::wait() {
        if app::should_program_quit() {
            break;
        }
        // test for a configuration change that needs an app restart to take effect
        if config_changed.get() {
            mf.show_restart_button();
        }
        // handle the messages from other threads
        while let Ok(msg) = msg_rx.try_recv() {
            match msg {
                // check if the streaming webserver has closed a connection not caused by
                // pushing a renderer button; turn the button off or auto-resume as needed
                MessageType::PlayerMessage(streamer_feedback) => {
                    handle_player_message(
                        streamer_feedback,
                        mf.auto_resume.is_set(),
                        wd,
                        &local_addr,
                    );
                }
                // add a new button for each renderer discovered by SSDP
                MessageType::SsdpMessage(mut newr) => {
                    debug!(
                        "Renderer {} Volume: {}",
                        newr.controller.dev_name, newr.volume
                    );
                    mf.add_renderer_button(&mut newr);
                }
                // add a new button for each SlimProto (squeezelite) client that connects
                MessageType::SlimHelo(mut newr) => {
                    debug!(
                        "SlimProto client {} mac={:02x?}",
                        newr.remote_addr, newr.mac
                    );
                    mf.add_slim_renderer_button(&mut newr);
                }
                // a SlimProto client's TCP connection dropped; there's no
                // control socket left to send a strm stop over, but the
                // client's separate HTTP data connection (if any) may well
                // still be open on our side, so force-drop it same as a
                // normal strm stop would (see SlimRenderer::send_strm_stop)
                MessageType::SlimDisconnected {
                    remote_addr,
                    peer_port,
                } => {
                    ui_log(
                        LogCategory::Info,
                        &format!("SlimProto client {remote_addr} disconnected"),
                    );
                    stop_clients_by_ip(&remote_addr, true);
                    // guard against a reconnect having already refreshed
                    // this renderer's peer_port before this (necessarily
                    // racy) message got processed — a stale notification
                    // for the old, now-superseded connection must not clear
                    // state that belongs to the new one
                    let button = get_renderers_mut()
                        .iter_mut()
                        .filter_map(RendererKind::as_slim_mut)
                        .find(|r| r.remote_addr == remote_addr && r.peer_port == peer_port)
                        .and_then(|r| {
                            r.playing = false;
                            r.rend_ui.button.clone()
                        });
                    if let Some(mut button) = button {
                        button.set(false);
                    }
                }
                // show a log message in the textbox
                MessageType::LogMessage(msg) => {
                    mf.add_log_msg(&msg);
                }
                // a backgrounded renderer.spawn_play() attempt finished; roll
                // back the optimistic "playing" state and button on failure
                MessageType::PlayResult(outcome) => {
                    if let Err(e) = outcome.result {
                        ui_log(
                            LogCategory::Error,
                            &format!("Failed to start playing on {}: {e}", outcome.remote_addr),
                        );
                        // a slow renderer may already be streaming when the request times out
                        switch_off_unless_streaming(&outcome.remote_addr);
                    }
                }
                // auto-resume found that the renderer is paused, one click on
                // its button starts it again
                MessageType::ResumeSkipped(remote_addr) => {
                    switch_off_unless_streaming(&remote_addr);
                }
                // Audio device disappeared; retry up to 5 times
                // cause may be an RDP connection, or a Bluetooth disconnect or whatever
                // by name because the device index may have changed after re-enumeration.
                MessageType::CaptureAborted => {
                    let mut capture_retry_count = 0i32;
                    stream = None;
                    let Some(config_name) = config.sound_source.as_deref() else {
                        continue;
                    };
                    while capture_retry_count < 5 {
                        thread::sleep(Duration::from_millis(250));
                        capture_retry_count += 1;
                        debug!("Retrying capturing audio #{capture_retry_count}");
                        let audio_devices = get_output_audio_devices();
                        // ignore sound index as it may have changed, so duplicate names won't probably work
                        let mut found_audio_device = false;
                        for adev in audio_devices.into_iter() {
                            if adev.name() == config_name {
                                info!("Audio capture: reselecting audio source: {}", adev.name());
                                audio_output_device = Some(adev);
                                found_audio_device = true;
                                break;
                            }
                        }
                        if found_audio_device && let Some(ref dev) = audio_output_device {
                            let capture_chan3 = capture_channel.clone();
                            if let Some(s) = capture_output_audio(
                                dev,
                                &audio_cfg,
                                capture_buffer_ms,
                                capture_chan3.0,
                            ) {
                                stream = Some(s);
                                info!("Audio capture resumed.");
                                break;
                            }
                        }
                    }
                    if let Some(ref s) = stream {
                        play_capture_stream(s);
                    } else {
                        ui_log(
                            LogCategory::Error,
                            &format!(
                                "Audio capture could not be resumed after {capture_retry_count} attempts."
                            ),
                        );
                    }
                }
            }
        }
    } // while app::wait()

    shutdown_and_exit();
}

/// start the capture stream, a failure is only logged
fn play_capture_stream(stream: &cpal::Stream) {
    if let Err(e) = stream.play() {
        ui_log(
            LogCategory::Error,
            &format!("{} ({e})", fl!("err-play-stream")),
        );
    }
}

/// configure simplelog to write to file (and terminal in debug/Linux builds)
fn setup_logging(config: &Configuration) {
    let config_id = config.config_id.clone().unwrap_or_default();
    let logfilename = "log{}.txt".replace("{}", &config_id);
    let logfile = Path::new(&config.log_dir()).join(logfilename);
    let loglevel = if cfg!(debug_assertions) {
        LevelFilter::Debug
    } else {
        config.log_level
    };
    let mut log_config_builder = ConfigBuilder::new();
    log_config_builder.set_time_format_rfc2822();
    let _ = log_config_builder.set_time_offset_to_local(); // silently fall back to UTC on error
    let log_config = log_config_builder.build();
    // disable TermLogger on subsystem Windows because it panics with Rust edition 2021
    #[cfg(any(debug_assertions, target_os = "linux"))]
    let _ = CombinedLogger::init(vec![
        TermLogger::new(
            loglevel,
            log_config.clone(),
            simplelog::TerminalMode::Stderr,
            ColorChoice::Auto,
        ),
        WriteLogger::new(
            loglevel,
            log_config.clone(),
            File::create(&logfile).unwrap_or_else(|e| {
                eprintln!("Failed to create log file {}: {e}", logfile.display());
                std::process::exit(1);
            }),
        ),
    ]);
    #[cfg(not(any(debug_assertions, target_os = "linux")))]
    let _ = CombinedLogger::init(vec![WriteLogger::new(
        loglevel,
        log_config.clone(),
        File::create(&logfile).unwrap_or_else(|e| {
            eprintln!("Failed to create log file {}: {e}", logfile.display());
            std::process::exit(1);
        }),
    )]);
}

/// select the audio output device named in `config`, falling back to `default_device`;
/// also returns the names of all available output devices for the GUI selector.
/// Returns `None` as device if no audio device is available at all.
fn select_audio_source(
    config: &Configuration,
    default_device: Option<Device>,
) -> (Option<Device>, Vec<String>) {
    let audio_devices = get_output_audio_devices();
    let source_names: Vec<String> = audio_devices
        .iter()
        .map(|adev| adev.name().to_string())
        .collect();
    let selected = match select_source_index(
        &source_names,
        config.sound_source.as_deref(),
        config.sound_source_index,
    ) {
        Some(index) => {
            info!("Selected audio source: {}[#{index}]", source_names[index]);
            audio_devices.into_iter().nth(index)
        }
        None => default_device,
    };
    (selected, source_names)
}

/// find the index of the configured audio source in `names`.
/// If `config_index` is set both index and name must match
/// (the index is needed for duplicate audio device names in Windows),
/// otherwise the last device with a matching name wins.
fn select_source_index(
    names: &[String],
    config_name: Option<&str>,
    config_index: Option<i32>,
) -> Option<usize> {
    let config_name = config_name?;
    names.iter().enumerate().rev().find_map(|(index, name)| {
        let index_ok = config_index.is_none_or(|ci| ci == index as i32);
        (index_ok && name == config_name).then_some(index)
    })
}

/// how the local IP address to bind to was obtained
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AddrSource {
    /// `last_network` from the config, still present on this machine
    Configured,
    /// the address of the interface that routes to the internet
    Detected,
    /// no internet route: the first non-loopback IPv4 interface
    Fallback,
    /// no usable interface at all (e.g. a sandboxed CI runner): 127.0.0.1
    Loopback,
}

/// resolve the local IP address to bind to;
/// only a detected address is persisted to config, so that a fallback
/// (and certainly the loopback address) is not kept once a network is available again
fn resolve_local_addr(config: &Configuration, networks: &[String]) -> IpAddr {
    let (addr, source) =
        choose_local_addr(config.last_network.as_deref(), networks, get_local_addr);
    match source {
        AddrSource::Configured => {}
        AddrSource::Detected => {
            update_config_with(|c| c.last_network = Some(addr.to_string()));
        }
        AddrSource::Fallback => ui_log(
            LogCategory::Warning,
            &fl!("warn-local-address-fallback", "addr" = addr.to_string()),
        ),
        AddrSource::Loopback => ui_log(
            LogCategory::Error,
            &fl!("err-local-address-loopback", "addr" = addr.to_string()),
        ),
    }
    addr
}

/// choose the local IP address to bind to, in order of preference:
/// the configured `last_network` if still present in `networks`, the address
/// returned by `detect`, the first non-loopback IPv4 address in `networks`,
/// and finally 127.0.0.1
fn choose_local_addr(
    last_network: Option<&str>,
    networks: &[String],
    detect: impl FnOnce() -> Option<IpAddr>,
) -> (IpAddr, AddrSource) {
    if let Some(net) = last_network
        && networks.iter().any(|n| n == net)
        && let Ok(addr) = net.parse()
    {
        return (addr, AddrSource::Configured);
    }
    if let Some(addr) = detect() {
        return (addr, AddrSource::Detected);
    }
    if let Some(addr) = networks
        .iter()
        .filter_map(|n| n.parse::<IpAddr>().ok())
        .find(|a| a.is_ipv4() && !a.is_loopback())
    {
        return (addr, AddrSource::Fallback);
    }
    (IpAddr::V4(Ipv4Addr::LOCALHOST), AddrSource::Loopback)
}

/// fallback sample rate when no audio device is available
const FALLBACK_SAMPLE_RATE: u32 = 48000;

/// determine the stream config and build the `WavData` descriptor;
/// without an audio device a stereo F32 fallback config is used
fn build_wav_data(
    device: Option<&Device>,
    config: &Configuration,
) -> (SupportedStreamConfig, WavData) {
    let audio_cfg = match (device, config.sample_rate) {
        (Some(device), Some(rate)) => device
            .find_config(rate, SampleFormat::F32, 2)
            .unwrap_or_else(|| *device.default_config()),
        (Some(device), None) => *device.default_config(),
        (None, rate) => SupportedStreamConfig::new(
            2,
            rate.unwrap_or(FALLBACK_SAMPLE_RATE),
            SupportedBufferSize::Unknown,
            SampleFormat::F32,
        ),
    };
    let default_rate = device.map_or(audio_cfg.sample_rate(), |d| {
        d.default_config().sample_rate()
    });
    let wd = WavData {
        sample_format: audio_cfg.sample_format(),
        sample_rate: audio_cfg.sample_rate(),
        // post-downmix the stream is always 2-channel
        channels: 2,
        default_sample_rate: default_rate,
    };
    debug!("wavdata: {:?}", wd);
    (audio_cfg, wd)
}

/// spawn the SSDP discovery thread
fn spawn_ssdp_updater(ssdp_tx: Sender<MessageType>, ssdp_int: f64, ssdp_kick_rx: Receiver<()>) {
    let jh = thread::Builder::new()
        .name("ssdp_updater".into())
        .stack_size(THREAD_STACK)
        .spawn(move || run_ssdp_updater(&ssdp_tx, ssdp_int, ssdp_kick_rx));
    if let Err(e) = jh {
        ui_log(
            LogCategory::Error,
            &fl!("err-ssdp-spawn", "error" = format!("{e:?}")),
        );
    }
}

/// spawn the SlimProto (squeezelite) UDP discovery responder thread
fn spawn_slim_discovery() {
    let jh = thread::Builder::new()
        .name("slim_discovery".into())
        .stack_size(THREAD_STACK)
        .spawn(|| {
            if let Err(e) =
                swyh_rs::slimproto::discovery::run_discovery(swyh_rs::slimproto::SLIM_PORT)
            {
                log::error!("SlimProto discovery thread failed to start: {e:#}");
            }
        });
    if let Err(e) = jh {
        log::error!("Unable to spawn SlimProto discovery thread: {e:?}");
    }
}

/// spawn the SlimProto (squeezelite) TCP control connection accept-loop thread
fn spawn_slim_server(local_addr: IpAddr) {
    let jh = thread::Builder::new()
        .name("slim_server".into())
        .stack_size(THREAD_STACK)
        .spawn(move || {
            if let Err(e) =
                swyh_rs::slimproto::server::run_server(local_addr, swyh_rs::slimproto::SLIM_PORT)
            {
                log::error!("SlimProto TCP server thread failed to start: {e:#}");
            }
        });
    if let Err(e) = jh {
        log::error!("Unable to spawn SlimProto TCP server thread: {e:?}");
    }
}

/// spawn the sample distributor thread: fans captured audio buffers out to all
/// connected clients and the RMS monitor thread, off the real-time CPAL callback thread
fn spawn_sample_distributor(capture_rx: Receiver<AudioSamples>, rms_tx: Sender<AudioSamples>) {
    let jh = thread::Builder::new()
        .name("sample_distributor".into())
        .stack_size(THREAD_STACK)
        .spawn(move || run_sample_distributor(&capture_rx, &rms_tx));
    if let Err(e) = jh {
        log::error!("Unable to spawn sample distributor thread: {e:?}");
    }
}

/// spawn the RMS level-meter monitor thread
fn spawn_rms_monitor(wd: WavData, rms_rx: Receiver<AudioSamples>, meter: LevelMeter) {
    let jh = thread::Builder::new()
        .name("rms_monitor".into())
        .stack_size(THREAD_STACK)
        .spawn(move || run_rms_monitor(wd, &rms_rx, meter));
    if let Err(e) = jh {
        ui_log(
            LogCategory::Error,
            &fl!("err-rms-spawn", "error" = format!("{e:?}")),
        );
    }
}

/// start the HTTP streaming webserver;
/// a failure (e.g. port in use) is logged, so that the GUI stays available to fix it
fn spawn_webserver(
    local_addr: IpAddr,
    server_port: u16,
    wd: WavData,
    feedback_tx: Sender<MessageType>,
) {
    let server = match bind_server(local_addr, server_port) {
        Ok(server) => server,
        Err(e) => {
            ui_log(
                LogCategory::Error,
                &fl!("srv-start-error", "error" = format!("{e:#}")),
            );
            return;
        }
    };
    let jh = thread::Builder::new()
        .name("swyh_rs_webserver".into())
        .stack_size(THREAD_STACK)
        .spawn(move || run_server(server, wd, &feedback_tx));
    if let Err(e) = jh {
        ui_log(
            LogCategory::Error,
            &fl!("err-server-spawn", "error" = format!("{e:?}")),
        );
    }
}

/// is the UPnP renderer at `remote_ip` currently connected to the streaming server?
fn is_upnp_streaming(remote_ip: &str) -> bool {
    get_clients()
        .values()
        .any(|chanstrm| chanstrm.remote_ip == remote_ip && !chanstrm.is_slim)
}

/// clear the playing state and the button of the UPnP renderer at `remote_ip`,
/// unless it is connected to the streaming server
fn switch_off_unless_streaming(remote_ip: &str) {
    // check for ambiguous/absent UPnP match — see `find_matching_upnp_renderer`.
    if !is_upnp_streaming(remote_ip)
        && let Some(renderer) = find_matching_upnp_renderer(&get_renderers(), remote_ip)
    {
        renderer.playing.store(false, Ordering::Relaxed);
        if let Some(mut button) = renderer.rend_ui.button.clone() {
            button.set(false);
        }
    }
}

/// handle a `PlayerMessage` from the streaming server:
/// update the renderer button state and auto-resume if configured
fn handle_player_message(
    streamer_feedback: StreamerFeedBack,
    auto_resume: bool,
    wd: WavData,
    local_addr: &IpAddr,
) {
    // A device that exposes both a UPnP renderer and a SlimProto client at
    // the same IP (e.g. MoOde) can trigger this feedback via either path.
    if streamer_feedback.is_slim {
        return;
    }
    // check for ambiguous/absent UPnP match — see `find_matching_upnp_renderer`.
    let Some(renderer) =
        find_matching_upnp_renderer(&get_renderers(), &streamer_feedback.remote_ip)
    else {
        return;
    };
    let Some(mut button) = renderer.rend_ui.button.clone() else {
        return;
    };
    match streamer_feedback.streaming_state {
        StreamingState::Started => {
            renderer.playing.store(true, Ordering::Relaxed);
            button.set(true);
        }
        StreamingState::Ended => match after_stream_end(
            is_upnp_streaming(&streamer_feedback.remote_ip),
            auto_resume,
            button.is_set(),
        ) {
            StreamEndedAction::KeepPlaying => {
                button.set(true);
                renderer.playing.store(true, Ordering::Relaxed);
            }
            StreamEndedAction::Resume => {
                let streaminfo = StreamInfo::new(wd.sample_rate);
                renderer.spawn_resume(*local_addr, streaminfo);
                renderer.playing.store(true, Ordering::Relaxed);
            }
            StreamEndedAction::Stop => {
                renderer.playing.store(false, Ordering::Relaxed);
                button.set(false);
            }
        },
    }
}

/// stop all active renderers, persist the active-renderer list for auto-reconnect,
/// then wait for HTTP streaming connections to close before returning
fn shutdown_and_exit() {
    let mut active_players: Vec<String> = Vec::new();
    let renderers = get_renderers().clone();
    for renderer in renderers {
        match renderer {
            RendererKind::Upnp(mut renderer) => {
                if let Some(button) = renderer.rend_ui.button.as_ref()
                    && button.is_set()
                {
                    ui_log(
                        LogCategory::Info,
                        &fl!(
                            "status-shutting-down",
                            "name" = &renderer.controller.dev_name
                        ),
                    );
                    app::redraw();
                    active_players.push(renderer.controller.remote_addr.to_string());
                    renderer.stop_play();
                    app::redraw();
                }
            }
            RendererKind::Slim(renderer) => {
                if let Some(button) = renderer.rend_ui.button.as_ref()
                    && button.is_set()
                {
                    ui_log(
                        LogCategory::Info,
                        &format!("Shutting down SlimProto renderer {}", renderer.remote_addr),
                    );
                    app::redraw();
                    active_players.push(renderer.remote_addr.to_string());
                    if let Err(e) = renderer.send_strm_stop() {
                        ui_log(
                            LogCategory::Error,
                            &format!(
                                "SlimProto: failed to stop playback on {}: {e}",
                                renderer.remote_addr
                            ),
                        );
                    }
                    app::redraw();
                }
            }
        }
    }
    // remember active players in config for auto_reconnect
    update_config_with(|c| c.active_renderers = active_players);
    // wait for HTTP streaming connections to drain
    for _ in 0..50 {
        if get_clients().is_empty() {
            info!("No active HTTP streaming connections - exiting.");
            break;
        }
        thread::sleep(Duration::from_millis(100));
    }
    if !get_clients().is_empty() {
        info!("Time-out waiting for HTTP streaming shutdown - exiting.");
    }
    log::logger().flush();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| (*s).to_string()).collect()
    }

    #[test]
    fn no_devices_selects_nothing() {
        assert_eq!(select_source_index(&[], Some("a"), None), None);
        assert_eq!(select_source_index(&[], Some("a"), Some(0)), None);
    }

    #[test]
    fn no_configured_source_selects_nothing() {
        assert_eq!(select_source_index(&names(&["a", "b"]), None, None), None);
        assert_eq!(
            select_source_index(&names(&["a", "b"]), None, Some(1)),
            None
        );
    }

    #[test]
    fn name_only_selects_last_match() {
        let n = names(&["a", "b", "a"]);
        assert_eq!(select_source_index(&n, Some("b"), None), Some(1));
        assert_eq!(select_source_index(&n, Some("a"), None), Some(2));
        assert_eq!(select_source_index(&n, Some("c"), None), None);
    }

    #[test]
    fn index_and_name_must_both_match() {
        let n = names(&["a", "b", "a"]);
        assert_eq!(select_source_index(&n, Some("a"), Some(0)), Some(0));
        assert_eq!(select_source_index(&n, Some("a"), Some(2)), Some(2));
        // index points at a different name: no match, even though the name exists
        assert_eq!(select_source_index(&n, Some("a"), Some(1)), None);
        // index out of range
        assert_eq!(select_source_index(&n, Some("a"), Some(5)), None);
        assert_eq!(select_source_index(&n, Some("a"), Some(-1)), None);
    }

    fn ip(s: &str) -> IpAddr {
        s.parse().unwrap()
    }

    #[test]
    fn configured_address_present_is_used_without_detecting() {
        let n = names(&["127.0.0.1", "192.168.1.10", "10.0.0.5"]);
        let result =
            choose_local_addr(Some("10.0.0.5"), &n, || panic!("detect must not be called"));
        assert_eq!(result, (ip("10.0.0.5"), AddrSource::Configured));
    }

    #[test]
    fn configured_address_gone_falls_back_to_detect() {
        let n = names(&["127.0.0.1", "192.168.1.10"]);
        let result = choose_local_addr(Some("10.0.0.5"), &n, || Some(ip("192.168.1.10")));
        assert_eq!(result, (ip("192.168.1.10"), AddrSource::Detected));
    }

    #[test]
    fn unparsable_configured_address_falls_back_to_detect() {
        let n = names(&["garbage", "192.168.1.10"]);
        let result = choose_local_addr(Some("garbage"), &n, || Some(ip("192.168.1.10")));
        assert_eq!(result, (ip("192.168.1.10"), AddrSource::Detected));
    }

    #[test]
    fn no_configured_address_uses_detect() {
        let n = names(&["127.0.0.1", "192.168.1.10"]);
        let result = choose_local_addr(None, &n, || Some(ip("192.168.1.10")));
        assert_eq!(result, (ip("192.168.1.10"), AddrSource::Detected));
    }

    #[test]
    fn detect_fails_uses_first_non_loopback_ipv4() {
        let n = names(&["127.0.0.1", "192.168.1.10", "10.0.0.5"]);
        let result = choose_local_addr(None, &n, || None);
        assert_eq!(result, (ip("192.168.1.10"), AddrSource::Fallback));
    }

    #[test]
    fn only_loopback_uses_loopback() {
        let n = names(&["127.0.0.1"]);
        let result = choose_local_addr(Some("127.0.0.2"), &n, || None);
        assert_eq!(result, (ip("127.0.0.1"), AddrSource::Loopback));
    }

    #[test]
    fn no_interfaces_uses_loopback() {
        let result = choose_local_addr(None, &[], || None);
        assert_eq!(result, (ip("127.0.0.1"), AddrSource::Loopback));
    }
}
