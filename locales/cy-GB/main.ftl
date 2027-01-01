# Window title
window-title = swyh-rs ffrydio UPnP/DLNA V{ $version }

# Configuration panel
config-options = Dewisiadau Ffurfweddu
choose-color-theme = Dewis Thema Lliw
color-theme-label = Thema lliw: { $name }
widget-style-label = Arddull teclynnau: { $style }
language-label = Iaith: { $lang }
warn-language-changed = Newidiwyd yr iaith i { $lang }, rhaid ailgychwyn!
warn-widget-style-changed = Newidiwyd arddull teclynnau i { $style }, rhaid ailgychwyn!
active-network = Rhwydwaith gweithredol: { $addr }
new-network-label = Rhwydwaith newydd: { $name }
audio-source-label = Ffynhonnell sain: { $name }
new-audio-source-label = Ffynhonnell sain newydd: { $name }

# Checkboxes and controls
chk-autoresume = Awto-ailddechrau
chk-autoreconnect = Awto-ailgysylltu
chk-enable-slimproto = Galluogi SlimProto
chk-enable-ssdp = Galluogi darganfod SSDP
enable-ssdp-tooltip = darganfod rendrwyr UPnP/DLNA yn awtomatig. Pan fydd wedi'i ddiffodd, gall chwaraewyr agor URL y ffrwd eu hunain o hyd (rhaid ailgychwyn)
ssdp-interval-label = Cyfwng SSDP (munudau)
ssdp-interval-tooltip = 0 = analluogi darganfod UPnP/DLNA (rhaid ailgychwyn)
btn-ssdp-discover = darganfod SSDP nawr
log-level-label = Lefel log: { $level }
fmt-label = Fformat: { $format }
chk-24bit = 24-did
sample-rate-label = Cyfradd samplu (Hz):
sr-system-default = Rhagosodiad y system ({ $rate } Hz)
http-port-label = Porth HTTP:
chk-use-dither = Dither TPDF 16-did
chk-inject-silence = Chwistrellu distawrwydd
capture-buffer-label = Byffer cipio:
capture-buffer-default = Rhagosodiad
capture-buffer-tooltip = Mae'r rhagosodiad yn addas i'r rhan fwyaf o systemau. Defnyddiwch 20 neu 40 ms os yw swyh-rs yn defnyddio llawer o CPU gyda PulseAudio (e.e. mewn VM heb PipeWire). Rhaid ailgychwyn.
strmsize-label = Maint ffrwd: { $size }
buffer-label = Byffer cychwynnol (ms):
latency-reduction-delay-label = Oedi cyn lleihau hwyrni (ms):
latency-reduction-label = swm (ms):
latency-reduction-status-label = Lleihau hwyrni: { $amount } ms ar ôl { $delay } ms
chk-rms-monitor = Monitor RMS
btn-apply-config = Rhoi newidiadau ar waith
upnp-devices = Dyfeisiau rendro UPnP ar rwydwaith { $addr }

# Tab titles
tab-audio = Sain
tab-network = Rhwydwaith
tab-app = Ap
tab-status = Statws

# Status messages
status-setup-audio = Yn gosod ffynonellau sain
status-injecting-silence = Yn chwistrellu distawrwydd i'r ffrwd allbwn
status-starting-ssdp = Yn cychwyn darganfod SSDP
status-ssdp-interval-zero = Cyfwng SSDP yn 0 => Hepgor darganfod SSDP
status-starting-slimproto = Yn cychwyn darganfod SlimProto
status-slimproto-disabled = darganfod SlimProto wedi'i analluogi
status-loaded-config = Ffurfweddiad wedi'i lwytho -c { $id }
status-serving-started = Gweini wedi cychwyn ar borth { $port }...
status-playing-to = Yn chwarae i { $name }
status-paused-no-resume = Mae { $name } wedi'i seibio, ni fydd yn ailddechrau'n awtomatig.
status-shutting-down = Yn cau { $name }
status-dry-run-exit = rhediad prawf - yn terfynu...
status-new-renderer = Rendrwr newydd { $name } ar { $addr }

# Format / stream size change notifications
info-format-changed = Newidiwyd y fformat ffrydio cyfredol i { $format }
info-streamsize-changed = Newidiwyd maint y ffrwd ar gyfer { $format } i { $size }

# Warning messages (restart required)
warn-network-changed = Newidiwyd y rhwydwaith i { $name }, rhaid ailgychwyn!
warn-audio-changed = Newidiwyd y ffynhonnell sain i { $name }, rhaid ailgychwyn!
warn-ssdp-changed = Newidiwyd cyfwng SSDP i { $interval } munud, rhaid ailgychwyn!
warn-slimproto-changed = Newidiwyd cefnogaeth SlimProto, rhaid ailgychwyn!
warn-log-changed = Newidiwyd y lefel log i { $level }, rhaid ailgychwyn!

# Audio capture
audio-capturing-from = Yn cipio sain o: { $name }
audio-default-config = Sain ragosodedig { $cfg }
audio-capture-format = Fformat samplau cipio sain = { $fmt }
err-capture-format-stream = Gwall wrth gipio ffrwd sain { $fmt }: { $error }
audio-capture-buffer = Yn gofyn am fyffer cipio sefydlog o { $ms } ms ({ $frames } ffrâm)
audio-capture-buffer-fallback = Gwrthodwyd y byffer cipio sefydlog ({ $error }), yn defnyddio rhagosodiad y system sain
err-capture-stream = Gwall { $error } wrth gipio'r ffrwd sain mewnbwn
audio-capture-receiving = Mae cipio sain bellach yn derbyn samplau.
audio-downmix = Yn cymysgu mewnbwn { $channels } sianel i stereo ar gyfer ffrydio (ITU-R BS.775)

# FLAC encoder
err-flac-cant-start = Methu cychwyn yr amgodiwr FLAC
err-flac-start-error = Gwall wrth gychwyn yr amgodiwr FLAC: { $error }
flac-encoder-end = Edefyn amgodiwr FLAC: diwedd.
flac-encoder-silence-end = Edefyn amgodiwr FLAC (yn chwistrellu bron-ddistawrwydd): diwedd.
flac-encoder-exit = Edefyn amgodiwr FLAC yn terfynu.
err-flac-spawn = Methu creu edefyn amgodiwr FLAC: { $error }.
err-client-too-slow = Mae'r cleient yn darllen yn rhy araf, yn dod â'r ffrwd i ben.

# Silence injection
err-inject-silence-stream = Chwistrellu distawrwydd: digwyddodd gwall ar y ffrwd sain allbwn: { $error }
err-inject-silence-format = Chwistrellu distawrwydd: Fformat samplau heb ei gefnogi: { $format }
err-inject-silence-play = Methu chwarae'r ffrwd chwistrellu distawrwydd.
err-inject-silence-build = Methu adeiladu'r ffrwd chwistrellu distawrwydd: { $error }

# SSDP discovery errors
err-ssdp-no-network = SSDP: dim rhwydwaith gweithredol yn y ffurfweddiad.
err-ssdp-parse-ip = SSDP: Methu dosrannu'r cyfeiriad IP lleol.
err-ssdp-bind = SSDP: Methu rhwymo i'r soced.
err-ssdp-broadcast = SSDP: Methu gosod y soced i ddarlledu.
err-ssdp-ttl = SSDP: Methu gosod DEFAULT_SEARCH_TTL ar y soced.
err-ssdp-oh-send = SSDP: methu anfon neges darganfod OpenHome
err-ssdp-av-send = SSDP: methu anfon neges darganfod AV Transport

# Process priority
priority-nice = Bellach yn rhedeg gyda gwerth nice -10
priority-above-normal = Bellach yn rhedeg gydag ABOVE_NORMAL_PRIORITY_CLASS
err-priority-windows = Methu gosod blaenoriaeth y broses i ABOVE_NORMAL, gwall={ $error }
err-priority-linux = Ymddiheuriadau, nid oes gennych ganiatâd i godi'r flaenoriaeth...

# Error messages
err-no-audio-device = Ni chanfuwyd dyfais sain ragosodedig!
warn-local-address-fallback = Ni chanfuwyd llwybr rhyngrwyd, yn defnyddio cyfeiriad rhwydwaith lleol { $addr }
err-local-address-loopback = Methu cael cyfeiriad rhwydwaith lleol! Dim ond ar { $addr } mae ffrydio ar gael
err-capture-audio = Methu cipio sain... Gwiriwch y ffurfweddiad.
err-play-stream = Methu chwarae'r ffrwd sain.
err-inject-silence = Methu chwistrellu distawrwydd!
err-ssdp-spawn = Methu creu edefyn darganfod SSDP: { $error }
err-rms-spawn = Methu creu edefyn monitor RMS: { $error }
err-server-spawn = Methu creu edefyn y Gweinydd Ffrydio HTTP: { $error }

# Debug build indicator
debug-build-warning = Yn rhedeg adeiliad DEBUG => lefel log wedi'i gosod i DEBUG!

# CLI: audio source discovery
cli-found-audio-source = Wedi darganfod ffynhonnell sain: mynegai = { $index }, enw = { $name }
cli-selected-audio-source-idx = Ffynhonnell sain a ddewiswyd: { $name }[#{ $index }]
cli-selected-audio-source = Ffynhonnell sain a ddewiswyd: { $name }
cli-selected-audio-source-pos = Ffynhonnell sain a ddewiswyd: { $name }:{ $pos }

# CLI: network / renderer discovery
cli-found-network = Wedi darganfod rhwydwaith: { $ip }
cli-available-renderer = Rendrwr ar gael #{ $n }: { $name } ar { $addr }
cli-default-renderer-ip = IP rendrwr rhagosodedig: { $ip } => { $addr }
cli-active-renderer = Rendrwr gweithredol: { $name } => { $addr }
cli-default-player-ip = IP chwaraewr rhagosodedig = { $ip }
cli-no-renderers = Ni chanfuwyd unrhyw rendrwyr!

# CLI: Ctrl-C shutdown
cli-received-ctrlc = Derbyniwyd ^C -> yn terfynu.
cli-ctrlc-stopping = ^C: Yn atal ffrydio i { $name }
cli-ctrlc-no-connections = ^C: Dim cysylltiadau ffrydio HTTP gweithredol
cli-ctrlc-timeout = ^C: Terfyn amser wrth aros i ffrydio HTTP gau - yn terfynu.

# Streaming server messages
srv-listening = Mae'r gweinydd ffrydio yn gwrando ar http://{ $addr }/stream/swyh.wav
srv-default-streaming = Cyfradd samplu ffrydio ragosodedig: { $rate }, didau fesul sampl: { $bps }, fformat: { $format }
srv-start-error = Gwall wrth gychwyn edefyn y gweinydd: { $error }
srv-thread-error = Daeth edefyn y gweinydd i ben gyda gwall { $error }
srv-streaming-request = Cais ffrydio { $url } o { $addr }
srv-feedback-error = Gweinydd HTTP: gwall wrth ysgrifennu i'r sianel adborth { $error }
srv-streaming-info = Yn ffrydio { $audio }, fformat samplau mewnbwn { $fmt }, sianeli=2, cyfradd={ $rate }, bps = { $bps }, i { $addr }
srv-http-terminated = =>Daeth y cysylltiad HTTP â { $addr } i ben [{ $error }]
srv-streaming-ended = Mae ffrydio i { $addr } wedi dod i ben
srv-head-terminated = =>Daeth y cysylltiad HTTP HEAD â { $addr } i ben [{ $error }]
srv-unsupported-method = Cais dull HTTP heb ei gefnogi { $method } o { $addr }
srv-bad-request = Cais anhysbys '{ $url }' o '{ $addr }'
srv-stream-terminated = =>Daeth y cais ffrydio HTTP â { $addr } i ben [{ $error }]
srv-range-not-satisfiable = Ni ellir bodloni cais ystod o { $addr }, yn ymateb 416

# About dialog
btn-about = Ynghylch...
about-title = Ynghylch swyh-rs
about-tagline = Ffrydiwch beth rydych chi'n ei glywed, wedi'i ysgrifennu yn Rust
about-fltk = Mae swyh-rs yn defnyddio pecyn cymorth GUI FLTK (https://www.fltk.org) drwy fltk-rs.
about-third-party = Trwyddedau trydydd parti: gweler THIRD-PARTY-LICENSES.md
