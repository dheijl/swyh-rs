//! Process-wide static singletons: configuration, active streaming clients,
//! discovered renderers, the inter-thread message channel, and misc constants.

use std::sync::{Arc, LazyLock, RwLock, RwLockReadGuard, RwLockWriteGuard, atomic::AtomicBool};

use crate::{
    audio::rwstream::ChannelStream, enums::messages::MessageType, globals::RendererKind,
    utils::configuration::Configuration,
};

use arc_swap::{ArcSwap, Guard};
use crossbeam_channel::{Receiver, Sender, unbounded};
use ecow::EcoString;
use hashbrown::HashMap;

/// app version
pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
pub const APP_DATE: Option<&str> = option_env!("BUILD_DAY");
/// copyright notice, keep in sync with the LICENSE file
pub const COPYRIGHT: &str = "Copyright (c) 2020-2026 dheijl";
/// project home page
pub const APP_URL: &str = "https://github.com/dheijl/swyh-rs";

/// the HTTP server port
pub const SERVER_PORT: u16 = 5901;

/// `one_minute` duration for sleep
pub const ONE_MINUTE: f64 = 60.0 * 1000.0;

/// the thread stack size
pub const THREAD_STACK: usize = 4 * 1024 * 1024;

/// the global "enable rms monitor" flag
pub static RUN_RMS_MONITOR: AtomicBool = AtomicBool::new(false);

/// the list of supported audio sample rates
pub static SAMPLE_RATES: &[u32] = &[44100, 48000, 88200, 96000, 176400, 192000, 352800, 384000];

/// the selectable capture buffer sizes in ms; 0 = audio backend default
pub static CAPTURE_BUFFER_MS: &[u32] = &[0, 20, 40];

/// the list of known fltk theme names
pub static THEMES: &[&str] = &[
    "Shake",
    "Gray",
    "Tan",
    "Dark",
    "Black",
    "Nord",
    "Dracula",
    "Gruvbox Dark",
    "Solarized Light",
    "Monokai",
    "Solarized Dark",
    "Oceanic Next",
    "Minimalist",
    "None",
];
/// number of available themes (excluding the last dummy one, "None")
pub const NTHEMES: usize = THEMES.len() - 1;
/// default color theme index for new configs (Solarized Light) - keep in sync with THEMES array
pub const DEFAULT_COLOR_THEME: u8 = 8;

/// the list of known fltk widget style (`WidgetScheme`) names
pub static STYLES: &[&str] = &["Fleet1", "Fleet2", "None"];
/// number of available styles (excluding the last dummy one, "None")
pub const NSTYLES: usize = STYLES.len() - 1;
/// default widget style index for new configs (Fleet2) - keep in sync with STYLES array
pub const DEFAULT_WIDGET_SCHEME: u8 = 1;

/// streaming clients of the webserver.
///
/// `ArcSwap` rather than `RwLock`: this is read on every CPAL capture callback
/// (`distribute_samples`, every ~10-20ms) but only written on client connect/
/// disconnect (human timescale), so reads should never block on a writer.
/// A snapshot from `get_clients()` keeps its map (and every entry's
/// `Sender`/`Receiver`) alive via its own `Arc` for as long as it's held, so a
/// concurrent removal can never yank an entry out from under an in-progress
/// iteration — worst case, one extra sample is queued into (or a send fails
/// harmlessly on, see `ChannelStream::write`) a channel whose receiving end is
/// already tearing down.
static CLIENTS: LazyLock<ArcSwap<HashMap<EcoString, ChannelStream>>> =
    LazyLock::new(|| ArcSwap::from_pointee(HashMap::new()));

/// Wait-free snapshot of the current streaming clients.
pub fn get_clients() -> Arc<HashMap<EcoString, ChannelStream>> {
    CLIENTS.load_full()
}

/// Wait-free snapshot for the CPAL capture callback: `load()` avoids the
/// atomic refcount bump that `load_full()` pays on every call, at the cost
/// of a borrowed `Guard` instead of an owned `Arc`. Only use this where the
/// guard's scope is short and never held across a blocking call, or it
/// delays the writer's reclamation of the previous snapshot.
pub fn get_clients_fast() -> Guard<Arc<HashMap<EcoString, ChannelStream>>> {
    CLIENTS.load()
}

/// Insert a new streaming client (on connect), returning the resulting client count.
pub fn insert_client(remote_addr: EcoString, stream: ChannelStream) -> usize {
    CLIENTS.rcu(|clients| {
        let mut clients = HashMap::clone(clients);
        clients.insert(remote_addr.clone(), stream.clone());
        clients
    });
    CLIENTS.load().len()
}

/// Remove a streaming client (on disconnect), returning the removed client
/// (if it was still present) and the resulting client count.
pub fn remove_client(remote_addr: &str) -> (Option<ChannelStream>, usize) {
    let mut removed = None;
    CLIENTS.rcu(|clients| {
        let mut clients = HashMap::clone(clients);
        removed = clients.remove(remote_addr);
        clients
    });
    (removed, CLIENTS.load().len())
}

/// Force-stop every currently active streaming client whose `remote_ip`
/// matches `ip` (see [`ChannelStream::request_stop`]), instead of waiting —
/// possibly forever — for the client to close its own connection. Used when
/// a SlimProto renderer is told to stop or its control connection drops:
/// unlike a UPnP renderer, there's no guarantee the client actually closes
/// the HTTP data connection on its own.
///
/// `is_slim` is also matched against each client's own
/// [`ChannelStream::is_slim`]: a UPnP renderer sharing `ip` with a SlimProto
/// client (e.g. MoOde exposing both) has its own, unrelated stream, which
/// must survive a SlimProto-triggered stop at that IP. All current callers
/// are SlimProto-only contexts and pass `true`.
pub fn stop_clients_by_ip(ip: &str, is_slim: bool) {
    for client in CLIENTS.load().values() {
        if client.remote_ip == ip && client.is_slim == is_slim {
            client.request_stop();
        }
    }
}

/// all currently known renderers, UPnP (discovered via SSDP) and SlimProto
/// (added on `HELO`) alike, in discovery order
static RENDERERS: LazyLock<RwLock<Vec<RendererKind>>> = LazyLock::new(|| RwLock::new(Vec::new()));
pub fn get_renderers() -> RwLockReadGuard<'static, Vec<RendererKind>> {
    RENDERERS.read().expect("RENDERERS read lock poisoned")
}
pub fn get_renderers_mut() -> RwLockWriteGuard<'static, Vec<RendererKind>> {
    RENDERERS.write().expect("RENDERERS write lock poisoned")
}

/// the global GUI logger textbox channel used by all threads
/// no `RwLock` needed: `Sender`/`Receiver` are already `Send + Sync` on their own
/// (crossbeam-channel does its own internal synchronization), and this is set once
/// at startup and never mutated afterwards
static MSGCHANNEL: LazyLock<(Sender<MessageType>, Receiver<MessageType>)> =
    LazyLock::new(unbounded);
pub fn get_msgchannel() -> &'static (Sender<MessageType>, Receiver<MessageType>) {
    &MSGCHANNEL
}

/// the global configuration state
static CONFIG: LazyLock<RwLock<Configuration>> = LazyLock::new(|| {
    RwLock::new(Configuration::read_config().unwrap_or_else(|e| {
        eprintln!("Fatal: failed to read config: {e:#}");
        std::process::exit(1);
    }))
});
pub fn get_config() -> RwLockReadGuard<'static, Configuration> {
    CONFIG.read().expect("CONFIG read lock poisoned")
}
pub fn get_config_mut() -> RwLockWriteGuard<'static, Configuration> {
    CONFIG.write().expect("CONFIG write lock poisoned")
}

/// Mutates the shared config with `f`, persists it to disk, and returns `f`'s result.
/// Assures the write lock is immediately dropped, A failed save is logged, not propagated.
/// Uses `log::`, so only call this after logging has been set up.
pub fn update_config_with<R>(f: impl FnOnce(&mut Configuration) -> R) -> R {
    let mut conf = get_config_mut();
    let r = f(&mut conf);
    if let Err(e) = conf.update_config() {
        log::error!("Failed to save config: {e:#}");
    }
    r
}
