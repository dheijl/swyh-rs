//! CLI argument parsing for the `swyh-rs-cli` binary.
//!
//! Defines [`Args`] and its [`Args::parse`] method which reads flags such as
//! `--format`, `--bits`, `--player`, `--serve_only`, etc.

#![cfg(feature = "cli")]
use std::{
    ffi::{OsStr, OsString},
    net::IpAddr,
    str::ParseBoolError,
};

use lexopt::{
    Arg::{Long, Short, Value},
    Parser, ValueExt,
};
use log::LevelFilter;

use crate::{
    enums::streaming::*,
    globals::statics::{CAPTURE_BUFFER_MS, SAMPLE_RATES},
    utils::traits::SanitizeArg,
};

#[derive(Clone, Debug, Default)]
pub struct Args {
    /// `-h`/`--help` was given: the caller should print usage and exit.
    pub help: bool,
    pub dry_run: Option<bool>,
    pub config_id: Option<String>,
    pub server_port: Option<u16>,
    pub auto_resume: Option<bool>,
    pub sound_source_index: Option<i32>,
    pub sound_source_name: Option<String>,
    pub log_level: Option<LevelFilter>,
    pub ssdp_interval_mins: Option<f64>,
    pub use_wave_format: Option<bool>,
    pub bits_per_sample: Option<u16>,
    pub streaming_format: Option<StreamingFormat>,
    pub stream_size: Option<StreamSize>,
    pub player_ip: Option<String>,
    pub ip_address: Option<String>,
    pub active_players: Option<Vec<String>>,
    pub inject_silence: Option<bool>,
    pub serve_only: Option<bool>,
    pub volume: Option<u8>,
    pub upfront_buffer: Option<u32>,
    pub latency_reduction_delay: Option<u32>,
    pub latency_reduction: Option<u32>,
    pub language: Option<String>,
    pub sample_rate: Option<u32>,
    pub use_dither: Option<bool>,
    pub capture_buffer_ms: Option<u32>,
    pub enable_slimproto: Option<bool>,
}

impl Args {
    /// Print usage. The caller decides whether to exit.
    pub fn usage(&self) {
        // note: -C is handled in Configuration.read_config(), not here
        println!(
            r#"
Recognized options:
    -h (--help) : print usage
    -n (--no_run) : dry-run, don't start streaming
    -C (--configfile) string : alternative full pathname of configfile
    -c (--config_id) string : config_id [_cli]
    -p (--server_port) u16 : server_port [5901]
    -r (--auto_resume) bool : auto_resume [false]
    -s (--sound_source) u16|string  : sound_source index or name [os default]
    -l (--log_level) string : log_level (info/debug) [info]
    -i (--ssdp_interval) f64 : ssdp_interval_mins, 0 = no SSDP discovery, else minimum 0.5 [10]
    -b (--bits) u16 : bits_per_sample (16/24) [16]
    -f (--format) string : streaming_format (lpcm/flac/wav/rf64) [LPCM]
       optionally followed by a plus sign and a streamsize [LPCM+U64maxNotChunked] 
    -o (--player_ip) string : (comma-separated) player ip address(es) [last used player]
    -e (--ip_address) string : ip address of the network interface [last used]
    -S (--inject_silence) bool : inject silence into stream (bool) [false]
    -x (--serve_only) bool: only run the music server, no ssdp discovery [false]
    -v (--volume) u8 : desired player volume between 0 and 100 [unchanged]
    -u (--upfront_buffer) u32 : initial buffering in milliseconds [0]
    -D (--latency_reduction) delay_ms,drop_ms : wait delay_ms msec after connecting (giving the renderer's own buffer time to fill), then drop drop_ms msec of audio to reduce playback latency [0,0]
    -L (--language) string : UI language code (e.g. en-US, nl-BE) [en-US]
    -R (--sample_rate) u32 : sample rate (44100/48000/88200/96000/176400/192000/352800/384000) [configured/44100]
    -d (--dither) bool : use TPDF dither for 16-bit output [true]
    -B (--capture_buffer) u32 : fixed audio capture buffer in ms (0/20/40), 0 = audio backend default; 20 or 40 fixes high CPU usage with PulseAudio in a VM [configured/0]
    -P (--slimproto) bool : enable SlimProto/squeezelite support [config: enable_slimproto, default true]
"#
        );
    }

    /// Parse commandline arguments.
    pub fn parse(&mut self) -> Result<(), Vec<String>> {
        self.parse_from(Parser::from_env())
    }

    pub(crate) fn parse_from(&mut self, mut argparser: Parser) -> Result<(), Vec<String>> {
        let mut errors: Vec<String> = Vec::new();
        loop {
            let arg = match argparser.next() {
                Ok(Some(arg)) => arg,
                Ok(None) => break,
                // a value given to an option that doesn't take one: --help=value
                Err(e) => {
                    errors.push(format!("{e}."));
                    continue;
                }
            };
            match arg {
                Short('h') | Long("help") => {
                    self.help = true;
                }
                Short('n') | Long("no_run") => {
                    self.dry_run = Some(true);
                }
                // handled in Configuration::read_config(), just skip the value here
                Short('C') | Long("configfile") => {
                    let _ = required_value(&mut argparser, &mut errors);
                }
                Short('c') | Long("config_id" | "configuration") => {
                    if let Some(id) = required_value(&mut argparser, &mut errors) {
                        self.config_id = Some(id.string().unwrap_or_default());
                    };
                }
                Short('p') | Long("server_port") => {
                    if let Some(port) = required_value(&mut argparser, &mut errors) {
                        match port.parse() {
                            Ok(p) => self.server_port = Some(p),
                            Err(x) => errors.push(format!("Invalid server port: {x}.")),
                        }
                    }
                }
                Short('r') | Long("auto_resume") => {
                    if let Ok(auto_resume) = argparser.value() {
                        match auto_resume
                            .string()
                            .unwrap_or_default()
                            .sanitize_bool()
                            .parse()
                        {
                            Ok(v) => self.auto_resume = Some(v),
                            Err(x) => errors.push(format!("Invalid value for auto_resume: {x}.")),
                        }
                    } else {
                        self.auto_resume = Some(true);
                    }
                }
                Short('s') | Long("sound_source") => {
                    if let Some(ssi) = required_value(&mut argparser, &mut errors) {
                        // numeric = the index, otherwise the name
                        let ss_idx_or_nm = ssi.to_str();
                        if let Some(si) = ss_idx_or_nm {
                            if si.chars().all(|c| c.is_ascii_digit()) {
                                self.sound_source_index =
                                    Some(si.parse::<i32>().unwrap_or_default());
                                self.sound_source_name = None;
                            } else {
                                self.sound_source_name = Some(si.to_string());
                                self.sound_source_index = None;
                            }
                        }
                    }
                }
                Short('l') | Long("log_level") => {
                    if let Some(level) = required_value(&mut argparser, &mut errors) {
                        let loglevel = level.string().unwrap_or_default();
                        match loglevel.to_ascii_uppercase().as_str() {
                            "INFO" => self.log_level = Some(LevelFilter::Info),
                            "DEBUG" => self.log_level = Some(LevelFilter::Debug),
                            x => errors.push(format!("Invalid log_level (info or debug): {x}.")),
                        }
                    }
                }
                Short('i') | Long("ssdp_interval") => {
                    if let Some(interval) = required_value(&mut argparser, &mut errors) {
                        match interval.parse() {
                            Ok(v) => self.ssdp_interval_mins = Some(v),
                            Err(x) => errors.push(format!("Invalid SSDP interval: {x}.")),
                        }
                    }
                }
                Short('b') | Long("bits" | "bits_per_sample") => {
                    if let Some(bps) = required_value(&mut argparser, &mut errors) {
                        match bps.parse::<u16>() {
                            Ok(n @ (16 | 24)) => self.bits_per_sample = Some(n),
                            Ok(n) => errors.push(format!("Invalid bps (16/24): {n}.")),
                            Err(x) => errors.push(format!("Invalid bps (16/24): {x}.")),
                        }
                    }
                }
                Short('f') | Long("format") => {
                    if let Some(fmt) = required_value(&mut argparser, &mut errors) {
                        let streaming_format = fmt.string().unwrap_or_default();
                        let (format, streamsize) = streaming_format
                            .split_once('+')
                            .unwrap_or((streaming_format.as_str(), ""));
                        match format.to_ascii_uppercase().as_str() {
                            "WAV" => {
                                self.streaming_format = Some(StreamingFormat::Wav);
                                self.use_wave_format = Some(true);
                            }
                            "RF64" => {
                                self.streaming_format = Some(StreamingFormat::Rf64);
                                self.use_wave_format = Some(true);
                            }
                            "LPCM" => {
                                self.streaming_format = Some(StreamingFormat::Lpcm);
                            }
                            "FLAC" => {
                                self.streaming_format = Some(StreamingFormat::Flac);
                            }
                            x => errors.push(format!("Invalid streaming_format {x}.")),
                        }
                        if !streamsize.is_empty() {
                            match streamsize.to_ascii_uppercase().as_str() {
                                "NONECHUNKED" => self.stream_size = Some(StreamSize::NoneChunked),
                                "U32MAXCHUNKED" => {
                                    self.stream_size = Some(StreamSize::U32maxChunked)
                                }
                                "U32MAXNOTCHUNKED" => {
                                    self.stream_size = Some(StreamSize::U32maxNotChunked)
                                }
                                "U64MAXCHUNKED" => {
                                    self.stream_size = Some(StreamSize::U64maxChunked)
                                }
                                "U64MAXNOTCHUNKED" => {
                                    self.stream_size = Some(StreamSize::U64maxNotChunked)
                                }
                                x => errors.push(format!(
                                    "Invalid streamsize {x}. Valid options: NONECHUNKED,U32MAXCHUNKED,U32MAXNOTCHUNKED,U64MAXCHUNKED,U64MAXNOTCHUNKED."
                                )),
                            }
                        }
                    }
                }
                Short('o') | Long("player_ip" | "player") => {
                    if let Some(player) = required_value(&mut argparser, &mut errors) {
                        let output = player.string().unwrap_or_default();
                        let active_players = output
                            .split(',')
                            .map(|x| x.to_string())
                            .collect::<Vec<String>>();
                        self.player_ip = Some(active_players[0].clone());
                        self.active_players = Some(active_players);
                    }
                }
                Short('e') | Long("ip_address") => {
                    if let Some(ip) = required_value(&mut argparser, &mut errors) {
                        let ip = ip.string().unwrap_or_default();
                        if let Ok(_addr) = ip.parse::<IpAddr>() {
                            self.ip_address = Some(ip);
                        } else {
                            errors.push(format!("Invalid ip address: {ip}."));
                        }
                    }
                }
                Short('S') | Long("inject_silence") => {
                    if let Some(inject) = required_value(&mut argparser, &mut errors) {
                        match inject.string().unwrap_or_default().sanitize_bool().parse() {
                            Ok(v) => self.inject_silence = Some(v),
                            Err(x) => errors.push(format!("Invalid inject silence flag: {x}.")),
                        }
                    }
                }
                Short('x') | Long("serve_only") => {
                    let is_long = matches!(arg, Long(_));
                    match optional_bool(&mut argparser, is_long) {
                        Ok(v) => self.serve_only = Some(v.unwrap_or(true)),
                        Err(x) => errors.push(format!("Invalid serve_only flag: {x}.")),
                    }
                }
                Short('v') | Long("volume") => {
                    if let Some(vol) = required_value(&mut argparser, &mut errors) {
                        match vol.parse::<u8>() {
                            Ok(v) if v <= 100 => self.volume = Some(v),
                            Ok(v) => errors.push(format!("Invalid volume (0-100): {v}.")),
                            Err(x) => errors.push(format!("Invalid volume: {x}.")),
                        }
                    }
                }
                Short('u') | Long("upfront_buffer") => {
                    if let Some(buffer) = required_value(&mut argparser, &mut errors) {
                        match buffer.parse::<u32>() {
                            Ok(b) => self.upfront_buffer = Some(b),
                            Err(x) => errors.push(format!("Invalid upfront buffer msec: {x}.")),
                        }
                    }
                }
                Short('D') | Long("latency_reduction") => {
                    if let Some(v) = required_value(&mut argparser, &mut errors) {
                        let value = v.string().unwrap_or_default();
                        match value.split_once(',') {
                            Some((delay, drop)) => {
                                match delay.parse::<u32>() {
                                    Ok(d) => self.latency_reduction_delay = Some(d),
                                    Err(x) => errors.push(format!(
                                        "Invalid latency reduction delay msec: {x}."
                                    )),
                                }
                                match drop.parse::<u32>() {
                                    Ok(m) => self.latency_reduction = Some(m),
                                    Err(x) => {
                                        errors.push(format!("Invalid latency reduction msec: {x}."));
                                    }
                                }
                            }
                            None => errors.push(format!(
                                "Invalid latency_reduction value '{value}': expected 'delay_ms,drop_ms' (e.g. 300,200)."
                            )),
                        }
                    }
                }
                Short('L') | Long("language") => {
                    if let Some(lang) = required_value(&mut argparser, &mut errors) {
                        let lang = lang.string().unwrap_or_default();
                        let available = crate::utils::i18n::available_languages();
                        if available.contains(&lang) {
                            self.language = Some(lang);
                        } else {
                            errors.push(format!(
                                "Unknown language '{lang}', available: {available:?}."
                            ));
                        }
                    }
                }
                Short('R') | Long("sample_rate") => {
                    if let Some(rate) = required_value(&mut argparser, &mut errors) {
                        match rate.parse::<u32>() {
                            Ok(n) if SAMPLE_RATES.contains(&n) => self.sample_rate = Some(n),
                            Ok(n) => {
                                let valid = SAMPLE_RATES
                                    .iter()
                                    .map(|r| r.to_string())
                                    .collect::<Vec<_>>()
                                    .join("/");
                                errors.push(format!("Invalid sample rate ({valid}): {n}."));
                            }
                            Err(x) => errors.push(format!("Invalid sample rate: {x}.")),
                        }
                    }
                }
                Short('B') | Long("capture_buffer") => {
                    if let Some(ms) = required_value(&mut argparser, &mut errors) {
                        match ms.parse::<u32>() {
                            Ok(n) if CAPTURE_BUFFER_MS.contains(&n) => {
                                self.capture_buffer_ms = Some(n)
                            }
                            Ok(n) => {
                                let valid = CAPTURE_BUFFER_MS
                                    .iter()
                                    .map(|r| r.to_string())
                                    .collect::<Vec<_>>()
                                    .join("/");
                                errors.push(format!("Invalid capture buffer ms ({valid}): {n}."));
                            }
                            Err(x) => errors.push(format!("Invalid capture buffer ms: {x}.")),
                        }
                    }
                }
                Short('d') | Long("dither") => {
                    if let Ok(dither) = argparser.value() {
                        match dither.string().unwrap_or_default().sanitize_bool().parse() {
                            Ok(v) => self.use_dither = Some(v),
                            Err(x) => errors.push(format!("Invalid dither flag: {x}.")),
                        }
                    } else {
                        self.use_dither = Some(true);
                    }
                }
                Short('P') | Long("slimproto") => {
                    if let Ok(v) = argparser.value() {
                        match v.string().unwrap_or_default().sanitize_bool().parse() {
                            Ok(val) => self.enable_slimproto = Some(val),
                            Err(x) => errors.push(format!("Invalid slimproto flag: {x}.")),
                        }
                    } else {
                        self.enable_slimproto = Some(true);
                    }
                }
                // a stray value is ignored
                Value(_) => (),
                unknown => {
                    errors.push(format!("{}.", unknown.unexpected()));
                    // skip an attached value (--unknown=value), it's the same mistake
                    let _ = argparser.optional_value();
                }
            }
        }
        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors)
        }
    }
}

/// The value of an option that must have one, `None` (and an error) if it is missing.
fn required_value(argparser: &mut Parser, errors: &mut Vec<String>) -> Option<OsString> {
    argparser
        .value()
        .inspect_err(|e| errors.push(format!("{e}.")))
        .ok()
}

/// The value of a flag that may be followed by a bool, `None` if it isn't.
///
/// Unlike `Parser::value()` this never swallows the next option (`-x -n`) or
/// the rest of a group of short options (`-xn`).
fn optional_bool(argparser: &mut Parser, is_long: bool) -> Result<Option<bool>, ParseBoolError> {
    fn parse_bool(value: &OsStr) -> Result<bool, ParseBoolError> {
        value.to_string_lossy().as_ref().sanitize_bool().parse()
    }
    if let Some(mut next_args) = argparser.try_raw_args() {
        // a separate argument: only use it if it is a bool
        let value = next_args.next_if(|v| parse_bool(v).is_ok());
        value.map(|v| parse_bool(&v)).transpose()
    } else if is_long {
        // --option=value
        let value = argparser.optional_value();
        value.map(|v| parse_bool(&v)).transpose()
    } else {
        Ok(None)
    }
}

#[cfg(test)]
#[cfg(feature = "cli")]
mod tests {
    use super::*;
    use lexopt::Parser;

    fn parse(args: &[&str]) -> Result<Args, Vec<String>> {
        let mut a = Args::default();
        a.parse_from(Parser::from_iter(args))?;
        Ok(a)
    }

    // --- flags without values ---

    #[test]
    fn help_short() {
        let a = parse(&["prog", "-h"]).unwrap();
        assert!(a.help);
    }

    #[test]
    fn help_long() {
        let a = parse(&["prog", "--help"]).unwrap();
        assert!(a.help);
    }

    #[test]
    fn help_not_set_by_default() {
        let a = parse(&["prog", "-n"]).unwrap();
        assert!(!a.help);
    }

    #[test]
    fn help_with_invalid_arg_still_reports_error() {
        let errs = parse(&["prog", "-h", "-p", "notaport"]).unwrap_err();
        assert_eq!(errs.len(), 1);
        assert!(errs[0].contains("server port"), "{errs:?}");
    }

    #[test]
    fn dry_run_short() {
        let a = parse(&["prog", "-n"]).unwrap();
        assert_eq!(a.dry_run, Some(true));
    }

    #[test]
    fn dry_run_long() {
        let a = parse(&["prog", "--no_run"]).unwrap();
        assert_eq!(a.dry_run, Some(true));
    }

    #[test]
    fn serve_only() {
        let a = parse(&["prog", "-x"]).unwrap();
        assert_eq!(a.serve_only, Some(true));
        let a = parse(&["prog", "--serve_only"]).unwrap();
        assert_eq!(a.serve_only, Some(true));
    }

    // --- config_id ---

    #[test]
    fn config_id() {
        let a = parse(&["prog", "-c", "myconfig"]).unwrap();
        assert_eq!(a.config_id.as_deref(), Some("myconfig"));
        let a = parse(&["prog", "--config_id", "myconfig"]).unwrap();
        assert_eq!(a.config_id.as_deref(), Some("myconfig"));
    }

    // --- server_port ---

    #[test]
    fn server_port_valid() {
        let a = parse(&["prog", "-p", "5901"]).unwrap();
        assert_eq!(a.server_port, Some(5901));
    }

    #[test]
    fn server_port_invalid() {
        let errs = parse(&["prog", "-p", "notaport"]).unwrap_err();
        assert!(errs.iter().any(|e| e.contains("Invalid server port")));
    }

    // --- auto_resume ---

    #[test]
    fn auto_resume_with_value_true() {
        for v in [
            "true", "True", "TRUE", "T", "t", "yes", "Yes", "YES", "Y", "y", "1",
        ] {
            let a = parse(&["prog", "-r", v]).unwrap();
            assert_eq!(a.auto_resume, Some(true), "failed for {v}");
        }
    }

    #[test]
    fn auto_resume_with_value_false() {
        for v in [
            "false", "False", "FALSE", "F", "f", "no", "No", "NO", "N", "n", "0",
        ] {
            let a = parse(&["prog", "-r", v]).unwrap();
            assert_eq!(a.auto_resume, Some(false), "failed for {v}");
        }
    }

    #[test]
    fn auto_resume_no_value_defaults_true() {
        // lexopt's value() consumes the next token even if it looks like a flag,
        // so the only way to hit the else-branch (default true) is when -r is the last arg
        let a = parse(&["prog", "-r"]).unwrap();
        assert_eq!(a.auto_resume, Some(true));
    }

    #[test]
    fn auto_resume_attached_value() {
        let a = parse(&["prog", "-rtrue"]).unwrap();
        assert_eq!(a.auto_resume, Some(true));
        let a = parse(&["prog", "-rfalse"]).unwrap();
        assert_eq!(a.auto_resume, Some(false));
    }

    // --- sound_source ---

    #[test]
    fn sound_source_numeric() {
        let a = parse(&["prog", "-s", "2"]).unwrap();
        assert_eq!(a.sound_source_index, Some(2));
        assert!(a.sound_source_name.is_none());
    }

    #[test]
    fn sound_source_by_name() {
        let a = parse(&["prog", "-s", "Speakers"]).unwrap();
        assert_eq!(a.sound_source_name.as_deref(), Some("Speakers"));
        assert!(a.sound_source_index.is_none());
    }

    // --- log_level ---

    #[test]
    fn log_level_info() {
        use log::LevelFilter;
        let a = parse(&["prog", "-l", "info"]).unwrap();
        assert_eq!(a.log_level, Some(LevelFilter::Info));
        let a = parse(&["prog", "-l", "INFO"]).unwrap();
        assert_eq!(a.log_level, Some(LevelFilter::Info));
    }

    #[test]
    fn log_level_debug() {
        use log::LevelFilter;
        let a = parse(&["prog", "-l", "debug"]).unwrap();
        assert_eq!(a.log_level, Some(LevelFilter::Debug));
    }

    #[test]
    fn log_level_invalid() {
        let errs = parse(&["prog", "-l", "trace"]).unwrap_err();
        assert!(errs.iter().any(|e| e.contains("Invalid log_level")));
    }

    // --- ssdp_interval ---

    #[test]
    fn ssdp_interval_valid() {
        let a = parse(&["prog", "-i", "10"]).unwrap();
        assert_eq!(a.ssdp_interval_mins, Some(10.0));
    }

    #[test]
    fn ssdp_interval_invalid() {
        let errs = parse(&["prog", "-i", "nope"]).unwrap_err();
        assert!(errs.iter().any(|e| e.contains("Invalid SSDP interval")));
    }

    // --- bits_per_sample ---

    #[test]
    fn bits_16_and_24_valid() {
        assert_eq!(
            parse(&["prog", "-b", "16"]).unwrap().bits_per_sample,
            Some(16)
        );
        assert_eq!(
            parse(&["prog", "-b", "24"]).unwrap().bits_per_sample,
            Some(24)
        );
    }

    #[test]
    fn bits_other_values_invalid() {
        for b in ["8", "32", "0"] {
            let errs = parse(&["prog", "-b", b]).unwrap_err();
            assert!(
                errs.iter().any(|e| e.contains("Invalid bps")),
                "expected error for {b}"
            );
        }
    }

    #[test]
    fn bits_long_names_both_accepted() {
        // --bits is the documented name, --bits_per_sample the historical one
        assert_eq!(
            parse(&["prog", "--bits", "24"]).unwrap().bits_per_sample,
            Some(24)
        );
        assert_eq!(
            parse(&["prog", "--bits_per_sample", "24"])
                .unwrap()
                .bits_per_sample,
            Some(24)
        );
    }

    #[test]
    fn bits_non_numeric_invalid() {
        let errs = parse(&["prog", "-b", "abc"]).unwrap_err();
        assert!(errs.iter().any(|e| e.contains("Invalid bps")));
    }

    // --- streaming format ---

    #[test]
    fn format_lpcm() {
        let a = parse(&["prog", "-f", "lpcm"]).unwrap();
        assert_eq!(a.streaming_format, Some(StreamingFormat::Lpcm));
        assert_eq!(a.use_wave_format, None);
    }

    #[test]
    fn format_wav_sets_wave_flag() {
        let a = parse(&["prog", "-f", "WAV"]).unwrap();
        assert_eq!(a.streaming_format, Some(StreamingFormat::Wav));
        assert_eq!(a.use_wave_format, Some(true));
    }

    #[test]
    fn format_rf64_sets_wave_flag() {
        let a = parse(&["prog", "-f", "rf64"]).unwrap();
        assert_eq!(a.streaming_format, Some(StreamingFormat::Rf64));
        assert_eq!(a.use_wave_format, Some(true));
    }

    #[test]
    fn format_flac() {
        let a = parse(&["prog", "-f", "FLAC"]).unwrap();
        assert_eq!(a.streaming_format, Some(StreamingFormat::Flac));
    }

    #[test]
    fn format_with_streamsize() {
        let a = parse(&["prog", "-f", "LPCM+U64maxNotChunked"]).unwrap();
        assert_eq!(a.streaming_format, Some(StreamingFormat::Lpcm));
        assert_eq!(a.stream_size, Some(StreamSize::U64maxNotChunked));
    }

    #[test]
    fn format_all_streamsizes() {
        let cases = [
            ("LPCM+NoneChunked", StreamSize::NoneChunked),
            ("LPCM+U32maxChunked", StreamSize::U32maxChunked),
            ("LPCM+U32maxNotChunked", StreamSize::U32maxNotChunked),
            ("LPCM+U64maxChunked", StreamSize::U64maxChunked),
            ("LPCM+U64maxNotChunked", StreamSize::U64maxNotChunked),
        ];
        for (arg, expected) in cases {
            let a = parse(&["prog", "-f", arg]).unwrap();
            assert_eq!(a.stream_size, Some(expected), "failed for {arg}");
        }
    }

    #[test]
    fn format_invalid() {
        let errs = parse(&["prog", "-f", "mp3"]).unwrap_err();
        assert!(errs.iter().any(|e| e.contains("Invalid streaming_format")));
    }

    #[test]
    fn format_invalid_streamsize() {
        let errs = parse(&["prog", "-f", "LPCM+BADSIZE"]).unwrap_err();
        assert!(errs.iter().any(|e| e.contains("Invalid streamsize")));
    }

    // --- player / active_players ---

    #[test]
    fn player_single() {
        let a = parse(&["prog", "-o", "192.168.1.10"]).unwrap();
        assert_eq!(a.player_ip.as_deref(), Some("192.168.1.10"));
        assert_eq!(
            a.active_players.as_deref(),
            Some(&["192.168.1.10".to_string()][..])
        );
    }

    #[test]
    fn player_multiple_comma_separated() {
        let a = parse(&["prog", "-o", "192.168.1.10,192.168.1.20"]).unwrap();
        assert_eq!(a.player_ip.as_deref(), Some("192.168.1.10"));
        let players = a.active_players.unwrap();
        assert_eq!(players.len(), 2);
        assert_eq!(players[1], "192.168.1.20");
    }

    #[test]
    fn player_long_names_both_accepted() {
        // --player_ip is the documented name, --player the historical one
        for name in ["--player_ip", "--player"] {
            let a = parse(&["prog", name, "192.168.1.10"]).unwrap();
            assert_eq!(a.player_ip.as_deref(), Some("192.168.1.10"), "{name}");
        }
    }

    // --- ip_address ---

    #[test]
    fn ip_address_valid_v4() {
        let a = parse(&["prog", "-e", "192.168.0.1"]).unwrap();
        assert_eq!(a.ip_address.as_deref(), Some("192.168.0.1"));
    }

    #[test]
    fn ip_address_valid_v6() {
        let a = parse(&["prog", "-e", "::1"]).unwrap();
        assert_eq!(a.ip_address.as_deref(), Some("::1"));
    }

    #[test]
    fn ip_address_invalid() {
        let errs = parse(&["prog", "-e", "not.an.ip"]).unwrap_err();
        assert!(errs.iter().any(|e| e.contains("Invalid ip address")));
    }

    // --- inject_silence ---

    #[test]
    fn inject_silence_true() {
        let a = parse(&["prog", "-S", "true"]).unwrap();
        assert_eq!(a.inject_silence, Some(true));
    }

    #[test]
    fn inject_silence_false() {
        let a = parse(&["prog", "-S", "false"]).unwrap();
        assert_eq!(a.inject_silence, Some(false));
    }

    // --- volume ---

    #[test]
    fn volume_valid_boundaries() {
        assert_eq!(parse(&["prog", "-v", "0"]).unwrap().volume, Some(0));
        assert_eq!(parse(&["prog", "-v", "100"]).unwrap().volume, Some(100));
        assert_eq!(parse(&["prog", "-v", "50"]).unwrap().volume, Some(50));
    }

    #[test]
    fn volume_over_100_invalid() {
        let errs = parse(&["prog", "-v", "101"]).unwrap_err();
        assert!(errs.iter().any(|e| e.contains("Invalid volume")));
    }

    #[test]
    fn volume_non_numeric_invalid() {
        let errs = parse(&["prog", "-v", "loud"]).unwrap_err();
        assert!(errs.iter().any(|e| e.contains("Invalid volume")));
    }

    // --- upfront_buffer ---

    #[test]
    fn upfront_buffer_valid() {
        let a = parse(&["prog", "-u", "500"]).unwrap();
        assert_eq!(a.upfront_buffer, Some(500));
    }

    #[test]
    fn upfront_buffer_invalid() {
        let errs = parse(&["prog", "-u", "abc"]).unwrap_err();
        assert!(errs.iter().any(|e| e.contains("Invalid upfront buffer")));
    }

    // --- latency_reduction (combined delay_ms,drop_ms) ---

    #[test]
    fn latency_reduction_valid() {
        let a = parse(&["prog", "-D", "300,200"]).unwrap();
        assert_eq!(a.latency_reduction_delay, Some(300));
        assert_eq!(a.latency_reduction, Some(200));
    }

    #[test]
    fn latency_reduction_long_flag() {
        let a = parse(&["prog", "--latency_reduction", "300,200"]).unwrap();
        assert_eq!(a.latency_reduction_delay, Some(300));
        assert_eq!(a.latency_reduction, Some(200));
    }

    #[test]
    fn latency_reduction_invalid_delay() {
        let errs = parse(&["prog", "-D", "abc,200"]).unwrap_err();
        assert!(
            errs.iter()
                .any(|e| e.contains("Invalid latency reduction delay"))
        );
    }

    #[test]
    fn latency_reduction_invalid_drop() {
        let errs = parse(&["prog", "-D", "300,abc"]).unwrap_err();
        assert!(
            errs.iter()
                .any(|e| e.contains("Invalid latency reduction msec"))
        );
    }

    #[test]
    fn latency_reduction_missing_comma() {
        let errs = parse(&["prog", "-D", "300"]).unwrap_err();
        assert!(
            errs.iter()
                .any(|e| e.contains("Invalid latency_reduction value"))
        );
    }

    // --- sample_rate ---

    #[test]
    fn sample_rate_valid() {
        for &rate in SAMPLE_RATES.iter() {
            let s = rate.to_string();
            let a = parse(&["prog", "-R", &s]).unwrap();
            assert_eq!(a.sample_rate, Some(rate), "failed for rate {rate}");
        }
    }

    #[test]
    fn sample_rate_invalid_value() {
        let errs = parse(&["prog", "-R", "22050"]).unwrap_err();
        assert!(errs.iter().any(|e| e.contains("Invalid sample rate")));
    }

    #[test]
    fn sample_rate_non_numeric() {
        let errs = parse(&["prog", "-R", "fast"]).unwrap_err();
        assert!(errs.iter().any(|e| e.contains("Invalid sample rate")));
    }

    // --- capture_buffer ---

    #[test]
    fn capture_buffer_valid() {
        for &ms in CAPTURE_BUFFER_MS {
            let s = ms.to_string();
            let a = parse(&["prog", "-B", &s]).unwrap();
            assert_eq!(a.capture_buffer_ms, Some(ms), "failed for {ms} ms");
        }
        let a = parse(&["prog", "--capture_buffer", "40"]).unwrap();
        assert_eq!(a.capture_buffer_ms, Some(40));
    }

    #[test]
    fn capture_buffer_invalid_value() {
        let errs = parse(&["prog", "-B", "30"]).unwrap_err();
        assert!(errs.iter().any(|e| e.contains("Invalid capture buffer ms")));
    }

    #[test]
    fn capture_buffer_non_numeric() {
        let errs = parse(&["prog", "-B", "big"]).unwrap_err();
        assert!(errs.iter().any(|e| e.contains("Invalid capture buffer ms")));
    }

    #[test]
    fn capture_buffer_absent_is_none() {
        let a = parse(&["prog"]).unwrap();
        assert_eq!(a.capture_buffer_ms, None);
    }

    // --- dither ---

    #[test]
    fn dither_true() {
        let a = parse(&["prog", "-d", "true"]).unwrap();
        assert_eq!(a.use_dither, Some(true));
    }

    #[test]
    fn dither_false() {
        let a = parse(&["prog", "--dither", "false"]).unwrap();
        assert_eq!(a.use_dither, Some(false));
    }

    #[test]
    fn dither_no_value_defaults_true() {
        // lexopt only hits the else-branch (default true) when -d is the last arg
        let a = parse(&["prog", "-d"]).unwrap();
        assert_eq!(a.use_dither, Some(true));
    }

    #[test]
    fn dither_attached_value() {
        let a = parse(&["prog", "-dtrue"]).unwrap();
        assert_eq!(a.use_dither, Some(true));
        let a = parse(&["prog", "-dfalse"]).unwrap();
        assert_eq!(a.use_dither, Some(false));
    }

    // --- slimproto ---

    #[test]
    fn slimproto_true() {
        let a = parse(&["prog", "-P", "true"]).unwrap();
        assert_eq!(a.enable_slimproto, Some(true));
    }

    #[test]
    fn slimproto_false_long_flag() {
        let a = parse(&["prog", "--slimproto", "false"]).unwrap();
        assert_eq!(a.enable_slimproto, Some(false));
    }

    #[test]
    fn slimproto_no_value_defaults_true() {
        // lexopt only hits the else-branch (default true) when -P is the last arg
        let a = parse(&["prog", "-P"]).unwrap();
        assert_eq!(a.enable_slimproto, Some(true));
    }

    // --- unexpected values are reported, they must not panic ---

    #[test]
    fn unknown_option_with_value_is_an_error() {
        let errs = parse(&["prog", "--sevrer_port=5901"]).unwrap_err();
        assert_eq!(errs.len(), 1, "{errs:?}");
        assert!(errs[0].contains("--sevrer_port"), "{errs:?}");
    }

    #[test]
    fn unknown_option_is_an_error() {
        for args in [
            &["prog", "--sevrer_port", "5901"][..],
            &["prog", "--sevrer_port"],
            &["prog", "-z", "5901"],
        ] {
            let errs = parse(args).unwrap_err();
            assert_eq!(errs.len(), 1, "{errs:?}");
            assert!(errs[0].contains(args[1]), "{errs:?}");
        }
    }

    #[test]
    fn stray_value_is_ignored() {
        let a = parse(&["prog", "stray", "-n"]).unwrap();
        assert_eq!(a.dry_run, Some(true));
    }

    #[test]
    fn serve_only_accepts_an_optional_bool() {
        for (args, expected) in [
            (&["prog", "-x", "-n"][..], true),
            (&["prog", "-xn"], true),
            (&["prog", "-n", "-x"], true),
            (&["prog", "-x", "true", "-n"], true),
            (&["prog", "-x", "false", "-n"], false),
            (&["prog", "-nx", "no"], false),
            (&["prog", "--serve_only", "-n"], true),
            (&["prog", "--serve_only", "0", "-n"], false),
            (&["prog", "--serve_only=false", "-n"], false),
            (&["prog", "--serve_only=yes", "-n"], true),
        ] {
            let a = parse(args).unwrap();
            assert_eq!(a.serve_only, Some(expected), "{args:?}");
            // the next option must not be swallowed
            assert_eq!(a.dry_run, Some(true), "{args:?}");
        }
        assert!(parse(&["prog", "--serve_only=garbage"]).is_err());
    }

    #[test]
    fn missing_value_is_an_error() {
        for option in [
            "-C", "-c", "-p", "-s", "-l", "-i", "-b", "-f", "-o", "-e", "-S", "-v", "-u", "-D",
            "-L", "-R", "-B",
        ] {
            let errs = parse(&["prog", "-n", option]).unwrap_err();
            assert_eq!(errs.len(), 1, "{option}: {errs:?}");
            assert!(errs[0].contains("missing argument"), "{option}: {errs:?}");
            assert!(errs[0].contains(option), "{option}: {errs:?}");
        }
        // these don't need a value
        for option in ["-h", "-n", "-x", "-r", "-d", "-P"] {
            assert!(parse(&["prog", option]).is_ok(), "{option}");
        }
    }

    #[test]
    fn all_options_in_usage_are_known() {
        for (short, long) in [
            ("-h", "--help"),
            ("-n", "--no_run"),
            ("-C", "--configfile"),
            ("-c", "--config_id"),
            ("-p", "--server_port"),
            ("-r", "--auto_resume"),
            ("-s", "--sound_source"),
            ("-l", "--log_level"),
            ("-i", "--ssdp_interval"),
            ("-b", "--bits"),
            ("-f", "--format"),
            ("-o", "--player_ip"),
            ("-e", "--ip_address"),
            ("-S", "--inject_silence"),
            ("-x", "--serve_only"),
            ("-v", "--volume"),
            ("-u", "--upfront_buffer"),
            ("-D", "--latency_reduction"),
            ("-L", "--language"),
            ("-R", "--sample_rate"),
            ("-d", "--dither"),
            ("-B", "--capture_buffer"),
            ("-P", "--slimproto"),
        ] {
            for option in [short, long] {
                // a missing value may be an error, but the option must be known
                let errs = parse(&["prog", option]).err().unwrap_or_default();
                assert!(
                    !errs.iter().any(|e| e.contains("invalid option")),
                    "{option}: {errs:?}"
                );
            }
        }
    }

    #[test]
    fn value_for_flag_without_value_is_an_error() {
        assert!(parse(&["prog", "--help=yes"]).is_err());
        assert!(parse(&["prog", "-n=1"]).is_err());
    }

    #[test]
    fn parsing_continues_after_unexpected_value() {
        let errs = parse(&["prog", "--unknown=1", "-b", "32"]).unwrap_err();
        assert_eq!(errs.len(), 2, "{errs:?}");
    }

    #[test]
    fn config_options_accept_all_spellings() {
        for args in [
            &["prog", "--config_id=foo", "-n"][..],
            &["prog", "--configuration=foo", "-n"],
            &["prog", "--configuration", "foo", "-n"],
        ] {
            let a = parse(args).unwrap();
            assert_eq!(a.config_id.as_deref(), Some("foo"), "{args:?}");
            assert_eq!(a.dry_run, Some(true), "{args:?}");
        }
        for args in [
            &["prog", "--configfile=/tmp/x.toml", "-n"][..],
            &["prog", "--configfile", "/tmp/x.toml", "-n"],
            &["prog", "-C", "/tmp/x.toml", "-n"],
        ] {
            assert_eq!(parse(args).unwrap().dry_run, Some(true), "{args:?}");
        }
    }

    // --- error accumulation ---

    #[test]
    fn multiple_errors_all_reported() {
        let errs = parse(&["prog", "-b", "32", "-v", "200", "-R", "22050"]).unwrap_err();
        assert_eq!(errs.len(), 3, "expected 3 errors, got: {errs:?}");
    }

    // --- combined valid args ---

    #[test]
    fn combined_args() {
        let a = parse(&[
            "prog", "-n", "-b", "24", "-f", "FLAC", "-v", "75", "-p", "5900", "-x",
        ])
        .unwrap();
        assert_eq!(a.dry_run, Some(true));
        assert_eq!(a.bits_per_sample, Some(24));
        assert_eq!(a.streaming_format, Some(StreamingFormat::Flac));
        assert_eq!(a.volume, Some(75));
        assert_eq!(a.server_port, Some(5900));
        assert_eq!(a.serve_only, Some(true));
    }

    // --- long flag aliases ---

    #[test]
    fn long_flags_work() {
        let a = parse(&[
            "prog",
            "--bits_per_sample",
            "16",
            "--volume",
            "10",
            "--server_port",
            "8080",
        ])
        .unwrap();
        assert_eq!(a.bits_per_sample, Some(16));
        assert_eq!(a.volume, Some(10));
        assert_eq!(a.server_port, Some(8080));
    }
}
