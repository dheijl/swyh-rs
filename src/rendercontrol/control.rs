//! [`Renderer`]'s full `impl` block: construction/setup (`new`, `parse_url`)
//! plus SOAP-based play/stop/volume control, driving both the OpenHome
//! Playlist and UPnP AVTransport protocols.

#[cfg(feature = "gui")]
use super::types::RendUI;
use super::types::{Controller, Renderer, StreamInfo, SupportedProtocols};
use crate::{
    enums::{
        messages::MessageType,
        streaming::{BitDepth, StreamingFormat},
    },
    fl,
    globals::statics::{APP_VERSION, THREAD_STACK, get_msgchannel},
    utils::ui_logger::{LogCategory, ui_log},
};
use anyhow::{Context as _, bail};
use ecow::{EcoString, eco_format};
use figura::{Context, Template, Value};
#[cfg(feature = "gui")]
use fltk::app;
use fluent_uri::Uri;
use log::{debug, error};
use std::{
    net::IpAddr,
    sync::{
        Arc, LazyLock,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::Duration,
};
use xml::reader::{EventReader, XmlEvent};

/// a Figura Template with Curly Braces as delimiter
type CbTemplate = Template<'{', '}'>;

/// OH insert playlist template
static OH_INSERT_PL_TEMPLATE: &str = "\
<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
<s:Envelope s:encodingStyle=\"http://schemas.xmlsoap.org/soap/encoding/\" \
xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\">\
<s:Body>\
<u:Insert xmlns:u=\"urn:av-openhome-org:service:Playlist:1\">\
<AfterId>0</AfterId>\
<Uri>{server_uri}</Uri>\
<Metadata>{didl_data}</Metadata>\
</u:Insert>\
</s:Body>\
</s:Envelope>";

/// AV `SetTransportURI` template
static AV_SET_TRANSPORT_URI_TEMPLATE: &str = "\
<?xml version=\"1.0\" encoding=\"utf-8\"?>\
<s:Envelope xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\" \
s:encodingStyle=\"http://schemas.xmlsoap.org/soap/encoding/\">\
<s:Body>\
<u:SetAVTransportURI xmlns:u=\"urn:schemas-upnp-org:service:AVTransport:1\">\
<InstanceID>0</InstanceID>\
<CurrentURI>{server_uri}</CurrentURI>\
<CurrentURIMetaData>{didl_data}</CurrentURIMetaData>\
</u:SetAVTransportURI>\
</s:Body>\
</s:Envelope>";

/// didl protocolinfo
/// rf64 seems to work with L16, do we need a specific one?
static L16_PROT_INFO: &str = "http-get:*:audio/L16;rate={sample_rate};channels=2:DLNA.ORG_PN=LPCM";
static L24_PROT_INFO: &str = "http-get:*:audio/L24;rate={sample_rate};channels=2:DLNA.ORG_PN=LPCM";
static WAV_PROT_INFO: &str = "http-get:*:audio/wav:DLNA.ORG_PN=WAV;DLNA.ORG_OP=01;DLNA.ORG_CI=0;\
    DLNA.ORG_FLAGS=03700000000000000000000000000000";
static FLAC_PROT_INFO: &str = "http-get:*:audio/flac:DLNA.ORG_PN=FLAC;DLNA.ORG_OP=01;DLNA.ORG_CI=0;\
    DLNA.ORG_FLAGS=01700000000000000000000000000000";

/// didl metadata template
static DIDL_TEMPLATE: &str = "\
<DIDL-Lite xmlns=\"urn:schemas-upnp-org:metadata-1-0/DIDL-Lite/\" \
xmlns:dc=\"http://purl.org/dc/elements/1.1/\" \
xmlns:upnp=\"urn:schemas-upnp-org:metadata-1-0/upnp/\">\
<item id=\"1\" parentID=\"0\" restricted=\"0\">\
<dc:title>swyh-rs</dc:title>\
<res bitsPerSample=\"{bits_per_sample}\" \
nrAudioChannels=\"2\" \
sampleFrequency=\"{sample_rate}\" \
protocolInfo=\"{didl_prot_info}\" \
duration=\"{duration}\" >{server_uri}</res>\
<upnp:class>object.item.audioItem.musicTrack</upnp:class>\
</item>\
</DIDL-Lite>";

/// OH play playlist template
static OH_PLAY_PL_TEMPLATE: &str = "\
<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
<s:Envelope s:encodingStyle=\"http://schemas.xmlsoap.org/soap/encoding/\" \
xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\">\
<s:Body>\
<u:Play xmlns:u=\"urn:av-openhome-org:service:Playlist:1\"/>\
</s:Body>\
</s:Envelope>";

/// AV Play template
static AV_PLAY_TEMPLATE: &str = "\
<?xml version=\"1.0\" encoding=\"utf-8\"?>\
<s:Envelope s:encodingStyle=\"http://schemas.xmlsoap.org/soap/encoding/\" \
xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\">\
<s:Body>\
<u:Play xmlns:u=\"urn:schemas-upnp-org:service:AVTransport:1\">\
<InstanceID>0</InstanceID>\
<Speed>1</Speed>\
</u:Play>\
</s:Body>\
</s:Envelope>";

/// OH delete playlist template
static OH_DELETE_PL_TEMPLATE: &str = "\
<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
<s:Envelope s:encodingStyle=\"http://schemas.xmlsoap.org/soap/encoding/\" \
xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\">\
<s:Body>\
<u:DeleteAll xmlns:u=\"urn:av-openhome-org:service:Playlist:1\"/>\
</s:Body>\
</s:Envelope>";

/// AV Stop play template
static AV_STOP_PLAY_TEMPLATE: &str = "\
<?xml version=\"1.0\" encoding=\"utf-8\"?>\
<s:Envelope s:encodingStyle=\"http://schemas.xmlsoap.org/soap/encoding/\" \
xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\">\
<s:Body>\
<u:Stop xmlns:u=\"urn:schemas-upnp-org:service:AVTransport:1\">\
<InstanceID>0</InstanceID>\
</u:Stop>\
</s:Body>\
</s:Envelope>";

/// OH get transport state template
static OH_TRANSPORT_STATE_TEMPLATE: &str = "\
<?xml version=\"1.0\" encoding=\"utf-8\"?>\
<s:Envelope s:encodingStyle=\"http://schemas.xmlsoap.org/soap/encoding/\" \
xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\">\
<s:Body>\
<u:TransportState xmlns:u=\"urn:av-openhome-org:service:Playlist:1\"/>\
</s:Body>\
</s:Envelope>";

/// AV get transport state template
static AV_TRANSPORT_INFO_TEMPLATE: &str = "\
<?xml version=\"1.0\" encoding=\"utf-8\"?>\
<s:Envelope s:encodingStyle=\"http://schemas.xmlsoap.org/soap/encoding/\" \
xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\">\
<s:Body>\
<u:GetTransportInfo xmlns:u=\"urn:schemas-upnp-org:service:AVTransport:1\">\
<InstanceID>0</InstanceID>\
</u:GetTransportInfo>\
</s:Body>\
</s:Envelope>";

/// OH get volume template, uses Volume service
static OH_GET_VOL_TEMPLATE: &str = "\
<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
<s:Envelope s:encodingStyle=\"http://schemas.xmlsoap.org/soap/encoding/\" \
xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\">\
<s:Body>\
<u:Volume xmlns:u=\"urn:av-openhome-org:service:Volume:1\">\
</u:Volume>\
</s:Body>\
</s:Envelope>";

/// OH set volume template, uses Volume service
static OH_SET_VOL_TEMPLATE: &str = "\
<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
<s:Envelope s:encodingStyle=\"http://schemas.xmlsoap.org/soap/encoding/\" \
xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\">\
<s:Body>\
<u:SetVolume xmlns:u=\"urn:av-openhome-org:service:SetVolume:1\">\
<Value>{volume}</Value>\
</u:SetVolume>\
</s:Body>\
</s:Envelope>";

/// AV get Volume template, uses `RenderingControl` service
static AV_GET_VOL_TEMPLATE: &str = "\
<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
<s:Envelope s:encodingStyle=\"http://schemas.xmlsoap.org/soap/encoding/\" \
xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\">\
<s:Body>\
<u:GetVolume xmlns:u=\"urn:schemas-upnp-org:service:RenderingControl:1\">\
<InstanceID>0</InstanceID>\
<Channel>Master</Channel>\
</u:GetVolume>\
</s:Body>\
</s:Envelope>";

/// AV set Volume template, uses `RenderingControl` service
static AV_SET_VOL_TEMPLATE: &str = "\
<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
<s:Envelope s:encodingStyle=\"http://schemas.xmlsoap.org/soap/encoding/\" \
xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\">\
<s:Body>\
<u:SetVolume xmlns:u=\"urn:schemas-upnp-org:service:RenderingControl:1\">\
<InstanceID>0</InstanceID>\
<Channel>Master</Channel>\
<DesiredVolume>{volume}</DesiredVolume>\
</u:SetVolume>\
</s:Body>\
</s:Envelope>";

/// Compiled figura templates, shared across threads.
/// `Template` is `Send + Sync` as of figura 3.0, so these can live in one
/// process-wide static instead of being recompiled per thread-local.
struct CompiledTemplates {
    flac_prot: CbTemplate,
    wav_prot: CbTemplate,
    l16_prot: CbTemplate,
    l24_prot: CbTemplate,
    didl: CbTemplate,
    oh_insert_pl: CbTemplate,
    av_set_transport_uri: CbTemplate,
}

/// Compiled once, on first use, and shared by all threads.
static TEMPLATES: LazyLock<CompiledTemplates> = LazyLock::new(|| {
    debug!("Compiling figura HTTP templates");
    CompiledTemplates {
        flac_prot: CbTemplate::compile(htmlescape::encode_minimal(FLAC_PROT_INFO))
            .expect("static FLAC prot info template is invalid"),
        wav_prot: CbTemplate::compile(htmlescape::encode_minimal(WAV_PROT_INFO))
            .expect("static WAV prot info template is invalid"),
        l16_prot: CbTemplate::compile(htmlescape::encode_minimal(L16_PROT_INFO))
            .expect("static L16 prot info template is invalid"),
        l24_prot: CbTemplate::compile(htmlescape::encode_minimal(L24_PROT_INFO))
            .expect("static L24 prot info template is invalid"),
        didl: CbTemplate::compile(htmlescape::encode_minimal(DIDL_TEMPLATE))
            .expect("static DIDL template is invalid"),
        oh_insert_pl: CbTemplate::compile(OH_INSERT_PL_TEMPLATE)
            .expect("static OH insert playlist template is invalid"),
        av_set_transport_uri: CbTemplate::compile(AV_SET_TRANSPORT_URI_TEMPLATE)
            .expect("static AV set transport URI template is invalid"),
    }
});

/// `soap_request` - send a SOAP message to a renderer over `agent`
///
/// Free function (not a `Renderer`/`Controller` method) since it only ever
/// needs the `ureq::Agent`, and both types need to call it.
///
/// Errors are logged here, so a caller that doesn't care can just ignore them.
fn soap_request(
    agent: &ureq::Agent,
    url: &str,
    soap_action: &str,
    body: &str,
) -> Result<String, ureq::Error> {
    debug!("url: {url},\r\n=>SOAP Action: {soap_action},\r\n=>SOAP xml: \r\n{body}");
    match agent
        .post(url)
        .header("User-Agent", format!("swyh-rs/{APP_VERSION}"))
        .header("Accept", "*/*")
        .header("SOAPAction", format!("\"{soap_action}\""))
        .header("Content-Type", "text/xml; charset=\"utf-8\"")
        .send(body)
    {
        Ok(mut resp) => {
            let xml = resp
                .body_mut()
                .with_config()
                .limit(2 * 1024 * 1024)
                .read_to_string()
                .unwrap_or_default();
            debug!("<=SOAP response: {xml}\r\n");
            Ok(xml)
        }
        Err(e) => {
            error!("<= SOAP POST error: {e}\r\n");
            Err(e)
        }
    }
}

/// Fail only if the renderer could not be reached or did not respond.
///
/// If it did respond, even with an HTTP error status or with a malformed
/// response, it may still start playing, so that is not considered a failure
/// (`soap_request` has already logged it).
fn check_reached(response: Result<String, ureq::Error>, request: &str) -> anyhow::Result<()> {
    match response {
        Err(
            e @ (ureq::Error::Io(_)
            | ureq::Error::Timeout(_)
            | ureq::Error::HostNotFound
            | ureq::Error::ConnectionFailed
            | ureq::Error::BadUri(_)),
        ) => Err(e).with_context(|| format!("{request} request failed")),
        _ => Ok(()),
    }
}

/// What to do when the stream to a renderer has ended
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StreamEndedAction {
    /// it has already started streaming again, e.g. Bubble/Nest Audio OpenHome
    KeepPlaying,
    /// start playing again, unless it is paused (see [`Renderer::may_resume`])
    Resume,
    /// it is no longer playing
    Stop,
}

/// Decide what to do when the stream to a renderer has ended.
/// `switched_on` is false if the user has stopped the renderer.
pub fn after_stream_end(
    still_streaming: bool,
    auto_resume: bool,
    switched_on: bool,
) -> StreamEndedAction {
    if still_streaming {
        StreamEndedAction::KeepPlaying
    } else if auto_resume && switched_on {
        StreamEndedAction::Resume
    } else {
        StreamEndedAction::Stop
    }
}

/// extract the transport state from an AV `GetTransportInfo` or OH `TransportState` response
fn parse_transport_state(xml: &str) -> Option<String> {
    let mut in_state = false;
    for e in EventReader::new(xml.as_bytes()) {
        match e.ok()? {
            XmlEvent::StartElement { name, .. } => {
                in_state = matches!(name.local_name.as_str(), "CurrentTransportState" | "Value");
            }
            XmlEvent::EndElement { .. } => in_state = false,
            XmlEvent::Characters(value) if in_state => return Some(value.trim().to_string()),
            _ => {}
        }
    }
    None
}

/// is this the AV (`PAUSED_PLAYBACK`) or OH (`Paused`) transport state of a paused renderer?
fn is_paused_state(state: &str) -> bool {
    state.eq_ignore_ascii_case("PAUSED_PLAYBACK") || state.eq_ignore_ascii_case("Paused")
}

impl Renderer {
    pub(super) fn new(agent: &ureq::Agent) -> Renderer {
        Renderer {
            player_index: 0,
            dev_model: EcoString::new(),
            dev_url: EcoString::new(),
            dev_type: EcoString::new(),
            oh_control_url: EcoString::new(),
            av_control_url: EcoString::new(),
            oh_volume_url: EcoString::new(),
            av_volume_url: EcoString::new(),
            volume: -1,
            location: EcoString::new(),
            services: Vec::with_capacity(8),
            playing: Arc::new(AtomicBool::new(false)),
            #[cfg(feature = "gui")]
            rend_ui: RendUI::default(),
            controller: Arc::new(Controller {
                dev_name: String::new(),
                host: String::new(),
                port: 0,
                remote_addr: EcoString::new(),
                oh_control_full_url: String::new(),
                av_control_full_url: String::new(),
                oh_volume_full_url: String::new(),
                av_volume_full_url: String::new(),
                supported_protocols: SupportedProtocols::default(),
                agent: agent.clone(),
            }),
            play_pending: Arc::new(AtomicBool::new(false)),
        }
    }

    /// Set the discovery-derived location and remote address, falling back to
    /// a `dev_url` built from the SSDP location for renderers with an absent
    /// or bad `URLBase` (e.g. Yamaha WXAD-10 reports a wrong port).
    pub(super) fn set_location(&mut self, location: &str, remote_ip: IpAddr) {
        self.location = location.into();
        Arc::make_mut(&mut self.controller).remote_addr = eco_format!("{remote_ip}");
        if self.dev_url.is_empty() || !location.contains(self.dev_url.as_str()) {
            let mut url_base = location;
            if let Some(stripped) = url_base.strip_prefix("http://") {
                url_base = stripped;
            }
            if let Some(pos) = url_base.find('/')
                && pos > 0
            {
                url_base = &url_base[..pos];
            }
            self.dev_url = eco_format!("http://{url_base}/");
        }
    }

    /// extract host and port from device url
    pub(super) fn parse_url(&mut self) {
        let (host, port) = match Uri::parse(self.dev_url.as_str()) {
            Ok(url) => url
                .authority()
                .map(|auth| {
                    let host = auth.host().to_string();
                    let port = auth
                        .port()
                        .and_then(|p| p.as_str().parse::<u16>().ok())
                        .unwrap_or(0);
                    (host, port)
                })
                .unwrap_or_else(|| ("0.0.0.0".to_string(), 0)),
            Err(e) => {
                ui_log(
                    LogCategory::Info,
                    &format!(
                        "parse_url(): Error '{e}' while parsing base url '{}'",
                        self.dev_url
                    ),
                );
                ("0.0.0.0".to_string(), 0)
            }
        };
        // compose and cache the absolute URLs here for later reuse
        let oh_control_full_url = format!("http://{host}:{port}{}", self.oh_control_url);
        let av_control_full_url = format!("http://{host}:{port}{}", self.av_control_url);
        let oh_volume_full_url = format!("http://{host}:{port}{}", self.oh_volume_url);
        let av_volume_full_url = format!("http://{host}:{port}{}", self.av_volume_url);
        let c = Arc::make_mut(&mut self.controller);
        c.oh_control_full_url = oh_control_full_url;
        c.av_control_full_url = av_control_full_url;
        c.oh_volume_full_url = oh_volume_full_url;
        c.av_volume_full_url = av_volume_full_url;
        c.host = host;
        c.port = port;
    }

    /// get volume
    pub fn get_volume(&mut self) -> i32 {
        self.volume = self.controller.get_volume();
        self.volume
    }

    /// Runs synchronously on the calling thread and blocks on the SOAP
    /// round-trip; use [`Renderer::spawn_set_volume`] to run this off the
    /// caller's thread (e.g. the FLTK UI thread) instead.
    pub fn set_volume(&mut self, vol: i32) {
        self.volume = vol;
        self.controller.set_volume(vol);
    }

    /// Set the volume on this renderer on a background thread, mirroring
    /// [`Renderer::spawn_play`]/[`Renderer::spawn_stop_play`] so an
    /// interactive volume-slider drag (an FLTK callback) never blocks its
    /// caller on the SOAP round-trip either. Fire-and-forget: `ui_log`
    /// inside `Controller` already forwards success/failure to the UI over
    /// the message channel, so there's no result to deliver back here.
    pub fn spawn_set_volume(&mut self, vol: i32) {
        self.volume = vol;
        let handler = self.controller.clone();
        let spawned = thread::Builder::new()
            .name("renderer_set_volume".into())
            .stack_size(THREAD_STACK)
            .spawn(move || handler.set_volume(vol));
        if let Err(e) = spawned {
            ui_log(
                LogCategory::Error,
                &format!("set_volume: failed to spawn volume thread: {e}"),
            );
        }
    }

    /// play - start play on this renderer, using Openhome if present, else `AvTransport` (if present)
    ///
    /// Runs synchronously on the calling thread and blocks on the SOAP
    /// round-trips; use [`Renderer::spawn_play`] to run this off the caller's
    /// thread (e.g. the FLTK UI thread) instead.
    pub fn play(&mut self, local_addr: IpAddr, streaminfo: StreamInfo) -> anyhow::Result<()> {
        self.controller.play(local_addr, streaminfo)
    }

    /// `stop_play` - stop playing on this renderer (`OpenHome` or `AvTransport`)
    pub fn stop_play(&mut self) {
        self.controller.stop_play();
    }

    /// Start playing on this renderer on a background thread, so the caller
    /// is never blocked on the renderer's SOAP round-trips. A play already in
    /// flight for this renderer (tracked via `play_pending`, shared across
    /// every clone made from the same discovered instance) makes this a
    /// no-op, so overlapping calls (e.g. a double click racing an
    /// auto-resume) can't interleave `stop`/`SetTransportURI`/`Play` requests
    /// against the same physical device. The outcome is delivered back on
    /// the UI thread as `MessageType::PlayResult`.
    pub fn spawn_play(&self, local_addr: IpAddr, streaminfo: StreamInfo) {
        self.spawn_play_thread(local_addr, streaminfo, false);
    }

    /// [`Renderer::spawn_play`] for auto-resume: if the renderer turns out to
    /// be paused it is left alone, and `MessageType::ResumeSkipped` is sent
    /// instead of `MessageType::PlayResult`.
    pub fn spawn_resume(&self, local_addr: IpAddr, streaminfo: StreamInfo) {
        self.spawn_play_thread(local_addr, streaminfo, true);
    }

    /// May auto-resume start playing on this renderer again? Only `false` (and
    /// logged) if the renderer reports that it is paused: pausing may end the
    /// stream, and the renderer must not start playing again by itself then.
    ///
    /// Blocks on a SOAP round-trip.
    pub fn may_resume(&self) -> bool {
        self.controller.may_resume()
    }

    fn spawn_play_thread(&self, local_addr: IpAddr, streaminfo: StreamInfo, is_resume: bool) {
        if self
            .play_pending
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            ui_log(
                LogCategory::Info,
                &format!(
                    "play: {} already starting, ignoring",
                    self.controller.dev_name
                ),
            );
            return;
        }
        let handler = self.controller.clone();
        let pending = self.play_pending.clone();
        let spawned = thread::Builder::new()
            .name("renderer_play".into())
            .stack_size(THREAD_STACK)
            .spawn(move || {
                let msg = if is_resume && !handler.may_resume() {
                    MessageType::ResumeSkipped(handler.remote_addr.clone())
                } else {
                    let result = handler.play(local_addr, streaminfo);
                    MessageType::PlayResult(PlayOutcome {
                        remote_addr: handler.remote_addr.clone(),
                        result: result.map_err(|e| format!("{e:#}")),
                    })
                };
                pending.store(false, Ordering::Release);
                let _ = get_msgchannel().0.send(msg);
                #[cfg(feature = "gui")]
                app::awake();
            });
        if let Err(e) = spawned {
            self.play_pending.store(false, Ordering::Release);
            ui_log(
                LogCategory::Error,
                &format!("play: failed to spawn play thread: {e}"),
            );
        }
    }

    /// Stop playing on this renderer on a background thread, mirroring
    /// [`Renderer::spawn_play`] so an interactive stop (e.g. the FLTK button
    /// callback) never blocks its caller on the SOAP round-trips either.
    /// Shares `play_pending` with `spawn_play`, so a stop can't race a play
    /// already in flight for this renderer (or vice versa) and is ignored
    /// (as a no-op) if one is.
    ///
    /// For shutdown paths that must guarantee the stop was actually sent
    /// before the process exits, use the synchronous [`Renderer::stop_play`]
    /// instead.
    pub fn spawn_stop_play(&self) {
        if self
            .play_pending
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            ui_log(
                LogCategory::Info,
                &format!("stop_play: {} busy, ignoring", self.controller.dev_name),
            );
            return;
        }
        let handler = self.controller.clone();
        let pending = self.play_pending.clone();
        let spawned = thread::Builder::new()
            .name("renderer_stop".into())
            .stack_size(THREAD_STACK)
            .spawn(move || {
                handler.stop_play();
                pending.store(false, Ordering::Release);
            });
        if let Err(e) = spawned {
            self.play_pending.store(false, Ordering::Release);
            ui_log(
                LogCategory::Error,
                &format!("stop_play: failed to spawn stop thread: {e}"),
            );
        }
    }
}

/// Outcome of a `play()` attempt kicked off on a background thread by
/// [`Renderer::spawn_play`], delivered back to the UI thread via
/// `MessageType::PlayResult` once the SOAP round-trips finish.
#[derive(Debug, Clone)]
pub struct PlayOutcome {
    pub remote_addr: EcoString,
    /// the error is already formatted, as `anyhow::Error` can't be cloned
    pub result: Result<(), String>,
}

/// [`Controller`]'s `impl` block: `Renderer::play`/`Renderer::stop_play`/
/// `Renderer::get_volume`/`Renderer::set_volume` all delegate to the methods
/// here (directly, or via [`Renderer::spawn_play`],
/// [`Renderer::spawn_stop_play`], [`Renderer::spawn_set_volume`] on a
/// background thread), so there's a single implementation of the
/// play/stop/volume logic for both the synchronous and backgrounded paths.
impl Controller {
    /// play - start play on this renderer, using Openhome if present, else `AvTransport` (if present)
    fn play(&self, local_addr: IpAddr, streaminfo: StreamInfo) -> anyhow::Result<()> {
        // do we support this protocol?
        if !self.supported_protocols.is_valid() {
            bail!("no supported renderer protocol found");
        }
        // build the hashmap with the formatting vars for the OH and AV play templates
        let mut fmt_vars = Context::default();
        let addr = format!("{local_addr}:{}", streaminfo.server_port);
        let streaming_url = format!("http://{addr}/stream/swyh.{}", streaminfo.streaming_format);
        fmt_vars.insert("server_uri", Value::owned_str(streaming_url));
        fmt_vars.insert(
            "bits_per_sample",
            Value::Int(streaminfo.bits_per_sample as i64),
        );
        fmt_vars.insert("sample_rate", Value::Int(streaminfo.sample_rate.into()));
        fmt_vars.insert("duration", Value::static_str("00:00:00"));
        let didl_tmpl = match streaminfo.streaming_format {
            StreamingFormat::Flac => TEMPLATES.flac_prot.format(&fmt_vars),
            StreamingFormat::Rf64 | StreamingFormat::Wav => TEMPLATES.wav_prot.format(&fmt_vars),
            StreamingFormat::Lpcm => match streaminfo.bits_per_sample {
                BitDepth::Bits16 => TEMPLATES.l16_prot.format(&fmt_vars),
                BitDepth::Bits24 => TEMPLATES.l24_prot.format(&fmt_vars),
            },
        };
        let didl_prot = didl_tmpl.context("error formatting the DIDL protocol info")?;
        fmt_vars.insert("didl_prot_info", Value::owned_str(didl_prot));
        let formatted_didl = TEMPLATES
            .didl
            .format(&fmt_vars)
            .context("error formatting the DIDL data")?;
        fmt_vars.insert("didl_data", Value::owned_str(formatted_didl));
        // now send the start playing commands
        if self.supported_protocols.openhome {
            ui_log(
                LogCategory::Info,
                &format!(
                    "OH Start playing on {} host={} port={} from {local_addr} using OH Playlist",
                    self.dev_name, self.host, self.port
                ),
            );
            self.oh_play(&fmt_vars)
        } else if self.supported_protocols.avtransport {
            ui_log(
                LogCategory::Info,
                &format!(
                    "AV Start playing on {} host={} port={} from {local_addr} using AV Play",
                    self.dev_name, self.host, self.port
                ),
            );
            self.av_play(&fmt_vars)
        } else {
            unreachable!(
                "SupportedProtocol passed IsValid() but contains neither OPENHOME nor AVTRANSPORT"
            );
        }
    }

    /// `oh_play` - set up a playlist on this `OpenHome` renderer and tell it to play it
    ///
    /// the renderer will then try to get the audio from our built-in webserver
    /// at http://{_`my_ip`_}:`{server_port}/stream/swyh.wav`
    fn oh_play(&self, fmt_vars: &Context) -> anyhow::Result<()> {
        // stop anything currently playing first, Moode needs it
        let url = &self.oh_control_full_url;
        self.oh_stop_play(url);
        // Send the InsertPlayList command with metadate(DIDL-Lite)
        ui_log(
            LogCategory::Info,
            &format!(
                "OH Inserting new playlist on {} host={} port={}",
                self.dev_name, self.host, self.port
            ),
        );
        let xmlbody = TEMPLATES
            .oh_insert_pl
            .format(fmt_vars)
            .context("error formatting the OH playlist")?;
        let insert_resp = soap_request(
            &self.agent,
            url,
            "urn:av-openhome-org:service:Playlist:1#Insert",
            &xmlbody,
        );
        // send the Play command
        ui_log(
            LogCategory::Info,
            &format!(
                "OH Play on {} host={} port={}",
                self.dev_name, self.host, self.port
            ),
        );
        let play_resp = soap_request(
            &self.agent,
            url,
            "urn:av-openhome-org:service:Playlist:1#Play",
            OH_PLAY_PL_TEMPLATE,
        );
        check_reached(insert_resp, "OH Insert")?;
        check_reached(play_resp, "OH Play")
    }

    /// `av_play` - send the `AVTransport` URI to the player and tell it to play
    ///
    /// the renderer will then try to get the audio from our built-in webserver
    /// at http://{_`my_ip`_}:`{server_port}/stream/swyh.wav`
    fn av_play(&self, fmt_vars: &Context) -> anyhow::Result<()> {
        let url = &self.av_control_full_url;
        // to prevent error 705 (transport locked) on some devices
        // it's necessary to send a stop play request first
        self.av_stop_play(url);
        // now send SetAVTransportURI with metadate(DIDL-Lite) and play requests
        let xmlbody = TEMPLATES
            .av_set_transport_uri
            .format(fmt_vars)
            .context("error formatting the AV transport URI")?;
        let set_uri_resp = soap_request(
            &self.agent,
            url,
            "urn:schemas-upnp-org:service:AVTransport:1#SetAVTransportURI",
            &xmlbody,
        );
        // the renderer will now send a head request first, so wait a bit
        thread::sleep(Duration::from_millis(100));
        // send play command
        let play_resp = soap_request(
            &self.agent,
            url,
            "urn:schemas-upnp-org:service:AVTransport:1#Play",
            AV_PLAY_TEMPLATE,
        );
        check_reached(set_uri_resp, "AV SetAVTransportURI")?;
        check_reached(play_resp, "AV Play")
    }

    /// `stop_play` - stop playing on this renderer (`OpenHome` or `AvTransport`)
    fn stop_play(&self) {
        if self.supported_protocols.openhome {
            self.oh_stop_play(&self.oh_control_full_url);
        } else if self.supported_protocols.avtransport {
            self.av_stop_play(&self.av_control_full_url);
        } else {
            ui_log(
                LogCategory::Error,
                "ERROR: stop_play: no supported renderer protocol found",
            );
        }
    }

    /// `oh_stop_play` - delete the playlist on the `OpenHome` renderer, so that it stops playing
    fn oh_stop_play(&self, url: &str) {
        ui_log(
            LogCategory::Info,
            &format!(
                "OH Delete playlist on {} => {}",
                self.dev_name, self.remote_addr
            ),
        );

        // delete current playlist
        let _resp = soap_request(
            &self.agent,
            url,
            "urn:av-openhome-org:service:Playlist:1#DeleteAll",
            OH_DELETE_PL_TEMPLATE,
        )
        .unwrap_or_default();
    }

    /// `av_stop_play` - stop playing on the AV renderer
    fn av_stop_play(&self, url: &str) {
        ui_log(
            LogCategory::Info,
            &format!(
                "AV Stop playing on {} => {}",
                self.dev_name, self.remote_addr
            ),
        );

        // Stop play
        let _resp = soap_request(
            &self.agent,
            url,
            "urn:schemas-upnp-org:service:AVTransport:1#Stop",
            AV_STOP_PLAY_TEMPLATE,
        )
        .unwrap_or_default();
    }

    /// see [`Renderer::may_resume`]
    fn may_resume(&self) -> bool {
        let state = self.get_transport_state();
        debug!(
            "Transport state of {} => {}: {state:?}",
            self.dev_name, self.remote_addr
        );
        let paused = state.as_deref().is_some_and(is_paused_state);
        if paused {
            ui_log(
                LogCategory::Info,
                &fl!("status-paused-no-resume", "name" = &self.dev_name),
            );
        }
        !paused
    }

    /// get the transport state, using Openhome if present, else `AvTransport` (if present)
    ///
    /// `None` if the renderer doesn't report it (`soap_request` has logged any error)
    fn get_transport_state(&self) -> Option<String> {
        let response = if self.supported_protocols.openhome {
            soap_request(
                &self.agent,
                &self.oh_control_full_url,
                "urn:av-openhome-org:service:Playlist:1#TransportState",
                OH_TRANSPORT_STATE_TEMPLATE,
            )
        } else if self.supported_protocols.avtransport {
            soap_request(
                &self.agent,
                &self.av_control_full_url,
                "urn:schemas-upnp-org:service:AVTransport:1#GetTransportInfo",
                AV_TRANSPORT_INFO_TEMPLATE,
            )
        } else {
            return None;
        };
        parse_transport_state(&response.ok()?)
    }

    /// get volume, using Openhome if present, else `AvTransport` (if present)
    fn get_volume(&self) -> i32 {
        if self.supported_protocols.openhome {
            self.oh_get_volume()
        } else if self.supported_protocols.avtransport {
            self.av_get_volume()
        } else {
            -1
        }
    }

    /// get OpenHome Volume
    fn oh_get_volume(&self) -> i32 {
        // get current volume
        let vol_xml = soap_request(
            &self.agent,
            &self.oh_volume_full_url,
            "urn:av-openhome-org:service:Volume:1#Volume",
            OH_GET_VOL_TEMPLATE,
        )
        .unwrap_or_else(|_| "<Error/>".to_string());
        // parse response to extract volume
        debug!("oh_get_volume response: {vol_xml}");
        let parser = EventReader::new(vol_xml.as_bytes());
        let mut cur_elem = EcoString::new();
        let mut have_vol_response = false;
        let mut str_volume = EcoString::from("-1".to_string());
        for e in parser {
            match e {
                Ok(XmlEvent::StartElement { name, .. }) => {
                    cur_elem = EcoString::from(&name.local_name);
                    if cur_elem == "VolumeResponse" {
                        have_vol_response = true;
                    }
                }
                Ok(XmlEvent::Characters(value)) if cur_elem == "Value" && have_vol_response => {
                    str_volume = EcoString::from(value);
                }
                Err(e) => {
                    error!("OH Volume XML parse error: {e}");
                }
                _ => {}
            }
        }
        let volume = str_volume.parse::<i32>().unwrap_or(-1);
        if volume >= 0 {
            ui_log(
                LogCategory::Info,
                &format!(
                    "OH Get Volume on {} host={} port={} = {volume}%",
                    self.dev_name, self.host, self.port,
                ),
            );
        } else {
            ui_log(
                LogCategory::Info,
                &format!("OH Get Volume not available for {}.", self.dev_name),
            );
        }
        volume
    }

    /// get AV Volume
    fn av_get_volume(&self) -> i32 {
        // get current volume
        let vol_xml = soap_request(
            &self.agent,
            &self.av_volume_full_url,
            "urn:schemas-upnp-org:service:RenderingControl:1#GetVolume",
            AV_GET_VOL_TEMPLATE,
        )
        .unwrap_or_else(|_| "<Error/>".to_string());
        debug!("av_get_volume response: {vol_xml}");
        let parser = EventReader::new(vol_xml.as_bytes());
        let mut cur_elem = EcoString::new();
        let mut have_vol_response = false;
        let mut str_volume = "-1".to_string();
        for e in parser {
            match e {
                Ok(XmlEvent::StartElement { name, .. }) => {
                    cur_elem = EcoString::from(name.local_name);
                    if cur_elem == "GetVolumeResponse" {
                        have_vol_response = true;
                    }
                }
                Ok(XmlEvent::Characters(value))
                    if cur_elem == "CurrentVolume" && have_vol_response =>
                {
                    str_volume = value;
                }
                Err(e) => {
                    error!("AV Volume XML parse error: {e}");
                }
                _ => {}
            }
        }
        let volume = str_volume.parse::<i32>().unwrap_or(-1);
        if volume >= 0 {
            ui_log(
                LogCategory::Info,
                &format!(
                    "AV Get Volume on {} host={} port={} = {volume}%",
                    self.dev_name, self.host, self.port,
                ),
            );
        } else {
            ui_log(
                LogCategory::Info,
                &format!("AV Get Volume not available for {}.", self.dev_name),
            );
        }
        volume
    }

    /// set volume, using Openhome if present, else `AvTransport` (if present)
    fn set_volume(&self, vol: i32) {
        if self.supported_protocols.openhome {
            self.oh_set_volume(vol);
        } else if self.supported_protocols.avtransport {
            self.av_set_volume(vol);
        }
    }

    /// set Openhome Volume
    fn oh_set_volume(&self, vol: i32) {
        let tmpl = OH_SET_VOL_TEMPLATE.replace("{volume}", &vol.to_string());
        ui_log(
            LogCategory::Info,
            &format!(
                "OH Set New Volume on {} host={} port={} to {vol}%",
                self.dev_name, self.host, self.port
            ),
        );
        // set new volume
        let vol_xml = soap_request(
            &self.agent,
            &self.oh_volume_full_url,
            "urn:av-openhome-org:service:Volume:1#SetVolume",
            &tmpl,
        )
        .unwrap_or("<Error/>".to_string());
        debug!("oh_set_volume response: {vol_xml}");
    }

    /// set AV Volume
    fn av_set_volume(&self, vol: i32) {
        let tmpl = AV_SET_VOL_TEMPLATE.replace("{volume}", &vol.to_string());
        ui_log(
            LogCategory::Info,
            &format!(
                "AV Set New Volume on {} host={} port={} to {vol}%",
                self.dev_name, self.host, self.port
            ),
        );
        // set new volume
        let vol_xml = soap_request(
            &self.agent,
            &self.av_volume_full_url,
            "urn:schemas-upnp-org:service:RenderingControl:1#SetVolume",
            &tmpl,
        )
        .unwrap_or("<Error/>".to_string());
        debug!("av_set_volume response: {vol_xml}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{BufRead, BufReader, Read, Write},
        net::{Ipv4Addr, TcpListener, TcpStream},
        time::Instant,
    };

    const LOCALHOST: IpAddr = IpAddr::V4(Ipv4Addr::LOCALHOST);

    /// a renderer with its control URL on localhost, and short timeouts
    fn local_renderer(port: u16, openhome: bool) -> Renderer {
        let agent = ureq::Agent::new_with_config(
            ureq::Agent::config_builder()
                .proxy(None)
                .timeout_global(Some(Duration::from_millis(500)))
                .build(),
        );
        let mut rend = Renderer::new(&agent);
        let c = Arc::make_mut(&mut rend.controller);
        c.supported_protocols = SupportedProtocols {
            openhome,
            avtransport: !openhome,
        };
        c.oh_control_full_url = format!("http://127.0.0.1:{port}/oh");
        c.av_control_full_url = format!("http://127.0.0.1:{port}/av");
        rend
    }

    fn play(rend: &mut Renderer) -> anyhow::Result<()> {
        // not StreamInfo::new(), that reads the real config
        let streaminfo = StreamInfo {
            sample_rate: 48_000,
            bits_per_sample: BitDepth::Bits16,
            streaming_format: StreamingFormat::Flac,
            server_port: 5901,
        };
        rend.play(LOCALHOST, streaminfo)
    }

    /// read a complete request, and return its SOAP action (without the service)
    fn read_request(stream: &TcpStream) -> String {
        let mut reader = BufReader::new(stream);
        let (mut action, mut body_len) = (String::new(), 0);
        loop {
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            let line = line.trim().to_ascii_lowercase();
            if line.is_empty() {
                break;
            }
            if let Some(v) = line.strip_prefix("content-length:") {
                body_len = v.trim().parse().unwrap();
            } else if let Some(v) = line.strip_prefix("soapaction:") {
                action = v
                    .trim_matches(['"', ' '])
                    .rsplit('#')
                    .next()
                    .unwrap()
                    .into();
            }
        }
        reader.read_exact(&mut vec![0; body_len]).unwrap();
        action
    }

    /// answer the 3 requests that start playing with `status`, and return their actions
    fn answer_play(listener: TcpListener, status: &'static str) -> thread::JoinHandle<Vec<String>> {
        thread::spawn(move || {
            (0..3)
                .map(|_| {
                    let (mut stream, _) = listener.accept().unwrap();
                    let action = read_request(&stream);
                    write!(
                        stream,
                        "HTTP/1.1 {status}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    )
                    .unwrap();
                    action
                })
                .collect()
        })
    }

    #[test]
    fn play_succeeds_if_renderer_responds_even_with_an_error_status() {
        for status in ["200 OK", "500 Internal Server Error"] {
            for (openhome, expected) in [
                (true, ["deleteall", "insert", "play"]),
                (false, ["stop", "setavtransporturi", "play"]),
            ] {
                let listener = TcpListener::bind((LOCALHOST, 0)).unwrap();
                let port = listener.local_addr().unwrap().port();
                let server = answer_play(listener, status);
                let result = play(&mut local_renderer(port, openhome));
                assert!(result.is_ok(), "{status} openhome={openhome}: {result:?}");
                assert_eq!(server.join().unwrap(), expected, "{status}");
            }
        }
    }

    #[test]
    fn play_fails_if_renderer_refuses_the_connection() {
        // a port that was just released, so nothing is listening on it
        let port = TcpListener::bind((LOCALHOST, 0))
            .and_then(|l| l.local_addr())
            .unwrap()
            .port();
        for openhome in [true, false] {
            let e = play(&mut local_renderer(port, openhome)).unwrap_err();
            // Windows retries a refused connection for ~2s, so there the short
            // timeout of the test agent expires first
            assert!(
                matches!(
                    e.downcast_ref(),
                    Some(ureq::Error::Io(_) | ureq::Error::Timeout(_))
                ),
                "openhome={openhome}: {e:#}"
            );
        }
    }

    #[test]
    fn play_fails_if_renderer_does_not_respond() {
        // connections are queued by the OS, but never accepted
        let listener = TcpListener::bind((LOCALHOST, 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let start = Instant::now();
        let e = play(&mut local_renderer(port, false)).unwrap_err();
        assert!(
            matches!(e.downcast_ref(), Some(ureq::Error::Timeout(_))),
            "{e:#}"
        );
        assert!(start.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn after_stream_end_resumes_only_if_wanted() {
        use StreamEndedAction::{KeepPlaying, Resume, Stop};
        for (still_streaming, auto_resume, switched_on, expected) in [
            (false, false, false, Stop),
            (false, false, true, Stop),
            (false, true, false, Stop),
            (false, true, true, Resume),
            (true, false, false, KeepPlaying),
            (true, false, true, KeepPlaying),
            (true, true, false, KeepPlaying),
            (true, true, true, KeepPlaying),
        ] {
            assert_eq!(
                after_stream_end(still_streaming, auto_resume, switched_on),
                expected,
                "{still_streaming} {auto_resume} {switched_on}"
            );
        }
    }

    fn av_state_response(state: &str) -> String {
        format!(
            "<?xml version=\"1.0\"?><s:Envelope \
            xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\"><s:Body>\
            <u:GetTransportInfoResponse \
            xmlns:u=\"urn:schemas-upnp-org:service:AVTransport:1\">\
            <CurrentTransportState>{state}</CurrentTransportState>\
            <CurrentTransportStatus>OK</CurrentTransportStatus>\
            <CurrentSpeed>1</CurrentSpeed>\
            </u:GetTransportInfoResponse></s:Body></s:Envelope>"
        )
    }

    fn oh_state_response(state: &str) -> String {
        format!(
            "<?xml version=\"1.0\"?><s:Envelope \
            xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\"><s:Body>\
            <u:TransportStateResponse xmlns:u=\"urn:av-openhome-org:service:Playlist:1\">\
            <Value>{state}</Value></u:TransportStateResponse></s:Body></s:Envelope>"
        )
    }

    /// let a renderer answer `may_resume()` with `status` and `body`,
    /// and return the result and the SOAP action that it received
    fn may_resume(openhome: bool, status: &'static str, body: String) -> (bool, String) {
        let listener = TcpListener::bind((LOCALHOST, 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let action = read_request(&stream);
            write!(
                stream,
                "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
            action
        });
        let result = local_renderer(port, openhome).may_resume();
        (result, server.join().unwrap())
    }

    #[test]
    fn only_a_paused_renderer_may_not_resume() {
        for (state, expected) in [
            ("PAUSED_PLAYBACK", false),
            ("STOPPED", true),
            ("PLAYING", true),
            ("TRANSITIONING", true),
            ("NO_MEDIA_PRESENT", true),
            ("", true),
        ] {
            let result = may_resume(false, "200 OK", av_state_response(state));
            assert_eq!(result, (expected, "gettransportinfo".into()), "{state}");
        }
        for (state, expected) in [
            ("Paused", false),
            ("Stopped", true),
            ("Playing", true),
            ("Buffering", true),
        ] {
            let result = may_resume(true, "200 OK", oh_state_response(state));
            assert_eq!(result, (expected, "transportstate".into()), "{state}");
        }
    }

    #[test]
    fn renderer_with_unknown_state_may_resume() {
        for openhome in [true, false] {
            assert!(may_resume(openhome, "500 Internal Server Error", String::new()).0);
            assert!(may_resume(openhome, "200 OK", String::new()).0);
            assert!(may_resume(openhome, "200 OK", "not xml".into()).0);
            // connections are queued by the OS, but never accepted
            let listener = TcpListener::bind((LOCALHOST, 0)).unwrap();
            let port = listener.local_addr().unwrap().port();
            assert!(local_renderer(port, openhome).may_resume());
        }
        assert!(Renderer::new(&ureq::agent()).may_resume());
    }

    #[test]
    fn play_fails_without_supported_protocol() {
        let mut rend = Renderer::new(&ureq::agent());
        assert!(play(&mut rend).is_err());
    }

    #[test]
    fn parse_url_ip_with_port() {
        let mut rend = Renderer::new(&ureq::agent());
        rend.dev_url = "http://192.168.1.26:80/".into();
        rend.parse_url();
        assert_eq!(rend.controller.host, "192.168.1.26");
        assert_eq!(rend.controller.port, 80);
        rend.dev_url = "http://192.168.1.26:12345/".into();
        rend.parse_url();
        assert_eq!(rend.controller.host, "192.168.1.26");
        assert_eq!(rend.controller.port, 12345);
    }

    #[test]
    fn parse_url_no_port() {
        let mut rend = Renderer::new(&ureq::agent());
        rend.dev_url = "http://192.168.1.26/".into();
        rend.parse_url();
        assert_eq!(rend.controller.host, "192.168.1.26");
        assert_eq!(rend.controller.port, 0);
    }

    #[test]
    fn parse_url_hostname_with_port() {
        let mut rend = Renderer::new(&ureq::agent());
        rend.dev_url = "http://myrenderer.local:8080/desc.xml".into();
        rend.parse_url();
        assert_eq!(rend.controller.host, "myrenderer.local");
        assert_eq!(rend.controller.port, 8080);
    }

    #[test]
    fn parse_url_hostname_no_port() {
        let mut rend = Renderer::new(&ureq::agent());
        rend.dev_url = "http://myrenderer.local/desc.xml".into();
        rend.parse_url();
        assert_eq!(rend.controller.host, "myrenderer.local");
        assert_eq!(rend.controller.port, 0);
    }

    #[test]
    fn parse_url_with_path() {
        let mut rend = Renderer::new(&ureq::agent());
        rend.dev_url = "http://192.168.0.1:1234/some/path/desc.xml".into();
        rend.parse_url();
        assert_eq!(rend.controller.host, "192.168.0.1");
        assert_eq!(rend.controller.port, 1234);
    }

    #[test]
    fn parse_url_invalid_url() {
        let mut rend = Renderer::new(&ureq::agent());
        rend.dev_url = "not a url at all".into();
        rend.parse_url();
        assert_eq!(rend.controller.host, "0.0.0.0");
        assert_eq!(rend.controller.port, 0);
    }

    #[test]
    fn parse_url_no_authority() {
        let mut rend = Renderer::new(&ureq::agent());
        // relative URL has no authority
        rend.dev_url = "/just/a/path".into();
        rend.parse_url();
        assert_eq!(rend.controller.host, "0.0.0.0");
        assert_eq!(rend.controller.port, 0);
    }

    #[test]
    fn set_location_keeps_dev_url_when_it_matches_location() {
        let mut rend = Renderer::new(&ureq::agent());
        rend.dev_url = "http://192.168.1.26:80/".into();
        rend.set_location(
            "http://192.168.1.26:80/desc.xml",
            IpAddr::from([192, 168, 1, 26]),
        );
        assert_eq!(rend.location, "http://192.168.1.26:80/desc.xml");
        assert_eq!(rend.dev_url, "http://192.168.1.26:80/");
        assert_eq!(rend.controller.remote_addr, "192.168.1.26");
    }

    #[test]
    fn set_location_builds_dev_url_when_urlbase_absent() {
        let mut rend = Renderer::new(&ureq::agent());
        // no URLBase found in the description xml
        rend.dev_url = EcoString::new();
        rend.set_location(
            "http://192.168.1.181:33065/dev/e8dbf26b/desc.xml",
            IpAddr::from([192, 168, 1, 181]),
        );
        assert_eq!(rend.dev_url, "http://192.168.1.181:33065/");
    }

    #[test]
    fn set_location_falls_back_when_urlbase_port_is_wrong() {
        let mut rend = Renderer::new(&ureq::agent());
        // e.g. Yamaha WXAD-10: description xml reports the wrong port
        rend.dev_url = "http://192.168.1.50:49152/".into();
        rend.set_location(
            "http://192.168.1.50:80/desc.xml",
            IpAddr::from([192, 168, 1, 50]),
        );
        assert_eq!(rend.dev_url, "http://192.168.1.50:80/");
    }

    #[test]
    fn renderer() {
        let mut rend = Renderer::new(&ureq::agent());
        rend.dev_url = "http://192.168.1.26:80/".into();
        rend.parse_url();
        assert_eq!(rend.controller.host, "192.168.1.26");
        assert_eq!(rend.controller.port, 80);
        rend.dev_url = "http://192.168.1.26:12345/".into();
        rend.parse_url();
        assert_eq!(rend.controller.host, "192.168.1.26");
        assert_eq!(rend.controller.port, 12345);
    }
}
