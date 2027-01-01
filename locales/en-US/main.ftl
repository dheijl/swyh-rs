# Window title
window-title = swyh-rs UPNP/DLNA streaming V{ $version }

# Configuration panel
config-options = Configuration Options
choose-color-theme = Choose Color Theme
color-theme-label = Color theme: { $name }
widget-style-label = Widget style: { $style }
language-label = Language: { $lang }
warn-language-changed = Language changed to { $lang }, restart required!!
warn-widget-style-changed = Widget style changed to { $style }, restart required!!
active-network = Active network: { $addr }
new-network-label = New Network: { $name }
audio-source-label = Audio Source: { $name }
new-audio-source-label = New Audio Source: { $name }

# Checkboxes and controls
chk-autoresume = Autoresume play
chk-autoreconnect = Autoreconnect
chk-enable-slimproto = Enable SlimProto
chk-enable-ssdp = Enable SSDP discovery
enable-ssdp-tooltip = Automatically find UPnP/DLNA renderers. When off, players can still open the stream URL themselves (restart required)
ssdp-interval-label = SSDP Interval (in minutes)
ssdp-interval-tooltip = 0 = disable UPnP/DLNA discovery (restart required)
btn-ssdp-discover = Run SSDP discovery now
log-level-label = Log Level: { $level }
fmt-label = Format: { $format }
chk-24bit = 24 bit
sample-rate-label = Sample Rate (Hz):
sr-system-default = System Default ({ $rate } Hz)
http-port-label = HTTP Port:
chk-use-dither = 16-bit TPDF dither
chk-inject-silence = Inject silence
capture-buffer-label = Capture buffer:
capture-buffer-default = Default
capture-buffer-tooltip = Default suits most systems. Use 20 or 40 ms if swyh-rs uses a lot of CPU with PulseAudio (e.g. in a VM without PipeWire). Restart required.
strmsize-label = Streamsize: { $size }
buffer-label = Initial buffer (msec):
latency-reduction-delay-label = Latency reduction delay (msec):
latency-reduction-label = amount (msec):
latency-reduction-status-label = Latency reduction: { $amount } ms after { $delay } ms
chk-rms-monitor = RMS Monitor
btn-apply-config = Press to apply configuration changes
upnp-devices = UPNP rendering devices on network { $addr }

# Tab titles
tab-audio = Audio
tab-network = Network
tab-app = App
tab-status = Status

# Status messages
status-setup-audio = Setup audio sources
status-injecting-silence = Injecting silence into the output stream
status-starting-ssdp = Starting SSDP discovery
status-ssdp-interval-zero = SSDP interval 0 => Skipping SSDP discovery
status-starting-slimproto = Starting SlimProto discovery
status-slimproto-disabled = SlimProto discovery disabled
status-loaded-config = Loaded configuration -c { $id }
status-serving-started = Serving started on port { $port }...
status-playing-to = Playing to { $name }
status-paused-no-resume = { $name } is paused, not resuming automatically.
status-shutting-down = Shutting down { $name }
status-dry-run-exit = dry-run - exiting...
status-new-renderer = New renderer { $name } at { $addr }

# Format / stream size change notifications
info-format-changed = Current streaming Format changed to { $format }
info-streamsize-changed = StreamSize for { $format } changed to { $size }

# Warning messages (restart required)
warn-network-changed = Network changed to { $name }, restart required!!
warn-audio-changed = Audio source changed to { $name }, restart required!!
warn-ssdp-changed = SSDP interval changed to { $interval } minutes, restart required!!
warn-slimproto-changed = SlimProto support changed, restart required!!
warn-log-changed = Log level changed to { $level }, restart required!!

# Audio capture
audio-capturing-from = Capturing audio from: { $name }
audio-default-config = Default audio { $cfg }
audio-capture-format = Audio capture sample format = { $fmt }
err-capture-format-stream = Error capturing { $fmt } audio stream: { $error }
audio-capture-buffer = Requesting a fixed capture buffer of { $ms } ms ({ $frames } frames)
audio-capture-buffer-fallback = Fixed capture buffer rejected ({ $error }), using the audio backend default
err-capture-stream = Error { $error } capturing audio input stream
audio-capture-receiving = Audio capture is now receiving samples.
audio-downmix = Downmixing { $channels }-channel input to stereo for streaming (ITU-R BS.775)

# FLAC encoder
err-flac-cant-start = Can't start FLAC encoder
err-flac-start-error = Flac encoder start error { $error }
flac-encoder-end = Flac encoder thread: end.
flac-encoder-silence-end = Flac encoder thread (injecting near silence): end.
flac-encoder-exit = Flac encoder thread exit.
err-flac-spawn = Failed to spawn Flac encoder thread: { $error }.
err-client-too-slow = The client reads too slowly, ending the stream.

# Silence injection
err-inject-silence-stream = Inject silence: an error occurred on the output audio stream: { $error }
err-inject-silence-format = Inject silence: Unsupported sample format: { $format }
err-inject-silence-play = Unable to play inject silence stream.
err-inject-silence-build = Unable to build inject silence stream: { $error }

# SSDP discovery errors
err-ssdp-no-network = SSDP: no active network in config.
err-ssdp-parse-ip = SSDP: Unable to parse local ip address.
err-ssdp-bind = SSDP: Unable to bind to socket.
err-ssdp-broadcast = SSDP: Unable to set socket to broadcast.
err-ssdp-ttl = SSDP: Unable to set DEFAULT_SEARCH_TTL on socket.
err-ssdp-oh-send = SSDP: unable to send OpenHome discover message
err-ssdp-av-send = SSDP: unable to send AV Transport discover message

# Process priority
priority-nice = Now running at nice value -10
priority-above-normal = Now running at ABOVE_NORMAL_PRIORITY_CLASS
err-priority-windows = Failed to set process priority to ABOVE_NORMAL, error={ $error }
err-priority-linux = Sorry, but you don't have permissions to raise priority...

# Error messages
err-no-audio-device = No default audio device found!
warn-local-address-fallback = No internet route found, using local network address { $addr }
err-local-address-loopback = Could not obtain local network address! Streaming only available on { $addr }
err-capture-audio = Could not capture audio ...Please check configuration.
err-play-stream = Unable to play audio stream.
err-inject-silence = Unable to inject silence !!
err-ssdp-spawn = Unable to spawn SSDP discovery thread: { $error }
err-rms-spawn = Unable to spawn RMS monitor thread: { $error }
err-server-spawn = Unable to spawn HTTP Streaming Server thread: { $error }

# Debug build indicator
debug-build-warning = Running DEBUG build => log level set to DEBUG!

# CLI: audio source discovery
cli-found-audio-source = Found Audio Source: index = { $index }, name = { $name }
cli-selected-audio-source-idx = Selected audio source: { $name }[#{ $index }]
cli-selected-audio-source = Selected audio source: { $name }
cli-selected-audio-source-pos = Selected audio source: { $name }:{ $pos }

# CLI: network / renderer discovery
cli-found-network = Found network: { $ip }
cli-available-renderer = Available renderer #{ $n }: { $name } at { $addr }
cli-default-renderer-ip = Default renderer ip: { $ip } => { $addr }
cli-active-renderer = Active renderer: { $name } => { $addr }
cli-default-player-ip = Default player ip = { $ip }
cli-no-renderers = No renderers found!!!

# CLI: Ctrl-C shutdown
cli-received-ctrlc = Received ^C -> exiting.
cli-ctrlc-stopping = ^C: Stopping streaming to { $name }
cli-ctrlc-no-connections = ^C: No HTTP streaming connections active
cli-ctrlc-timeout = ^C: Time-out waiting for HTTP streaming shutdown - exiting.

# Streaming server messages
srv-listening = The streaming server is listening on http://{ $addr }/stream/swyh.wav
srv-default-streaming = Default streaming sample rate: { $rate }, bits per sample: { $bps }, format: { $format }
srv-start-error = Error starting server thread: { $error }
srv-thread-error = Server thread ended with error { $error }
srv-streaming-request = Streaming request { $url } from { $addr }
srv-feedback-error = HTTP Server: error writing feedback channel { $error }
srv-streaming-info = Streaming { $audio }, input sample format { $fmt }, channels=2, rate={ $rate }, bps = { $bps }, to { $addr }
srv-http-terminated = =>Http connection with { $addr } terminated [{ $error }]
srv-streaming-ended = Streaming to { $addr } has ended
srv-head-terminated = =>Http HEAD connection with { $addr } terminated [{ $error }]
srv-unsupported-method = Unsupported HTTP method request { $method } from { $addr }
srv-bad-request = Unrecognized request '{ $url }' from '{ $addr }'
srv-stream-terminated = =>Http streaming request with { $addr } terminated [{ $error }]

srv-range-not-satisfiable = Range request from { $addr } not satisfiable, responding 416

# About dialog
btn-about = About...
about-title = About swyh-rs
about-tagline = Stream What You Hear, written in Rust
about-fltk = swyh-rs uses the FLTK GUI toolkit (https://www.fltk.org) through fltk-rs.
about-third-party = Third-party licenses: see THIRD-PARTY-LICENSES.md
