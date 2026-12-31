//! Application configuration: serialization/deserialization to/from a TOML file,
//! default values, and runtime config updates.

use crate::{
    enums::streaming::{StreamSize, StreamingFormat},
    globals::statics::{
        CAPTURE_BUFFER_MS, DEFAULT_COLOR_THEME, DEFAULT_WIDGET_SCHEME, SERVER_PORT, STYLES, THEMES,
    },
    utils::i18n::available_languages,
};
use anyhow::{Context, Result};
use lexopt::{Parser, prelude::*};
use log::LevelFilter;
use serde::{Deserialize, Serialize};
use std::{
    f64,
    ffi::OsString,
    fs,
    fs::File,
    io::{BufWriter, ErrorKind, Write},
    path::{Path, PathBuf},
};
use toml::from_str;

const CONFIGFILE: &str = "config{}.toml";
const PKGNAME: &str = env!("CARGO_PKG_NAME");

/// get the default language for a new installation
/// use the base language if region language not present (nl-NL for nl-BE etc...)
fn detect_default_language() -> String {
    let supported = available_languages();
    let locale = sys_locale::get_locale();
    println!("Detected locale: {locale:?}");
    let Some(l) = locale else {
        return "en-US".to_string();
    };
    let language = match_language(&l, &supported);
    println!("Used locale: {language}");
    language
}

/// Pick the best supported language for a system locale:
/// exact match, then Traditional Chinese variants => zh-TW,
/// then the first language with the same base language, then en-US.
fn match_language(locale: &str, supported: &[String]) -> String {
    let find = |pred: &dyn Fn(&str) -> bool| supported.iter().find(|s| pred(s)).cloned();
    find(&|s| s == locale)
        .or_else(|| {
            is_traditional_chinese(locale)
                .then(|| find(&|s| s == "zh-TW"))
                .flatten()
        })
        .or_else(|| {
            let base = locale.get(..2)?;
            find(&|s| s.contains(base))
        })
        .unwrap_or_else(|| "en-US".to_string())
}

/// True for zh-Hant*, and for zh-TW/zh-HK/zh-MO without an explicit script
/// (an explicit script wins: zh-Hans-HK is Simplified Chinese).
fn is_traditional_chinese(locale: &str) -> bool {
    let mut subtags = locale.split(['-', '_']);
    if !subtags
        .next()
        .is_some_and(|lang| lang.eq_ignore_ascii_case("zh"))
    {
        return false;
    }
    subtags.next().is_some_and(|tag| {
        ["Hant", "TW", "HK", "MO"]
            .iter()
            .any(|t| tag.eq_ignore_ascii_case(t))
    })
}

// default values for Serde
struct CfgDefaults {}

impl CfgDefaults {
    fn autoreconnect() -> bool {
        false
    }
    fn enable_slimproto() -> bool {
        true
    }
    fn language() -> Option<String> {
        Some(detect_default_language())
    }
    fn log_level() -> LevelFilter {
        LevelFilter::Info
    }
    fn ssdp_interval_mins() -> f64 {
        10.0
    }
    fn stream_size() -> Option<StreamSize> {
        Some(StreamSize::U64maxNotChunked)
    }
    fn wav_stream_size() -> Option<StreamSize> {
        Some(StreamSize::U32maxNotChunked)
    }
    fn flac_stream_size() -> Option<StreamSize> {
        Some(StreamSize::NoneChunked)
    }
    fn bits_per_sample() -> Option<u16> {
        Some(16)
    }
    fn sample_rate() -> Option<u32> {
        None
    }
    fn use_dither() -> Option<bool> {
        Some(true)
    }
}

/// the configuration struct, read from and saved in config.ini
#[derive(Deserialize, Serialize, Clone, Debug)]
struct Config {
    #[serde(alias = "Configuration")]
    pub configuration: Configuration,
}

#[derive(Deserialize, Serialize, Clone, Debug)]
pub struct Configuration {
    #[serde(alias = "ServerPort", default)]
    pub server_port: Option<u16>,
    #[serde(alias = "AutoResume", default)]
    pub auto_resume: bool,
    #[serde(alias = "SoundCard", default)]
    pub sound_source: Option<String>,
    #[serde(alias = "SoundCardIndex", default)]
    pub sound_source_index: Option<i32>,
    #[serde(alias = "LogLevel", default = "CfgDefaults::log_level")]
    pub log_level: LevelFilter,
    #[serde(
        alias = "SSDPIntervalMins",
        default = "CfgDefaults::ssdp_interval_mins"
    )]
    pub ssdp_interval_mins: f64,
    #[serde(alias = "AutoReconnect", default = "CfgDefaults::autoreconnect")]
    pub auto_reconnect: bool,
    /// Whether to start the SlimProto (squeezelite) UDP discovery
    /// responder at all. Defaults to `true` so upgrading users keep
    /// today's behavior — this is an opt-out, not an opt-in.
    #[serde(alias = "EnableSlimproto", default = "CfgDefaults::enable_slimproto")]
    pub enable_slimproto: bool,
    // removed in 1.8.5 (obsolete)
    #[serde(alias = "DisableChunked", skip, default)]
    _disable_chunked: bool,
    // added in 1.9.9
    #[serde(alias = "LPCMStreamSize", default = "CfgDefaults::stream_size")]
    pub lpcm_stream_size: Option<StreamSize>,
    #[serde(alias = "WAVStreamSize", default = "CfgDefaults::wav_stream_size")]
    pub wav_stream_size: Option<StreamSize>,
    #[serde(alias = "RF64StreamSize", default = "CfgDefaults::stream_size")]
    pub rf64_stream_size: Option<StreamSize>,
    #[serde(alias = "FLACStreamSize", default = "CfgDefaults::flac_stream_size")]
    pub flac_stream_size: Option<StreamSize>,
    // removed in 1.10.8 (obsolete)
    #[serde(alias = "UseWaveFormat", skip, default)]
    _use_wave_format: bool,
    #[serde(alias = "BitsPerSample", default = "CfgDefaults::bits_per_sample")]
    pub bits_per_sample: Option<u16>,
    #[serde(alias = "StreamingFormat", default)]
    pub streaming_format: Option<StreamingFormat>,
    #[serde(alias = "MonitorRms", default)]
    pub monitor_rms: bool,
    #[serde(alias = "CaptureTimeout", default)]
    pub capture_timeout: Option<u32>,
    #[serde(alias = "InjectSilence", default)]
    pub inject_silence: Option<bool>,
    #[serde(alias = "BufferingDelayMSec", default)]
    pub buffering_delay_msec: Option<u32>,
    /// How long to wait, after a renderer connects, before starting to drop
    /// audio to reduce latency — long enough for the renderer's own buffer
    /// to fill and playback to actually start (see `latency_reduction_msec`;
    /// dropping before playback has started would just delay that start).
    #[serde(alias = "LatencyReductionDelayMSec", default)]
    pub latency_reduction_delay_msec: Option<u32>,
    /// Milliseconds of audio to discard, once `latency_reduction_delay_msec`
    /// has elapsed, to reduce the renderer's playback lag. Dropped in whole
    /// incoming capture chunks (see `ChannelStream::write`), so the actual
    /// amount dropped can overshoot this value by up to one chunk.
    #[serde(alias = "LatencyReductionMSec", default)]
    pub latency_reduction_msec: Option<u32>,
    #[serde(alias = "LastRenderer", default)]
    pub last_renderer: Option<String>,
    #[serde(alias = "ActiveRenderers", default)]
    pub active_renderers: Vec<String>,
    #[serde(alias = "HiddenRenderers", default)]
    pub hidden_renderers: Vec<String>,
    #[serde(alias = "LastNetwork", default)]
    pub last_network: Option<String>,
    #[serde(alias = "ConfigDir", default)]
    config_dir: PathBuf,
    #[serde(skip, default)]
    config_path: PathBuf,
    #[serde(alias = "ConfigId", default)]
    pub config_id: Option<String>,
    #[serde(alias = "ReadOnly", default)]
    pub read_only: bool,
    #[serde(alias = "ColorTheme", default)]
    pub color_theme: Option<u8>,
    #[serde(alias = "WidgetScheme", default)]
    pub widget_scheme: Option<u8>,
    #[serde(alias = "Language", default = "CfgDefaults::language")]
    pub language: Option<String>,
    #[serde(alias = "SampleRate", default = "CfgDefaults::sample_rate")]
    pub sample_rate: Option<u32>,
    #[serde(alias = "UseDither", default = "CfgDefaults::use_dither")]
    pub use_dither: Option<bool>,
    /// fixed capture buffer in ms (one of `CAPTURE_BUFFER_MS`), 0 = audio backend default
    #[serde(alias = "CaptureBufferMSec", default)]
    pub capture_buffer_msec: Option<u32>,
}

impl Default for Configuration {
    fn default() -> Self {
        Self::new()
    }
}

impl Configuration {
    #[must_use]
    pub fn new() -> Configuration {
        Configuration {
            server_port: Some(SERVER_PORT),
            auto_resume: false,
            sound_source: None,
            sound_source_index: Some(0),
            log_level: LevelFilter::Info,
            ssdp_interval_mins: 10.0,
            auto_reconnect: false,
            enable_slimproto: true,
            _disable_chunked: true,
            lpcm_stream_size: Some(StreamSize::U64maxNotChunked),
            wav_stream_size: Some(StreamSize::U32maxNotChunked),
            rf64_stream_size: Some(StreamSize::U64maxNotChunked),
            flac_stream_size: Some(StreamSize::NoneChunked),
            _use_wave_format: false,
            bits_per_sample: Some(16),
            streaming_format: Some(StreamingFormat::Lpcm),
            monitor_rms: false,
            capture_timeout: Some(2000),
            inject_silence: Some(false),
            buffering_delay_msec: Some(0),
            latency_reduction_delay_msec: Some(0),
            latency_reduction_msec: Some(0),
            last_renderer: None,
            active_renderers: Vec::new(),
            hidden_renderers: Vec::new(),
            last_network: None,
            config_dir: Self::get_config_dir().unwrap_or_default(),
            config_path: PathBuf::new(),
            config_id: Some(Self::get_config_id()),
            read_only: false,
            color_theme: Some(DEFAULT_COLOR_THEME),
            widget_scheme: Some(DEFAULT_WIDGET_SCHEME),
            language: Some(detect_default_language()),
            sample_rate: None,
            use_dither: Some(true),
            capture_buffer_msec: Some(0),
        }
    }

    /// Returns the log directory — currently the same as `config_dir`.
    #[allow(dead_code)]
    #[must_use]
    pub fn log_dir(&self) -> PathBuf {
        self.config_dir.clone()
    }

    /// Returns the configured `StreamSize` for the given streaming format.
    #[must_use]
    pub fn stream_size_for(&self, format: StreamingFormat) -> Option<StreamSize> {
        match format {
            StreamingFormat::Lpcm => self.lpcm_stream_size,
            StreamingFormat::Wav => self.wav_stream_size,
            StreamingFormat::Rf64 => self.rf64_stream_size,
            StreamingFormat::Flac => self.flac_stream_size,
        }
    }

    /// Sets the `StreamSize` for the given streaming format.
    pub fn set_stream_size_for(&mut self, format: StreamingFormat, size: StreamSize) {
        match format {
            StreamingFormat::Lpcm => self.lpcm_stream_size = Some(size),
            StreamingFormat::Wav => self.wav_stream_size = Some(size),
            StreamingFormat::Rf64 => self.rf64_stream_size = Some(size),
            StreamingFormat::Flac => self.flac_stream_size = Some(size),
        }
    }

    /// Resolves the config path (honouring CLI overrides) and loads it, creating a default file if absent.
    pub fn read_config() -> Result<Configuration> {
        let configfile = Self::choose_config_path()?;
        println!("Loading config from {}", configfile.display());
        Self::read_config_from(&configfile)
    }

    /// Deserialises config from `configfile`, migrating/clamping stale field values and falling back to defaults on parse failure (after backing up the unusable file).
    pub fn read_config_from(configfile: &Path) -> Result<Configuration> {
        // true if there are settings in the file that we are unable to use
        let mut unusable = false;
        let s = fs::read_to_string(configfile).unwrap_or_else(|error| {
            eprintln!("Unable to read config file: {error}");
            unusable = error.kind() != ErrorKind::NotFound;
            String::new()
        });
        let mut config: Config = from_str(&s).unwrap_or_else(|error| {
            eprintln!("Unable to deserialize config: {error}");
            unusable |= !s.trim().is_empty();
            Config {
                configuration: Configuration::new(),
            }
        });
        // a write-protected file is never overwritten, so it needs no backup
        if unusable && !fs::metadata(configfile).is_ok_and(|m| m.permissions().readonly()) {
            match backup_bad_config(configfile) {
                Ok(backup) => eprintln!(
                    "Using default settings, the unusable config was saved as {}",
                    backup.display()
                ),
                Err(e) => {
                    eprintln!("Using default settings, changes will not be saved: {e:#}");
                    config.configuration.read_only = true;
                }
            }
        }
        let mut force_update = false;
        if config.configuration.ssdp_interval_mins > 0.0
            && config.configuration.ssdp_interval_mins < 0.5
        {
            config.configuration.ssdp_interval_mins = 0.5;
            force_update = true;
        }
        // replace missing values from old configs with reasonable defaults
        if config.configuration.server_port.is_none() {
            config.configuration.server_port = Some(SERVER_PORT);
            force_update = true;
        }
        if let Some(16 | 24) = config.configuration.bits_per_sample {
        } else {
            config.configuration.bits_per_sample = Some(16);
            force_update = true;
        }
        if config.configuration.capture_timeout.is_none() {
            config.configuration.capture_timeout = Some(2000);
            force_update = true;
        }
        if config.configuration.inject_silence.is_none() {
            config.configuration.inject_silence = Some(false);
            force_update = true;
        }
        if config.configuration.buffering_delay_msec.is_none() {
            config.configuration.buffering_delay_msec = Some(0);
            force_update = true;
        }
        if config.configuration.latency_reduction_delay_msec.is_none() {
            config.configuration.latency_reduction_delay_msec = Some(0);
            force_update = true;
        }
        if config.configuration.latency_reduction_msec.is_none() {
            config.configuration.latency_reduction_msec = Some(0);
            force_update = true;
        }
        if config.configuration.config_id.is_none() {
            config.configuration.config_id = Some(String::new());
            force_update = true;
        }
        if config.configuration.sound_source_index.is_none() {
            config.configuration.sound_source_index = Some(0);
            force_update = true;
        }
        if !config
            .configuration
            .capture_buffer_msec
            .is_some_and(|ms| CAPTURE_BUFFER_MS.contains(&ms))
        {
            config.configuration.capture_buffer_msec = Some(0);
            force_update = true;
        }
        if !config.configuration.read_only {
            let meta = fs::metadata(configfile);
            if let Ok(meta) = meta {
                config.configuration.read_only = meta.permissions().readonly();
            }
        }
        if let Some(theme) = config.configuration.color_theme
            && theme >= THEMES.len() as u8
        {
            config.configuration.color_theme = None;
            force_update = true;
        }
        if let Some(style) = config.configuration.widget_scheme
            && style >= STYLES.len() as u8
        {
            config.configuration.widget_scheme = None;
            force_update = true;
        }
        config.configuration.config_path = configfile.to_path_buf();
        if force_update && !config.configuration.read_only {
            config
                .configuration
                .update_config_to(configfile)
                .context("failed to update config")?;
        }
        Ok(config.configuration)
    }

    /// Persists the current config to the resolved config path; no-op when `read_only`.
    pub fn update_config(&self) -> Result<()> {
        if !self.config_path.as_os_str().is_empty() {
            self.update_config_to(&self.config_path)
        } else {
            let configfile = Self::choose_config_path()?;
            self.update_config_to(&configfile)
        }
    }

    /// Serialises `self` to `configfile`; silently succeeds (no write) when `read_only` is set.
    pub fn update_config_to(&self, configfile: &Path) -> Result<()> {
        if self.read_only {
            return Ok(());
        }
        let f = File::create(configfile)
            .with_context(|| format!("failed to create config file: {}", configfile.display()))?;
        let conf = Config {
            configuration: self.clone(),
        };
        let s = toml::to_string(&conf).context("failed to serialize config")?;
        let mut w = BufWriter::new(f);
        w.write_all(s.as_bytes())
            .with_context(|| format!("failed to write config file: {}", configfile.display()))?;
        w.flush()
            .with_context(|| format!("failed to flush config file: {}", configfile.display()))?;
        Ok(())
    }

    /// Returns the effective config path: `-C`/`--configfile` arg overrides the standard location; creates the file with defaults if it doesn't exist yet.
    fn choose_config_path() -> Result<PathBuf> {
        let Some(path) = Self::get_arg_config_path() else {
            let configfile = Self::get_config_path(CONFIGFILE)?;
            if !Path::new(&configfile).exists() {
                println!("Creating a new default config {}", configfile.display());
                let configuration = Config {
                    configuration: Configuration::new(),
                };
                let f = File::create(&configfile).with_context(|| {
                    format!("failed to create config file: {}", configfile.display())
                })?;
                let s = toml::to_string(&configuration)
                    .context("failed to serialize default config")?;
                let mut w = BufWriter::new(f);
                println!("New default CONFIG: {s}");
                w.write_all(s.as_bytes()).with_context(|| {
                    format!("failed to write config file: {}", configfile.display())
                })?;
                w.flush().with_context(|| {
                    format!("failed to flush config file: {}", configfile.display())
                })?;
            }
            return Ok(configfile);
        };
        Ok(path)
    }

    /// Returns `~/.swyh-rs[…]`, creating it if absent.
    fn get_config_dir() -> Result<PathBuf> {
        let hd = dirs::home_dir().unwrap_or_default();
        let config_dir = Path::new(&hd).join(".".to_string() + PKGNAME);
        if !Path::new(&config_dir).exists() {
            fs::create_dir_all(&config_dir).with_context(|| {
                format!(
                    "failed to create config directory: {}",
                    config_dir.display()
                )
            })?;
        }
        Ok(config_dir)
    }

    fn get_config_path(filename: &str) -> Result<PathBuf> {
        let id = Self::get_config_id();
        let configfilename = filename.replace("{}", &id);
        let config_dir = Self::get_config_dir()?;
        Ok(Path::new(&config_dir).join(configfilename))
    }

    /// Reads the `-c`/`--config_id`/`--configuration` CLI flag as the config-profile suffix (e.g. `"foo"` → `config_foo.toml`); CLI builds always use `"_cli"` when absent.
    fn get_config_id() -> String {
        let config_id = find_option_value(Parser::from_env(), 'c', &["config_id", "configuration"])
            .and_then(|id| id.into_string().ok())
            .unwrap_or_default();
        #[cfg(feature = "cli")]
        if config_id.is_empty() {
            return "_cli".to_string();
        }
        config_id
    }

    /// Reads the `-C`/`--configfile` CLI flag as a full path override (bypasses the standard config directory entirely).
    fn get_arg_config_path() -> Option<PathBuf> {
        let path = find_option_value(Parser::from_env(), 'C', &["configfile"]).map(PathBuf::from);
        println!("ARG override configfile (-C): {path:?}");
        path
    }
}

/// Returns the value of the first occurrence of an option on the command line.
/// All other options are skipped, including the values attached to them
/// (`--other=value`): validating those is not the config loader's job.
fn find_option_value(mut argparser: Parser, short: char, longs: &[&str]) -> Option<OsString> {
    loop {
        let found = match argparser.next() {
            Ok(Some(Short(c))) => c == short,
            Ok(Some(Long(name))) => longs.contains(&name),
            Ok(Some(Value(_))) => false,
            Ok(None) => return None,
            // the attached value of the option we just skipped
            Err(_) => false,
        };
        if found && let Ok(value) = argparser.value() {
            return Some(value);
        }
    }
}

/// Copies an unusable config file to `<configfile>.bad`, so that saving the
/// defaults that replace it can't destroy the user's settings.
fn backup_bad_config(configfile: &Path) -> Result<PathBuf> {
    let mut backup = configfile.as_os_str().to_owned();
    backup.push(".bad");
    let backup = PathBuf::from(backup);
    fs::copy(configfile, &backup)
        .with_context(|| format!("failed to back up config file to {}", backup.display()))?;
    Ok(backup)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use tempfile::NamedTempFile;

    fn temp_toml(content: &str) -> NamedTempFile {
        let mut f = NamedTempFile::new().unwrap();
        write!(f, "{content}").unwrap();
        f
    }

    #[test]
    fn match_language_exact_base_and_fallback() {
        let supported = available_languages();
        for (locale, expected) in [
            ("nl-NL", "nl-NL"),
            ("nl-BE", "nl-NL"),
            ("fr-CH", "fr-FR"),
            ("en-GB", "en-US"),
            ("de", "de-DE"),
            ("pt-BR", "en-US"),
            ("C", "en-US"),
            ("", "en-US"),
        ] {
            assert_eq!(match_language(locale, &supported), expected, "{locale}");
        }
    }

    #[test]
    fn match_language_chinese_variants() {
        let supported = available_languages();
        for (locale, expected) in [
            ("zh-TW", "zh-TW"),
            ("zh-HK", "zh-TW"),
            ("zh-MO", "zh-TW"),
            ("zh-Hant", "zh-TW"),
            ("zh-Hant-TW", "zh-TW"),
            ("zh-Hant-HK", "zh-TW"),
            ("zh", "zh-CN"),
            ("zh-CN", "zh-CN"),
            ("zh-SG", "zh-CN"),
            ("zh-Hans-CN", "zh-CN"),
            ("zh-Hans-HK", "zh-CN"),
        ] {
            assert_eq!(match_language(locale, &supported), expected, "{locale}");
        }
    }

    #[test]
    fn empty_file_yields_defaults() {
        let f = NamedTempFile::new().unwrap();
        let cfg = Configuration::read_config_from(f.path()).unwrap();
        assert_eq!(cfg.server_port, Some(SERVER_PORT));
        assert_eq!(cfg.bits_per_sample, Some(16));
        assert_eq!(cfg.capture_timeout, Some(2000));
        assert_eq!(cfg.inject_silence, Some(false));
        assert_eq!(cfg.buffering_delay_msec, Some(0));
        assert_eq!(cfg.sound_source_index, Some(0));
    }

    #[test]
    fn round_trip_preserves_values() {
        let f = NamedTempFile::new().unwrap();
        let mut cfg = Configuration::new();
        cfg.server_port = Some(5030);
        cfg.auto_resume = true;
        cfg.ssdp_interval_mins = 5.0;
        cfg.streaming_format = Some(StreamingFormat::Flac);
        cfg.update_config_to(f.path()).unwrap();

        let loaded = Configuration::read_config_from(f.path()).unwrap();
        assert_eq!(loaded.server_port, Some(5030));
        assert!(loaded.auto_resume);
        assert_eq!(loaded.ssdp_interval_mins, 5.0);
        assert_eq!(loaded.streaming_format, Some(StreamingFormat::Flac));
    }

    #[test]
    fn ssdp_interval_clamped_below_minimum() {
        let f = temp_toml("[configuration]\nssdp_interval_mins = 0.1\n");
        let cfg = Configuration::read_config_from(f.path()).unwrap();
        assert_eq!(cfg.ssdp_interval_mins, 0.5);
    }

    #[test]
    fn ssdp_interval_zero_not_clamped() {
        // zero means "disabled", not "too small" — clamp only applies when > 0
        let f = temp_toml("[configuration]\nssdp_interval_mins = 0.0\n");
        let cfg = Configuration::read_config_from(f.path()).unwrap();
        assert_eq!(cfg.ssdp_interval_mins, 0.0);
    }

    #[test]
    fn invalid_bits_per_sample_reset_to_16() {
        let f = temp_toml("[configuration]\nbits_per_sample = 32\n");
        let cfg = Configuration::read_config_from(f.path()).unwrap();
        assert_eq!(cfg.bits_per_sample, Some(16));
    }

    #[test]
    fn valid_bits_per_sample_preserved() {
        for bps in [16u16, 24] {
            let f = temp_toml(&format!("[configuration]\nbits_per_sample = {bps}\n"));
            let cfg = Configuration::read_config_from(f.path()).unwrap();
            assert_eq!(cfg.bits_per_sample, Some(bps), "bps={bps}");
        }
    }

    #[test]
    fn out_of_range_color_theme_reset_to_none() {
        let oob = THEMES.len() as u8; // first value >= len
        let f = temp_toml(&format!("[configuration]\ncolor_theme = {oob}\n"));
        let cfg = Configuration::read_config_from(f.path()).unwrap();
        assert_eq!(cfg.color_theme, None);
    }

    #[test]
    fn valid_color_theme_preserved() {
        let f = temp_toml("[configuration]\ncolor_theme = 0\n");
        let cfg = Configuration::read_config_from(f.path()).unwrap();
        assert_eq!(cfg.color_theme, Some(0));
    }

    #[test]
    fn out_of_range_widget_scheme_reset_to_none() {
        let oob = STYLES.len() as u8; // first value >= len
        let f = temp_toml(&format!("[configuration]\nwidget_scheme = {oob}\n"));
        let cfg = Configuration::read_config_from(f.path()).unwrap();
        assert_eq!(cfg.widget_scheme, None);
    }

    #[test]
    fn valid_widget_scheme_preserved() {
        let f = temp_toml("[configuration]\nwidget_scheme = 0\n");
        let cfg = Configuration::read_config_from(f.path()).unwrap();
        assert_eq!(cfg.widget_scheme, Some(0));
    }

    #[test]
    fn missing_capture_buffer_defaults_to_zero() {
        let f = temp_toml("[configuration]\n");
        let cfg = Configuration::read_config_from(f.path()).unwrap();
        assert_eq!(cfg.capture_buffer_msec, Some(0));
    }

    #[test]
    fn valid_capture_buffer_preserved() {
        for &ms in CAPTURE_BUFFER_MS {
            let f = temp_toml(&format!("[configuration]\ncapture_buffer_msec = {ms}\n"));
            let cfg = Configuration::read_config_from(f.path()).unwrap();
            assert_eq!(cfg.capture_buffer_msec, Some(ms), "ms={ms}");
        }
    }

    #[test]
    fn invalid_capture_buffer_reset_to_zero() {
        let f = temp_toml("[configuration]\ncapture_buffer_msec = 33\n");
        let cfg = Configuration::read_config_from(f.path()).unwrap();
        assert_eq!(cfg.capture_buffer_msec, Some(0));
    }

    #[test]
    fn legacy_pascal_case_aliases_deserialize() {
        let f = temp_toml(
            "[Configuration]\nServerPort = 5030\nAutoResume = true\nLogLevel = \"Debug\"\n",
        );
        let cfg = Configuration::read_config_from(f.path()).unwrap();
        assert_eq!(cfg.server_port, Some(5030));
        assert!(cfg.auto_resume);
        assert_eq!(cfg.log_level, LevelFilter::Debug);
    }

    #[test]
    fn missing_optional_fields_get_defaults() {
        let f = temp_toml("[configuration]\n");
        let cfg = Configuration::read_config_from(f.path()).unwrap();
        assert_eq!(cfg.server_port, Some(SERVER_PORT));
        assert_eq!(cfg.capture_timeout, Some(2000));
        assert_eq!(cfg.inject_silence, Some(false));
        assert_eq!(cfg.buffering_delay_msec, Some(0));
        assert_eq!(cfg.sound_source_index, Some(0));
        assert_eq!(cfg.latency_reduction_delay_msec, Some(0));
        assert_eq!(cfg.latency_reduction_msec, Some(0));
        assert_eq!(cfg.config_id, Some(String::new()));
    }

    #[test]
    fn malformed_config_falls_back_to_defaults() {
        // server_port expects an integer; a string value makes the whole
        // [configuration] table fail to deserialize, so read_config_from
        // should discard it entirely and fall back to Configuration::new().
        let bad = "[configuration]\nserver_port = \"not-a-port\"\n";
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        fs::write(&path, bad).unwrap();
        let cfg = Configuration::read_config_from(&path).unwrap();
        assert_eq!(cfg.server_port, Some(SERVER_PORT));
        assert_eq!(cfg.bits_per_sample, Some(16));
        assert_eq!(cfg.capture_timeout, Some(2000));
        assert_eq!(cfg.sound_source_index, Some(0));
    }

    #[test]
    fn unusable_config_is_backed_up_before_defaults_are_saved() {
        // a TOML syntax error, and a file that isn't valid UTF-8
        for bad in [
            &b"[configuration]\nserver_port = 5999\noops\n"[..],
            &b"[configuration]\nlast_network = \"\xff\"\n"[..],
        ] {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("config.toml");
            fs::write(&path, bad).unwrap();
            let cfg = Configuration::read_config_from(&path).unwrap();
            assert!(!cfg.read_only);
            cfg.update_config_to(&path).unwrap();
            assert_eq!(fs::read(dir.path().join("config.toml.bad")).unwrap(), bad);
        }
    }

    #[test]
    fn unusable_config_is_not_overwritten_when_backup_fails() {
        let bad = "not toml";
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        fs::write(&path, bad).unwrap();
        // a directory in the way makes the backup fail
        fs::create_dir(dir.path().join("config.toml.bad")).unwrap();
        let cfg = Configuration::read_config_from(&path).unwrap();
        assert!(cfg.read_only);
        cfg.update_config_to(&path).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), bad);
    }

    #[test]
    fn missing_empty_or_valid_config_is_not_backed_up() {
        for content in [None, Some(""), Some("[configuration]\n")] {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("config.toml");
            if let Some(content) = content {
                fs::write(&path, content).unwrap();
            }
            let cfg = Configuration::read_config_from(&path).unwrap();
            assert!(!cfg.read_only, "{content:?}");
            assert!(!dir.path().join("config.toml.bad").exists(), "{content:?}");
        }
    }

    #[test]
    fn find_option_value_accepts_all_spellings() {
        let find = |args: &[&str]| {
            find_option_value(
                Parser::from_iter(args),
                'c',
                &["config_id", "configuration"],
            )
        };
        let foo = Some(OsString::from("foo"));
        assert_eq!(find(&["prog", "-c", "foo"]), foo);
        assert_eq!(find(&["prog", "--config_id", "foo"]), foo);
        assert_eq!(find(&["prog", "--config_id=foo"]), foo);
        assert_eq!(find(&["prog", "--configuration", "foo"]), foo);
        assert_eq!(find(&["prog", "--configuration=foo"]), foo);
        // options with an attached value used to abort the scan
        assert_eq!(find(&["prog", "--server_port=5901", "-c", "foo"]), foo);
        assert_eq!(find(&["prog", "-p=5901", "-c", "foo"]), foo);
        // -C is a different option
        assert_eq!(find(&["prog", "-C", "foo"]), None);
        assert_eq!(find(&["prog", "-c"]), None);
        assert_eq!(find(&["prog"]), None);
    }

    #[test]
    fn missing_fields_are_persisted_to_disk() {
        let f = temp_toml("[configuration]\n");
        let _cfg = Configuration::read_config_from(f.path()).unwrap();
        let written = fs::read_to_string(f.path()).unwrap();
        assert!(written.contains("capture_timeout = 2000"), "{written}");
        assert!(written.contains("buffering_delay_msec = 0"), "{written}");
        assert!(written.contains("sound_source_index = 0"), "{written}");
    }

    #[test]
    fn stream_size_for_reads_matching_field() {
        let mut cfg = Configuration::new();
        cfg.lpcm_stream_size = Some(StreamSize::U64maxNotChunked);
        cfg.wav_stream_size = Some(StreamSize::U32maxNotChunked);
        cfg.rf64_stream_size = Some(StreamSize::NoneChunked);
        cfg.flac_stream_size = Some(StreamSize::U32maxNotChunked);
        assert_eq!(
            cfg.stream_size_for(StreamingFormat::Lpcm),
            Some(StreamSize::U64maxNotChunked)
        );
        assert_eq!(
            cfg.stream_size_for(StreamingFormat::Wav),
            Some(StreamSize::U32maxNotChunked)
        );
        assert_eq!(
            cfg.stream_size_for(StreamingFormat::Rf64),
            Some(StreamSize::NoneChunked)
        );
        assert_eq!(
            cfg.stream_size_for(StreamingFormat::Flac),
            Some(StreamSize::U32maxNotChunked)
        );
    }

    #[test]
    fn set_stream_size_for_updates_matching_field() {
        let mut cfg = Configuration::new();
        cfg.set_stream_size_for(StreamingFormat::Lpcm, StreamSize::NoneChunked);
        cfg.set_stream_size_for(StreamingFormat::Wav, StreamSize::NoneChunked);
        cfg.set_stream_size_for(StreamingFormat::Rf64, StreamSize::NoneChunked);
        cfg.set_stream_size_for(StreamingFormat::Flac, StreamSize::U64maxNotChunked);
        assert_eq!(cfg.lpcm_stream_size, Some(StreamSize::NoneChunked));
        assert_eq!(cfg.wav_stream_size, Some(StreamSize::NoneChunked));
        assert_eq!(cfg.rf64_stream_size, Some(StreamSize::NoneChunked));
        assert_eq!(cfg.flac_stream_size, Some(StreamSize::U64maxNotChunked));
    }
}
