//! `swyh-rs-cli` — headless CLI entry point.
//!
//! Command-line equivalent of `swyh-rs`: captures audio and streams to one or more
//! DLNA/OpenHome/SqueezeLite renderers without a GUI.  Renderer selection, streaming format, bit
//! depth, and network interface are all configurable via command-line flags.

#![cfg(feature = "cli")]
use mimalloc::MiMalloc;
use std::{
    fs::File,
    net::IpAddr,
    path::Path,
    process::ExitCode,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

#[global_allocator]
static GLOBAL: MiMalloc = MiMalloc;
use anyhow::{Context, Result, bail};
use cpal::{SampleFormat, SupportedStreamConfig, traits::StreamTrait};
use crossbeam_channel::{Receiver, Sender, unbounded};
use ecow::EcoString;
use hashbrown::HashMap;
use log::{LevelFilter, debug, error, info};
use simplelog::{ColorChoice, CombinedLogger, ConfigBuilder, TermLogger, WriteLogger};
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
            APP_DATE, APP_VERSION, ONE_MINUTE, SERVER_PORT, THREAD_STACK, get_clients,
            get_config_mut, get_msgchannel, get_renderers, get_renderers_mut, stop_clients_by_ip,
        },
    },
    rendercontrol::{
        Renderer, StreamEndedAction, StreamInfo, WavData, after_stream_end, discover, new_agent,
    },
    server::streaming_server::{bind_server, run_server},
    utils::{
        commandline::Args,
        configuration::Configuration,
        i18n,
        local_ip_address::{get_interfaces, get_local_addr},
        priority::raise_priority,
        ui_logger::*,
    },
};

pub const APP_NAME: &str = "SWYH-RS-CLI";

fn main() -> ExitCode {
    let Err(e) = run() else {
        return ExitCode::SUCCESS;
    };
    // the logger also writes to stderr, but it may not have been set up yet
    if log::max_level() == LevelFilter::Off {
        eprintln!("Error: {e:#}");
    } else {
        error!("{e:#}");
    }
    ExitCode::FAILURE
}

fn run() -> Result<()> {
    let shutting_down = Arc::new(AtomicBool::new(false));
    // gracefully exit on Ctrl-C
    let shutdown = shutting_down.clone();
    ctrlc::set_handler(move || {
        shutdown.store(true, Ordering::Relaxed);
    })
    .context("unable to set the Ctrl-C handler")?;

    // collect command line arguments
    let mut args = Args::default();
    if let Err(errors) = args.parse() {
        args.usage();
        bail!("invalid arguments:\n  {}", errors.join("\n  "));
    }
    if args.help {
        args.usage();
        return Ok(());
    }
    println!("{args:?}\n");
    // first initialize cpal audio to prevent COM reinitialize panic on Windows
    // but it's possible that there is no default audio device
    let audio_output_device_opt = get_default_audio_output_device();

    // initialize config
    let mut config = {
        let mut conf = get_config_mut();
        if conf.sound_source.is_none()
            && conf.sound_source_index.is_none()
            && let Some(ref audio_output_device) = audio_output_device_opt
        {
            conf.sound_source = Some(audio_output_device.name().into());
            // logging is not set up yet
            if let Err(e) = conf.update_config() {
                eprintln!("Failed to save config: {e:#}");
            }
        }
        conf.clone()
    };
    // initialize i18n before any user-facing string is produced
    if let Some(ref lang) = args.language {
        config.language = Some(lang.clone());
    }
    i18n::init(&config.language.clone().unwrap_or("en-US".to_string()));
    if let Some(config_id) = &config.config_id
        && !config_id.is_empty()
    {
        println!("{}", fl!("status-loaded-config", "id" = config_id));
    }
    config.monitor_rms = false;

    setup_logging(&config, args.log_level)?;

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

    info!("Commandline args: {args:?}");
    info!("Current config: {config:?}");

    config.inject_silence = args.inject_silence.or(config.inject_silence);
    config.use_dither = args.use_dither.or(config.use_dither);
    config.enable_slimproto = args.enable_slimproto.unwrap_or(config.enable_slimproto);

    let mut audio_output_device =
        select_audio_source_cli(&mut args, &mut config, audio_output_device_opt)
            .with_context(|| fl!("err-no-audio-device"))?;

    // get the list of available networks and log them
    let networks = get_interfaces();
    for ip in &networks {
        ui_log(LogCategory::Info, &fl!("cli-found-network", "ip" = ip));
    }
    // apply sample rate from args, overriding config if supplied
    if let Some(rate) = args.sample_rate {
        config.sample_rate = Some(rate);
    }
    // apply capture buffer from args, overriding config if supplied
    if let Some(ms) = args.capture_buffer_ms {
        config.capture_buffer_msec = Some(ms);
    }
    let capture_buffer_ms = config.capture_buffer_msec.unwrap_or(0);

    let local_addr = resolve_local_addr_cli(args.ip_address.as_deref(), &mut config, &networks)?;
    let (audio_cfg, wd) = build_wav_data(&audio_output_device, &config);

    // raise process priority a bit to prevent audio stuttering under cpu load
    raise_priority();

    // the rms monitor channel
    let rms_channel = unbounded();

    // the capture -> distributor channel: decouples the CPAL callback from the
    // O(clients) fan-out and RMS dispatch (see run_sample_distributor)
    let capture_channel = unbounded();
    spawn_cli_sample_distributor(capture_channel.clone().1, rms_channel.clone().0)?;

    // capture system audio
    debug!("Try capturing system audio");
    let capture_chan1 = capture_channel.clone();
    // only held to keep the capture running, hence the underscore
    let mut _capture_stream = capture_output_audio(
        &audio_output_device,
        &audio_cfg,
        capture_buffer_ms,
        capture_chan1.0,
    )
    .with_context(|| fl!("err-capture-audio"))?;
    _capture_stream
        .play()
        .with_context(|| fl!("err-play-stream"))?;

    // If silence injector is on, create a silence injector stream and keep it alive
    let _silence_stream = {
        if let Some(true) = config.inject_silence {
            if let Some(stream) = run_silence_injector(&audio_output_device) {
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

    // set args ssdp_interval
    if let Some(minutes) = args.ssdp_interval_mins {
        config.ssdp_interval_mins = normalize_ssdp_interval(minutes);
    }

    // get the message channel
    let msg_tx = get_msgchannel().0.clone();
    let msg_rx = get_msgchannel().1.clone();

    let mut serve_only = args.serve_only.unwrap_or(false);
    // interval 0: ssdp discovery is disabled
    let ssdp_enabled = config.ssdp_interval_mins > 0.0;
    // if only serving: no ssdp discovery
    if !ssdp_enabled {
        ui_log(LogCategory::Info, &fl!("status-ssdp-interval-zero"));
    } else if !serve_only || args.dry_run.is_some() {
        ui_log(LogCategory::Info, &fl!("status-starting-ssdp"));
        spawn_cli_ssdp_updater(msg_tx.clone(), config.ssdp_interval_mins)?;
    }

    // start the SlimProto (squeezelite) discovery responder and TCP control listener
    if config.enable_slimproto {
        ui_log(LogCategory::Info, &fl!("status-starting-slimproto"));
        spawn_cli_slim_discovery();
        spawn_cli_slim_server(local_addr);
    } else {
        ui_log(LogCategory::Info, &fl!("status-slimproto-disabled"));
    }

    apply_streaming_args(&args, &mut config);

    // start the webserver; not needed for a dry run, which must also be possible
    // while another instance is using the port
    if args.dry_run.is_none() {
        spawn_cli_webserver(
            local_addr,
            config.server_port.unwrap_or_default(),
            wd,
            msg_tx.clone(),
        )?;
    }

    // translate player names to IP addresses using SSDP discovery results
    if ssdp_enabled && !serve_only && (args.player_ip.is_some() || config.last_renderer.is_some()) {
        resolve_player_names(&msg_rx, &mut args, config.last_renderer.as_deref());
    }

    // set args last_renderer and active players
    config.last_renderer = args.player_ip.or(config.last_renderer);
    if let Some(ref active_players) = args.active_players {
        config.active_renderers.clone_from(active_players);
    }

    // if no player specified, or no way to find one: switch to serve mode
    if config.last_renderer.is_none() || (!ssdp_enabled && !config.enable_slimproto) {
        serve_only = true;
    }

    // in serve-only mode: disable auto_reconnect; else it's always on
    config.auto_reconnect = !serve_only;

    // pin targets given by name to the IP address of the renderer they match
    for r in get_renderers().iter().filter_map(RendererKind::as_upnp) {
        let (addr, name) = (&r.controller.remote_addr, &r.controller.dev_name);
        claim_target(config.last_renderer.as_mut_slice(), addr, name);
        claim_target(&mut config.active_renderers, addr, name);
    }

    if !serve_only && !primary_renderer_found(&config) {
        // a dry run doesn't wait for renderers that show up later
        if args.dry_run.is_some() && !config.enable_slimproto {
            bail!("{}", fl!("cli-no-renderers"));
        }
        // not fatal: the message loop below starts playing as soon as the
        // renderer is discovered, or connects as a SlimProto client
        ui_log(
            LogCategory::Warning,
            &format!(
                "Renderer {} not found yet, will start playing when it shows up.",
                config.last_renderer.as_deref().unwrap_or_default()
            ),
        );
    }

    // update config with new args
    sync_config(&config);
    info!("New config: {config:?}");

    // exit here if dry-run
    if args.dry_run.is_some() {
        ui_log(LogCategory::Info, &fl!("status-dry-run-exit"));
        return Ok(());
    }

    // prepare for playing
    let streaminfo = StreamInfo::new(wd.sample_rate);

    // start playing unless only serving
    let mut playing = Vec::new();
    if serve_only {
        let port = config.server_port.unwrap_or(SERVER_PORT);
        ui_log(
            LogCategory::Info,
            &fl!("status-serving-started", "port" = port),
        );
    } else {
        for ip in &config.active_renderers {
            // a separate `let`, so that the RENDERERS read lock is released before
            // the blocking SOAP calls: in an `if let` it is held for the whole body
            let renderer = get_renderers()
                .iter()
                .filter_map(RendererKind::as_upnp)
                .find(|r| r.controller.remote_addr == *ip)
                .cloned();
            if let Some(mut renderer) = renderer {
                start_renderer(&mut renderer, args.volume, local_addr, streaminfo);
                // also if it failed: a slow renderer may still start streaming,
                // and must then be stopped at shutdown
                playing.push(renderer);
            }
        }
    }

    let autoresume = config.auto_resume;
    loop {
        while let Ok(msg) = msg_rx.try_recv() {
            match msg {
                MessageType::SsdpMessage(mut newr) => {
                    if !serve_only {
                        ui_log(
                            LogCategory::Info,
                            &fl!(
                                "status-new-renderer",
                                "name" = &newr.controller.dev_name,
                                "addr" = &newr.controller.remote_addr
                            ),
                        );
                        get_renderers_mut().push(RendererKind::Upnp(*newr.clone()));
                        // one of our targets showed up after startup: start playing
                        let addr = &newr.controller.remote_addr;
                        if claim_target(
                            &mut config.active_renderers,
                            addr,
                            &newr.controller.dev_name,
                        ) {
                            // unless this device is already streaming, on its own
                            // initiative or as a SlimProto client
                            if !get_clients().values().any(|c| c.remote_ip == *addr) {
                                start_renderer(&mut newr, args.volume, local_addr, streaminfo);
                            }
                            playing.push(*newr);
                        }
                    }
                }
                // a SlimProto (squeezelite) client sent its HELO handshake:
                // register it and, if its IP is one we were asked to play
                // to, start streaming now -- this is the only place
                // SlimProto playback can start, since there's no equivalent
                // of SSDP discovery to find it ahead of time
                MessageType::SlimHelo(mut newr) => {
                    if config
                        .hidden_renderers
                        .iter()
                        .any(|h| h.as_str() == newr.remote_addr.as_str())
                    {
                        ui_log(
                            LogCategory::Info,
                            &format!("SlimProto client {} is hidden, ignoring", newr.remote_addr),
                        );
                    } else {
                        ui_log(
                            LogCategory::Info,
                            &format!(
                                "SlimProto client connected: {} ({})",
                                newr.model(),
                                newr.remote_addr
                            ),
                        );
                        newr.player_index = get_renderers().len();
                        if !serve_only
                            && config
                                .active_renderers
                                .iter()
                                .any(|ip| ip.as_str() == newr.remote_addr.as_str())
                        {
                            if let IpAddr::V4(server_ip) = local_addr {
                                // GUI always sets initial volume to 20
                                if let Some(vol) = args.volume {
                                    newr.volume = vol.into();
                                } else {
                                    newr.volume = 20;
                                }
                                newr.spawn_set_volume(newr.volume);
                                newr.spawn_strm_start(server_ip, streaminfo);
                                newr.playing = true;
                                ui_log(
                                    LogCategory::Info,
                                    &fl!("status-playing-to", "name" = newr.remote_addr.as_str()),
                                );
                            } else {
                                ui_log(
                                    LogCategory::Error,
                                    &format!(
                                        "SlimProto: {} needs an IPv4 local address, got {local_addr}",
                                        newr.remote_addr
                                    ),
                                );
                            }
                        }
                        get_renderers_mut().push(RendererKind::Slim(*newr));
                    }
                }
                // a SlimProto client's TCP control connection dropped; force-drop
                // its HTTP streaming connection (it may never close it itself --
                // see stop_clients_by_ip) and clear its playing state. Guard
                // against a reconnect having already refreshed peer_port before
                // this (necessarily racy) message got processed.
                MessageType::SlimDisconnected {
                    remote_addr,
                    peer_port,
                } => {
                    ui_log(
                        LogCategory::Info,
                        &format!("SlimProto client {remote_addr} disconnected"),
                    );
                    stop_clients_by_ip(&remote_addr, true);
                    if let Some(r) = get_renderers_mut()
                        .iter_mut()
                        .filter_map(RendererKind::as_slim_mut)
                        .find(|r| r.remote_addr == remote_addr && r.peer_port == peer_port)
                    {
                        r.playing = false;
                    }
                }
                MessageType::PlayerMessage(streamer_feedback) => {
                    // a device that exposes both a UPnP renderer and a SlimProto
                    // client at the same IP (e.g. MoOde) can trigger this feedback
                    // via either path; `streamer_feedback.is_slim` tells us
                    // precisely which one this is, so don't let SlimProto's own
                    // feedback drive DLNA auto-resume
                    if !streamer_feedback.is_slim
                        && let StreamingState::Ended = streamer_feedback.streaming_state
                        && !serve_only
                    {
                        let still_streaming = get_clients().values().any(|chanstrm| {
                            chanstrm.remote_ip == streamer_feedback.remote_ip && !chanstrm.is_slim
                        });
                        // there is no button to stop a renderer in the CLI
                        if after_stream_end(still_streaming, autoresume, true)
                            == StreamEndedAction::Resume
                        {
                            // clone the renderer out of the lock before doing any
                            // (blocking) network I/O, so a slow/unresponsive renderer
                            // doesn't stall the global RENDERERS lock for other threads
                            let renderer = get_renderers()
                                .iter()
                                .filter_map(RendererKind::as_upnp)
                                .find(|r| r.controller.remote_addr == streamer_feedback.remote_ip)
                                .cloned();
                            if let Some(mut r) = renderer
                                && r.may_resume()
                            {
                                play_logged(&mut r, local_addr, streaminfo);
                            }
                        }
                    }
                }
                MessageType::LogMessage(msg) => ui_log(msg.category, &msg.message),
                // never fires in the CLI: only play() is used here, not spawn_play().
                // Kept because MessageType is shared with the GUI, which does use spawn_play().
                MessageType::PlayResult(outcome) => {
                    if let Err(e) = outcome.result {
                        ui_log(
                            LogCategory::Error,
                            &format!("Failed to start playing on {}: {e}", outcome.remote_addr),
                        );
                    }
                }
                // never fires in the CLI either: it uses may_resume(), not spawn_resume()
                MessageType::ResumeSkipped(_) => {}
                MessageType::CaptureAborted => {
                    let mut capture_retry_count = 0i32;
                    let mut resumed = false;
                    while capture_retry_count < 5 {
                        thread::sleep(Duration::from_millis(250));
                        capture_retry_count += 1;
                        debug!("Retrying capturing audio #{capture_retry_count}");
                        let audio_devices = get_output_audio_devices();
                        let config_name = config.sound_source.as_deref().unwrap_or_default();
                        // ignore sound index as it may have changed, so duplicate names won't probably work
                        let mut found_audio_device = false;
                        for adev in audio_devices.into_iter() {
                            if adev.name() == config_name {
                                info!("Audio capture: reselecting audio source: {}", adev.name());
                                audio_output_device = adev;
                                found_audio_device = true;
                                break;
                            }
                        }
                        if found_audio_device {
                            let capture_chan2 = capture_channel.clone();
                            if let Some(s) = capture_output_audio(
                                &audio_output_device,
                                &audio_cfg,
                                capture_buffer_ms,
                                capture_chan2.0,
                            ) {
                                if let Err(e) = s.play() {
                                    ui_log(
                                        LogCategory::Error,
                                        &format!("{} ({e})", fl!("err-play-stream")),
                                    );
                                    continue;
                                }
                                _capture_stream = s;
                                resumed = true;
                                info!("Audio capture resumed.");
                                break;
                            }
                        }
                    }
                    if !resumed {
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
        // handle Ctrl-C: stop all players and exit
        if shutting_down.load(Ordering::Relaxed) {
            shutdown_ctrlc(playing);
        }
        thread::sleep(Duration::from_millis(100));
    }
}

/// set the volume (if requested and supported) and start playing on `renderer`
fn start_renderer(
    renderer: &mut Renderer,
    volume: Option<u8>,
    local_addr: IpAddr,
    streaminfo: StreamInfo,
) {
    if let Some(vol) = volume
        && renderer.volume > -1
    {
        renderer.set_volume(vol.into());
    }
    if play_logged(renderer, local_addr, streaminfo) {
        ui_log(
            LogCategory::Info,
            &fl!("status-playing-to", "name" = &renderer.dev_url),
        );
    }
}

/// start playing on `renderer`; a failure is logged and returns `false`
fn play_logged(renderer: &mut Renderer, local_addr: IpAddr, streaminfo: StreamInfo) -> bool {
    let result = renderer.play(local_addr, streaminfo);
    if let Err(ref e) = result {
        ui_log(
            LogCategory::Error,
            &format!(
                "Failed to start playing on {}: {e:#}",
                renderer.controller.remote_addr
            ),
        );
    }
    result.is_ok()
}

/// update config file en sync in-memory shared config
fn sync_config(config: &Configuration) {
    if let Err(e) = config.update_config() {
        error!("Failed to save config: {e:#}");
    }
    // update in-memory shared config for other threads
    *get_config_mut() = config.clone();
}

/// configure simplelog with both terminal and file sinks
fn setup_logging(config: &Configuration, args_log_level: Option<LevelFilter>) -> Result<()> {
    let loglevel = if cfg!(debug_assertions) {
        LevelFilter::Debug
    } else {
        args_log_level.unwrap_or(config.log_level)
    };
    let config_id = config.config_id.clone().unwrap_or_default();
    let logfilename = "log{}.txt".replace("{}", &config_id);
    let logfile = Path::new(&config.log_dir()).join(logfilename);
    let logwriter = File::create(&logfile)
        .with_context(|| format!("failed to create log file {}", logfile.display()))?;
    let mut log_config_builder = ConfigBuilder::new();
    log_config_builder.set_time_format_rfc2822();
    let _ = log_config_builder.set_time_offset_to_local(); // silently fall back to UTC on error
    let log_config = log_config_builder.build();
    let _ = CombinedLogger::init(vec![
        TermLogger::new(
            loglevel,
            log_config.clone(),
            simplelog::TerminalMode::Stderr,
            ColorChoice::Auto,
        ),
        WriteLogger::new(loglevel, log_config.clone(), logwriter),
    ]);
    Ok(())
}

/// select the audio output device from args or config;
/// updates `config.sound_source` / `config.sound_source_index` and returns the chosen device
/// pick which device index to use given the selection inputs. An index given
/// explicitly on the command line (`explicit_index`) is authoritative and is
/// returned as-is, since it must not be second-guessed by a name match against
/// the (possibly stale) persisted config. Otherwise prefer an unambiguous name
/// match over the persisted index: a name match is only trusted when exactly
/// one device has that name; with zero or multiple matches (some setups, seen
/// on Windows, have two devices sharing an identical name at different
/// indices), the persisted index is the only way to disambiguate.
fn resolve_selected_index(
    device_names: &[String],
    config_sound_source: &str,
    ss_index: i32,
    explicit_index: bool,
) -> usize {
    if explicit_index {
        return ss_index as usize;
    }
    let name_matches: Vec<_> = device_names
        .iter()
        .enumerate()
        .filter_map(|(index, name)| (name.as_str() == config_sound_source).then_some(index))
        .collect();
    match name_matches.as_slice() {
        [unique_index] => *unique_index,
        _ => ss_index as usize,
    }
}

/// outcome of matching one device name against a `-s <name>` argument
#[derive(Debug, PartialEq, Eq)]
enum NameMatchAction {
    /// devname contains ss_name (case-insensitive): a genuine CLI-arg match,
    /// always selected and always overrides the persisted config
    Contains,
    /// devname doesn't match the CLI arg but is the persisted config
    /// selection: kept only as a fallback if nothing else matches
    ExactPersisted,
    None,
}

/// classify a single device name against the `-s <name>` argument; pure
/// function over primitives so the None-config-source case (fresh install,
/// no persisted sound_source) can be exercised without a real cpal::Device
fn classify_name_match(
    devname: &str,
    ss_name: &str,
    config_sound_source: Option<&str>,
) -> NameMatchAction {
    if devname.to_uppercase().contains(&ss_name.to_uppercase()) {
        NameMatchAction::Contains
    } else if config_sound_source == Some(devname) {
        NameMatchAction::ExactPersisted
    } else {
        NameMatchAction::None
    }
}

fn select_audio_source_cli(
    args: &mut Args,
    config: &mut Configuration,
    default_device: Option<Device>,
) -> Option<Device> {
    let audio_devices = get_output_audio_devices();
    let mut audio_output_device_opt = default_device;

    // get the index from args or config; an index explicitly given on the
    // command line is authoritative and must not be second-guessed by a name
    // match against the (possibly stale) persisted config below
    let explicit_index = args.sound_source_index.is_some();
    let mut ss_index = {
        if let Some(index) = args.sound_source_index {
            args.sound_source_name = None;
            index
        } else {
            config.sound_source_index.unwrap_or(-1i32)
        }
    };
    // config index can be overridden by name from args
    let ss_name = {
        if let Some(name) = args.sound_source_name.take() {
            ss_index = -1i32;
            name
        } else {
            config.sound_source.clone().unwrap_or_default()
        }
    };

    // use index from config if present and no name arg present
    if ss_index >= 0 {
        config.sound_source_index = Some(ss_index);
        let device_names: Vec<String> = audio_devices
            .iter()
            .map(|adev| adev.name().to_owned())
            .collect();
        for (index, devname) in device_names.iter().enumerate() {
            ui_log(
                LogCategory::Info,
                &fl!("cli-found-audio-source", "index" = index, "name" = devname),
            );
        }
        let config_sound_source = config.sound_source.clone().unwrap_or_default();
        let selected_index = resolve_selected_index(
            &device_names,
            &config_sound_source,
            ss_index,
            explicit_index,
        );
        if let Some(adev) = audio_devices.into_iter().nth(selected_index) {
            let devname = adev.name().to_owned();
            config.sound_source_index = Some(selected_index as i32);
            config.sound_source = Some(devname.clone());
            audio_output_device_opt = Some(adev);
            ui_log(
                LogCategory::Info,
                &fl!(
                    "cli-selected-audio-source-idx",
                    "name" = &devname,
                    "index" = selected_index
                ),
            );
        }
    } else if !ss_name.is_empty() {
        // args = sound source name; check for duplicate name position syntax "name:pos"
        let (dupname, duppos) = ss_name.split_once(':').unwrap_or(("", ""));
        if duppos.is_empty() {
            for (index, adev) in audio_devices.into_iter().enumerate() {
                let devname = adev.name().to_owned();
                ui_log(
                    LogCategory::Info,
                    &fl!("cli-found-audio-source", "index" = index, "name" = &devname),
                );
                match classify_name_match(&devname, &ss_name, config.sound_source.as_deref()) {
                    NameMatchAction::Contains => {
                        audio_output_device_opt = Some(adev);
                        config.sound_source = Some(devname.clone());
                        config.sound_source_index = Some(index as i32);
                        ui_log(
                            LogCategory::Info,
                            &fl!(
                                "cli-selected-audio-source-idx",
                                "name" = &devname,
                                "index" = index
                            ),
                        );
                    }
                    NameMatchAction::ExactPersisted => {
                        audio_output_device_opt = Some(adev);
                        ui_log(
                            LogCategory::Info,
                            &fl!("cli-selected-audio-source", "name" = &devname),
                        );
                    }
                    NameMatchAction::None => {}
                }
            }
        } else if let Ok(pos) = duppos.parse::<usize>() {
            let dups: Vec<_> = audio_devices
                .into_iter()
                .enumerate()
                .filter(|(_i, d)| d.name().to_uppercase().contains(&dupname.to_uppercase()))
                .collect();
            for (index, dev) in dups.into_iter().enumerate() {
                if index == pos {
                    let devname = dev.1.name().to_string();
                    audio_output_device_opt = Some(dev.1);
                    config.sound_source = Some(devname.clone());
                    config.sound_source_index = Some(dev.0 as i32);
                    ui_log(
                        LogCategory::Info,
                        &fl!(
                            "cli-selected-audio-source-pos",
                            "name" = &devname,
                            "pos" = pos
                        ),
                    );
                }
            }
        }
    }

    audio_output_device_opt
}

/// resolve the local IP address to bind to, applying the `--ip` arg and persisting the result
fn resolve_local_addr_cli(
    ip_arg: Option<&str>,
    config: &mut Configuration,
    networks: &[String],
) -> Result<IpAddr> {
    if let Some(ip) = ip_arg
        && networks.contains(&ip.to_string())
    {
        config.last_network = Some(ip.to_string());
    }

    fn get_default(config: &mut Configuration) -> Result<IpAddr> {
        let addr = get_local_addr().context("could not obtain the local network address")?;
        config.last_network = Some(addr.to_string());
        info!("Using network {addr}");
        Ok(addr)
    }

    let last_network = config.last_network.clone();
    if let Some(ref network) = last_network {
        if networks.contains(network) {
            info!("Using network {network}");
            network
                .parse()
                .with_context(|| format!("invalid network address {network}"))
        } else {
            get_default(config)
        }
    } else {
        get_default(config)
    }
}

/// determine the stream config and build the `WavData` descriptor
fn build_wav_data(device: &Device, config: &Configuration) -> (SupportedStreamConfig, WavData) {
    let default_rate = device.default_config().sample_rate();
    let audio_cfg = if let Some(rate) = config.sample_rate {
        device
            .find_config(rate, SampleFormat::F32, 2)
            .unwrap_or_else(|| *device.default_config())
    } else {
        *device.default_config()
    };
    let wd = WavData {
        sample_format: audio_cfg.sample_format(),
        sample_rate: audio_cfg.sample_rate(),
        // post-downmix the stream is always 2-channel
        channels: 2,
        default_sample_rate: default_rate,
    };
    (audio_cfg, wd)
}

/// spawn the sample distributor thread: fans captured audio buffers out to all
/// connected clients and the RMS monitor channel, off the real-time CPAL callback thread
fn spawn_cli_sample_distributor(
    capture_rx: Receiver<AudioSamples>,
    rms_tx: Sender<AudioSamples>,
) -> Result<()> {
    thread::Builder::new()
        .name("sample_distributor".into())
        .stack_size(THREAD_STACK)
        .spawn(move || run_sample_distributor(&capture_rx, &rms_tx))
        .context("unable to spawn the sample distributor thread")?;
    Ok(())
}

/// The SSDP interval to use for a `-i` value: 0 disables discovery,
/// anything else is raised to the minimum of 0.5 minutes.
fn normalize_ssdp_interval(minutes: f64) -> f64 {
    if minutes == 0.0 {
        0.0
    } else {
        minutes.max(0.5)
    }
}

/// spawn the CLI SSDP discovery thread
fn spawn_cli_ssdp_updater(ssdp_tx: Sender<MessageType>, ssdp_interval_mins: f64) -> Result<()> {
    thread::Builder::new()
        .name("ssdp_updater".into())
        .stack_size(THREAD_STACK)
        .spawn(move || run_ssdp_updater(&ssdp_tx, ssdp_interval_mins))
        .context("unable to spawn the SSDP discovery thread")?;
    Ok(())
}

/// start the HTTP streaming webserver, fails if e.g. the port is in use
fn spawn_cli_webserver(
    local_addr: IpAddr,
    server_port: u16,
    wd: WavData,
    feedback_tx: Sender<MessageType>,
) -> Result<()> {
    let server =
        bind_server(local_addr, server_port).context("unable to start the streaming server")?;
    thread::Builder::new()
        .name("swyh_rs_webserver".into())
        .stack_size(THREAD_STACK)
        .spawn(move || run_server(server, wd, &feedback_tx))
        .context("unable to spawn the streaming server thread")?;
    Ok(())
}

/// spawn the SlimProto (squeezelite) UDP discovery responder thread
fn spawn_cli_slim_discovery() {
    let spawned = thread::Builder::new()
        .name("slim_discovery".into())
        .stack_size(THREAD_STACK)
        .spawn(|| {
            if let Err(e) =
                swyh_rs::slimproto::discovery::run_discovery(swyh_rs::slimproto::SLIM_PORT)
            {
                error!("SlimProto discovery thread failed to start: {e:#}");
            }
        });
    if let Err(e) = spawned {
        error!("Unable to spawn SlimProto discovery thread: {e:?}");
    }
}

/// spawn the SlimProto (squeezelite) TCP control connection accept-loop thread
fn spawn_cli_slim_server(local_addr: IpAddr) {
    let spawned = thread::Builder::new()
        .name("slim_server".into())
        .stack_size(THREAD_STACK)
        .spawn(move || {
            if let Err(e) =
                swyh_rs::slimproto::server::run_server(local_addr, swyh_rs::slimproto::SLIM_PORT)
            {
                error!("SlimProto TCP server thread failed to start: {e:#}");
            }
        });
    if let Err(e) = spawned {
        error!("Unable to spawn SlimProto TCP server thread: {e:?}");
    }
}

/// apply streaming-related args (format, bit depth, buffer, etc.) to config
fn apply_streaming_args(args: &Args, config: &mut Configuration) {
    config.auto_resume = args.auto_resume.unwrap_or(config.auto_resume);
    config.server_port = args.server_port.or(config.server_port);
    config.bits_per_sample = args.bits_per_sample.or(config.bits_per_sample);
    if let Some(sf) = args.streaming_format {
        config.streaming_format = args.streaming_format;
        if let Some(size) = args.stream_size {
            config.set_stream_size_for(sf, size);
        }
    }
    config.buffering_delay_msec = args.upfront_buffer.or(config.buffering_delay_msec);
    config.latency_reduction_delay_msec = args
        .latency_reduction_delay
        .or(config.latency_reduction_delay_msec);
    config.latency_reduction_msec = args.latency_reduction.or(config.latency_reduction_msec);
}

/// true once every renderer `resolve_player_names` is waiting for has actually been
/// discovered via SSDP: being a syntactically valid IP is not enough on its own —
/// `select_primary_renderer`/`player.play()` need the actual discovered `Renderer`
/// (control URLs, supported protocols, etc.), so every identifier (name substring,
/// IP already given on the command line, or `last_renderer` from a previous run)
/// must match a renderer already present in the discovered list.
fn wanted_players_discovered(args: &Args, last_renderer: Option<&str>) -> bool {
    let renderers = get_renderers();
    let discovered = |id: &str| {
        renderers
            .iter()
            .filter_map(RendererKind::as_upnp)
            .any(|r| r.controller.remote_addr == id || r.controller.dev_name.contains(id))
    };

    args.player_ip.as_deref().is_none_or(discovered)
        && args
            .active_players
            .as_ref()
            .is_none_or(|v| v.iter().all(|id| discovered(id)))
        && last_renderer.is_none_or(discovered)
}

/// wait for SSDP discovery to complete, then translate any player names in `args`
/// to their IP addresses
///
/// `last_renderer` is the previous run's selected renderer IP (from config), used
/// only to detect early that discovery has found it, so we don't always have to
/// block for the full timeout below
fn resolve_player_names(
    msg_rx: &Receiver<MessageType>,
    args: &mut Args,
    last_renderer: Option<&str>,
) {
    // give the webserver a chance to start and wait for ssdp to complete, returning
    // as soon as every wanted renderer has been found instead of always blocking
    // for the full timeout
    const MAX_WAIT: Duration = Duration::from_secs(5);
    const POLL_INTERVAL: Duration = Duration::from_millis(200);
    let deadline = Instant::now() + MAX_WAIT;
    let mut n = 0;
    loop {
        while let Ok(msg) = msg_rx.try_recv() {
            if let MessageType::SsdpMessage(newr) = msg {
                get_renderers_mut().push(RendererKind::Upnp(*newr.clone()));
                ui_log(
                    LogCategory::Info,
                    &fl!(
                        "cli-available-renderer",
                        "n" = n,
                        "name" = &newr.controller.dev_name,
                        "addr" = &newr.controller.remote_addr
                    ),
                );
                n += 1;
            }
        }
        if wanted_players_discovered(args, last_renderer) || Instant::now() >= deadline {
            break;
        }
        thread::sleep(POLL_INTERVAL);
    }
    // resolve player name to IP address if a name was given instead of an IP
    if let Some(ref pl_ip) = args.player_ip
        && let Some(addr) = get_renderers()
            .iter()
            .filter_map(RendererKind::as_upnp)
            .find(|r| r.controller.dev_name.contains(pl_ip))
            .map(|r| r.controller.remote_addr.to_string())
    {
        ui_log(
            LogCategory::Info,
            &fl!("cli-default-renderer-ip", "ip" = pl_ip, "addr" = &addr),
        );
        args.player_ip = Some(addr);
    }
    if let Some(active_players) = &mut args.active_players {
        // copy the addresses and names, to not hold the RENDERERS lock while logging
        let discovered: Vec<(EcoString, String)> = get_renderers()
            .iter()
            .filter_map(RendererKind::as_upnp)
            .map(|r| {
                (
                    r.controller.remote_addr.clone(),
                    r.controller.dev_name.to_string(),
                )
            })
            .collect();
        for (name, addr) in resolve_targets(active_players, &discovered) {
            ui_log(
                LogCategory::Info,
                &fl!("cli-active-renderer", "name" = &name, "addr" = &addr),
            );
        }
    }
}

/// Replace each target that matches a `discovered` renderer (address, name) with the
/// address of that renderer, and return the (target, address) pairs that matched.
/// Targets that are not found (yet) are kept, they may still show up later.
fn resolve_targets(
    targets: &mut [String],
    discovered: &[(EcoString, String)],
) -> Vec<(String, String)> {
    let mut resolved = Vec::new();
    for target in targets {
        if let Some((addr, _)) = discovered
            .iter()
            .find(|(addr, name)| target_matches(target, addr, name))
        {
            let id = std::mem::replace(target, addr.to_string());
            resolved.push((id, addr.to_string()));
        }
    }
    resolved
}

/// Does the `-o` target `id` (an IP address or part of a name) refer to this renderer?
/// An IP address must match exactly: renderer names can contain one too (e.g. Sonos),
/// and "192.168.1.1" is also a part of "192.168.1.10".
fn target_matches(id: &str, addr: &str, name: &str) -> bool {
    id == addr || (id.parse::<IpAddr>().is_err() && name.contains(id))
}

/// Is this renderer one of the `targets`? A target given by name is replaced with
/// the renderer's IP address, so that no other renderer can match it later.
fn claim_target(targets: &mut [String], addr: &str, name: &str) -> bool {
    if targets.iter().any(|t| t == addr) {
        return true;
    }
    let Some(target) = targets.iter_mut().find(|t| target_matches(t, addr, name)) else {
        return false;
    };
    *target = addr.to_string();
    true
}

/// Has the primary renderer (`last_renderer`) been discovered as a DLNA renderer?
/// There is deliberately no fallback to some other renderer: the requested one may
/// be a SlimProto client that hasn't sent its HELO yet, or may still be switched off.
fn primary_renderer_found(config: &Configuration) -> bool {
    let last_renderer = config.last_renderer.as_deref().unwrap_or_default();
    let found = get_renderers()
        .iter()
        .filter_map(RendererKind::as_upnp)
        .any(|r| r.controller.remote_addr == last_renderer);
    if found {
        ui_log(
            LogCategory::Info,
            &fl!("cli-default-player-ip", "ip" = last_renderer),
        );
    }
    found
}

/// stop all playing renderers, wait for HTTP connections to drain, then exit
fn shutdown_ctrlc(playing: Vec<Renderer>) -> ! {
    println!("{}", fl!("cli-received-ctrlc"));
    let slim_playing: Vec<_> = get_renderers()
        .iter()
        .filter_map(RendererKind::as_slim)
        .filter(|r| r.playing)
        .cloned()
        .collect();
    if (!playing.is_empty() || !slim_playing.is_empty()) && !get_clients().is_empty() {
        for mut pl in playing {
            if get_clients()
                .values()
                .any(|cs| cs.remote_ip == pl.controller.remote_addr && !cs.is_slim)
            {
                println!(
                    "{}",
                    fl!("cli-ctrlc-stopping", "name" = &pl.controller.dev_name)
                );
                pl.stop_play();
            }
        }
        for renderer in &slim_playing {
            println!("Stopping SlimProto renderer {}", renderer.remote_addr);
            if let Err(e) = renderer.send_strm_stop() {
                eprintln!(
                    "SlimProto: failed to stop playback on {}: {e}",
                    renderer.remote_addr
                );
            }
        }
        for _ in 0..100 {
            if get_clients().is_empty() {
                println!("{}", fl!("cli-ctrlc-no-connections"));
                break;
            }
            thread::sleep(Duration::from_millis(100));
        }
        if !get_clients().is_empty() {
            println!("{}", fl!("cli-ctrlc-timeout"));
        }
    }
    log::logger().flush();
    std::process::exit(0);
}

/// run the `ssdp_updater` — periodically discover DLNA/OpenHome renderers
/// and forward new ones to the main thread via `ssdp_tx`
fn run_ssdp_updater(ssdp_tx: &Sender<MessageType>, ssdp_interval_mins: f64) {
    let mut rmap: HashMap<EcoString, Renderer> = HashMap::new();
    let agent = new_agent();
    loop {
        let renderers = discover(&agent, &rmap).unwrap_or_default();
        for r in &renderers {
            rmap.entry(r.controller.remote_addr.clone())
                .or_insert_with(|| {
                    info!(
                        "Found new renderer {} {}  at {}",
                        r.controller.dev_name, r.dev_model, r.controller.remote_addr
                    );
                    ssdp_tx
                        .send(MessageType::SsdpMessage(Box::new(r.clone())))
                        .expect("Message Channel disconnected.");
                    r.clone()
                });
        }
        thread::sleep(Duration::from_millis(
            (ssdp_interval_mins * ONE_MINUTE) as u64,
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(names: &[&str]) -> Vec<String> {
        names.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn ssdp_interval_zero_disables_discovery() {
        assert_eq!(normalize_ssdp_interval(0.0), 0.0);
    }

    #[test]
    fn ssdp_interval_below_minimum_is_raised() {
        assert_eq!(normalize_ssdp_interval(0.1), 0.5);
        assert_eq!(normalize_ssdp_interval(-1.0), 0.5);
    }

    #[test]
    fn valid_ssdp_interval_is_unchanged() {
        assert_eq!(normalize_ssdp_interval(0.5), 0.5);
        assert_eq!(normalize_ssdp_interval(10.0), 10.0);
    }

    #[test]
    fn unique_name_match_wins_over_stale_index() {
        // enumeration order shifted since the index was persisted, but the name
        // is still unique, so the name match should be trusted
        let device_names = names(&["Speakers", "Headphones", "HDMI"]);
        assert_eq!(resolve_selected_index(&device_names, "HDMI", 0, false), 2);
    }

    #[test]
    fn duplicate_name_falls_back_to_persisted_index() {
        // two devices share the same name at different indices (seen on
        // Windows) - a name match can't disambiguate, so the persisted index
        // must be used instead
        let device_names = names(&["Speakers (Realtek)", "Speakers (Realtek)", "HDMI"]);
        assert_eq!(
            resolve_selected_index(&device_names, "Speakers (Realtek)", 1, false),
            1
        );
        assert_eq!(
            resolve_selected_index(&device_names, "Speakers (Realtek)", 0, false),
            0
        );
    }

    #[test]
    fn no_name_match_falls_back_to_persisted_index() {
        // the persisted name no longer exists (device unplugged/renamed), so
        // the stored index is the only thing left to try
        let device_names = names(&["Speakers", "HDMI"]);
        assert_eq!(
            resolve_selected_index(&device_names, "USB DAC", 1, false),
            1
        );
    }

    #[test]
    fn explicit_index_arg_overrides_stale_config_name_match() {
        // regression test: passing e.g. "-s 1" on the command line must select
        // index 1 even if the persisted config.sound_source name happens to
        // uniquely match a different device (e.g. index 3, left over from a
        // previous run) - the explicit arg must not be second-guessed
        let device_names = names(&["Speakers", "Headphones", "HDMI", "USB DAC"]);
        assert_eq!(resolve_selected_index(&device_names, "USB DAC", 1, true), 1);
    }

    #[test]
    fn name_arg_contains_match_overrides_persisted_config() {
        // "-s usb" must win even though a different device is the persisted
        // config.sound_source and is enumerated after the match
        assert_eq!(
            classify_name_match("USB Speakers", "usb", Some("HDMI Output")),
            NameMatchAction::Contains
        );
        assert_eq!(
            classify_name_match("HDMI Output", "usb", Some("HDMI Output")),
            NameMatchAction::ExactPersisted
        );
    }

    #[test]
    fn name_arg_no_config_source_does_not_panic() {
        // regression test: fresh install / no default device at startup means
        // config.sound_source is None; classify_name_match must not unwrap()
        // on it and must report no match instead of crashing
        assert_eq!(
            classify_name_match("HDMI Output", "usb", None),
            NameMatchAction::None
        );
        assert_eq!(
            classify_name_match("USB Speakers", "usb", None),
            NameMatchAction::Contains
        );
    }

    #[test]
    fn target_matches_ip_or_part_of_name() {
        assert!(target_matches("192.168.1.10", "192.168.1.10", "Kitchen"));
        assert!(target_matches("Kitch", "192.168.1.10", "Kitchen"));
        assert!(!target_matches("Bedroom", "192.168.1.10", "Kitchen"));
    }

    #[test]
    fn target_ip_is_not_matched_against_the_name() {
        // Sonos puts its IP address in the name
        let name = "192.168.1.10 - Sonos Beam";
        assert!(!target_matches("192.168.1.1", "192.168.1.10", name));
        assert!(target_matches("Sonos", "192.168.1.10", name));
    }

    #[test]
    fn claim_target_by_ip_leaves_targets_unchanged() {
        let mut targets = names(&["Kitchen", "192.168.1.10"]);
        assert!(claim_target(&mut targets, "192.168.1.10", "Kitchen"));
        assert_eq!(targets, names(&["Kitchen", "192.168.1.10"]));
    }

    #[test]
    fn claim_target_by_name_is_exclusive() {
        let mut targets = names(&["Bedroom", "Living"]);
        assert!(claim_target(&mut targets, "192.168.1.10", "Living left"));
        assert_eq!(targets, names(&["Bedroom", "192.168.1.10"]));
        // the name is taken, a second match must not start playing
        assert!(!claim_target(&mut targets, "192.168.1.11", "Living right"));
    }

    #[test]
    fn claim_target_ignores_other_renderers() {
        assert!(!claim_target(&mut [], "192.168.1.10", "Kitchen"));
        let mut targets = names(&["192.168.1.20"]);
        assert!(!claim_target(&mut targets, "192.168.1.10", "Kitchen"));
        assert_eq!(targets, names(&["192.168.1.20"]));
    }

    fn discovered(renderers: &[(&str, &str)]) -> Vec<(EcoString, String)> {
        renderers
            .iter()
            .map(|(addr, name)| ((*addr).into(), (*name).to_string()))
            .collect()
    }

    #[test]
    fn resolve_targets_keeps_names_that_are_not_found() {
        // regression test: "bedroom" used to be dropped if only "kitchen" was found
        let mut targets = names(&["kitchen", "bedroom"]);
        let found = discovered(&[("192.168.1.10", "my kitchen")]);
        let resolved = resolve_targets(&mut targets, &found);
        assert_eq!(targets, names(&["192.168.1.10", "bedroom"]));
        assert_eq!(
            resolved,
            [("kitchen".to_string(), "192.168.1.10".to_string())]
        );
    }

    #[test]
    fn resolve_targets_keeps_ip_addresses_mixed_with_names() {
        // regression test: IP addresses used to be dropped if a name was resolved,
        // 192.168.1.30 could be a SlimProto client that is not in the list
        let mut targets = names(&["192.168.1.20", "kitchen", "192.168.1.30"]);
        let found = discovered(&[("192.168.1.10", "kitchen"), ("192.168.1.20", "bedroom")]);
        resolve_targets(&mut targets, &found);
        assert_eq!(
            targets,
            names(&["192.168.1.20", "192.168.1.10", "192.168.1.30"])
        );
    }

    #[test]
    fn resolve_targets_without_renderers_changes_nothing() {
        let mut targets = names(&["kitchen", "192.168.1.20"]);
        assert!(resolve_targets(&mut targets, &[]).is_empty());
        assert_eq!(targets, names(&["kitchen", "192.168.1.20"]));
    }
}
