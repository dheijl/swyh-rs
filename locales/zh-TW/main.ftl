# Window title
window-title = swyh-rs UPNP/DLNA 串流 V{ $version }

# Configuration panel
config-options = 設定選項
choose-color-theme = 選擇色彩主題
color-theme-label = 色彩主題：{ $name }
widget-style-label = 元件樣式：{ $style }
language-label = 語言：{ $lang }
warn-language-changed = 語言已變更為 { $lang }，需要重新啟動！！
warn-widget-style-changed = 元件樣式已變更為 { $style }，需要重新啟動！！
active-network = 使用中的網路：{ $addr }
new-network-label = 新網路：{ $name }
audio-source-label = 音訊來源：{ $name }
new-audio-source-label = 新音訊來源：{ $name }

# Checkboxes and controls
chk-autoresume = 自動繼續播放
chk-autoreconnect = 自動重新連線
chk-enable-slimproto = 啟用 SlimProto
chk-enable-ssdp = 啟用 SSDP 裝置搜尋
enable-ssdp-tooltip = 自動搜尋 UPnP/DLNA 播放裝置。關閉後，播放器仍可自行開啟串流 URL（需要重新啟動）
ssdp-interval-label = SSDP 間隔（分鐘）
ssdp-interval-tooltip = 0 = 停用 UPnP/DLNA 裝置搜尋（需要重新啟動）
btn-ssdp-discover = 立即執行 SSDP 裝置搜尋
log-level-label = 記錄等級：{ $level }
fmt-label = 格式：{ $format }
chk-24bit = 24 位元
sample-rate-label = 取樣率（Hz）：
sr-system-default = 系統預設（{ $rate } Hz）
http-port-label = HTTP 連接埠：
chk-use-dither = 16 位元 TPDF 抖動（dither）
chk-inject-silence = 插入靜音
capture-buffer-label = 擷取緩衝區：
capture-buffer-default = 預設
capture-buffer-tooltip = 預設值適用於大多數系統。如果 swyh-rs 搭配 PulseAudio 時 CPU 使用率很高（例如在沒有 PipeWire 的虛擬機器中），請使用 20 或 40 ms。需要重新啟動。
strmsize-label = 串流大小：{ $size }
buffer-label = 初始緩衝（毫秒）：
latency-reduction-delay-label = 降低延遲前的等待時間（毫秒）：
latency-reduction-label = 降低量（毫秒）：
latency-reduction-status-label = 降低延遲：{ $delay } 毫秒後減少 { $amount } 毫秒
chk-rms-monitor = RMS 監測
btn-apply-config = 按此套用設定變更
upnp-devices = 網路 { $addr } 上的 UPNP 播放裝置

# Tab titles
tab-audio = 音訊
tab-network = 網路
tab-app = 應用程式
tab-status = 狀態

# Status messages
status-setup-audio = 正在設定音訊來源
status-injecting-silence = 正在將靜音插入輸出串流
status-starting-ssdp = 正在啟動 SSDP 裝置搜尋
status-ssdp-interval-zero = SSDP 間隔為 0 => 略過 SSDP 裝置搜尋
status-starting-slimproto = 正在啟動 SlimProto 裝置搜尋
status-slimproto-disabled = SlimProto 裝置搜尋已停用
status-loaded-config = 已載入設定 -c { $id }
status-serving-started = 已在連接埠 { $port } 啟動服務...
status-playing-to = 正在播放到 { $name }
status-paused-no-resume = { $name } 已暫停，不會自動恢復播放。
status-shutting-down = 正在關閉 { $name }
status-dry-run-exit = 試執行（dry-run）- 正在結束...
status-new-renderer = 在 { $addr } 找到新的播放裝置 { $name }

# Format / stream size change notifications
info-format-changed = 目前的串流格式已變更為 { $format }
info-streamsize-changed = { $format } 的串流大小已變更為 { $size }

# Warning messages (restart required)
warn-network-changed = 網路已變更為 { $name }，需要重新啟動！！
warn-audio-changed = 音訊來源已變更為 { $name }，需要重新啟動！！
warn-ssdp-changed = SSDP 間隔已變更為 { $interval } 分鐘，需要重新啟動！！
warn-slimproto-changed = SlimProto 支援設定已變更，需要重新啟動！！
warn-log-changed = 記錄等級已變更為 { $level }，需要重新啟動！！

# Audio capture
audio-capturing-from = 正在擷取音訊，來源：{ $name }
audio-default-config = 預設音訊 { $cfg }
audio-capture-format = 音訊擷取取樣格式 = { $fmt }
err-capture-format-stream = 擷取 { $fmt } 音訊串流時發生錯誤：{ $error }
audio-capture-buffer = 正在要求 { $ms } ms（{ $frames } 個音框）的固定擷取緩衝區
audio-capture-buffer-fallback = 固定擷取緩衝區遭拒（{ $error }），改用音訊後端的預設值
err-capture-stream = 擷取音訊輸入串流時發生錯誤 { $error }
audio-capture-receiving = 音訊擷取已開始收到取樣資料。
audio-downmix = 正在將 { $channels } 聲道輸入降混為立體聲以供串流（ITU-R BS.775）

# FLAC encoder
err-flac-cant-start = 無法啟動 FLAC 編碼器
err-flac-start-error = FLAC 編碼器啟動錯誤 { $error }
flac-encoder-end = FLAC 編碼器執行緒：結束。
flac-encoder-silence-end = FLAC 編碼器執行緒（插入近乎靜音的訊號）：結束。
flac-encoder-exit = FLAC 編碼器執行緒已結束。
err-flac-spawn = 無法建立 FLAC 編碼器執行緒：{ $error }。
err-client-too-slow = 用戶端讀取過慢，正在結束串流。

# Silence injection
err-inject-silence-stream = 插入靜音：輸出音訊串流發生錯誤：{ $error }
err-inject-silence-format = 插入靜音：不支援的取樣格式：{ $format }
err-inject-silence-play = 無法播放靜音串流。
err-inject-silence-build = 無法建立靜音串流：{ $error }

# SSDP discovery errors
err-ssdp-no-network = SSDP：設定中沒有使用中的網路。
err-ssdp-parse-ip = SSDP：無法解析本機 IP 位址。
err-ssdp-bind = SSDP：無法繫結至通訊端。
err-ssdp-broadcast = SSDP：無法將通訊端設為廣播模式。
err-ssdp-ttl = SSDP：無法在通訊端設定 DEFAULT_SEARCH_TTL。
err-ssdp-oh-send = SSDP：無法傳送 OpenHome 搜尋訊息
err-ssdp-av-send = SSDP：無法傳送 AV Transport 搜尋訊息

# Process priority
priority-nice = 目前以 nice 值 -10 執行
priority-above-normal = 目前以 ABOVE_NORMAL_PRIORITY_CLASS 執行
err-priority-windows = 無法將處理程序優先順序設為 ABOVE_NORMAL，錯誤={ $error }
err-priority-linux = 抱歉，您沒有提高優先順序的權限...

# Error messages
err-no-audio-device = 找不到預設音訊裝置！
warn-local-address-fallback = 找不到網際網路路由，改用區域網路位址 { $addr }
err-local-address-loopback = 無法取得區域網路位址！只能在 { $addr } 上串流
err-capture-audio = 無法擷取音訊...請檢查設定。
err-play-stream = 無法播放音訊串流。
err-inject-silence = 無法插入靜音！！
err-ssdp-spawn = 無法建立 SSDP 裝置搜尋執行緒：{ $error }
err-rms-spawn = 無法建立 RMS 監測執行緒：{ $error }
err-server-spawn = 無法建立 HTTP 串流伺服器執行緒：{ $error }

# Debug build indicator
debug-build-warning = 正在執行偵錯（DEBUG）版本 => 記錄等級已設為 DEBUG！

# CLI: audio source discovery
cli-found-audio-source = 找到音訊來源：索引 = { $index }，名稱 = { $name }
cli-selected-audio-source-idx = 已選擇音訊來源：{ $name }[#{ $index }]
cli-selected-audio-source = 已選擇音訊來源：{ $name }
cli-selected-audio-source-pos = 已選擇音訊來源：{ $name }:{ $pos }

# CLI: network / renderer discovery
cli-found-network = 找到網路：{ $ip }
cli-available-renderer = 可用的播放裝置 #{ $n }：{ $name }，位於 { $addr }
cli-default-renderer-ip = 預設播放裝置 IP：{ $ip } => { $addr }
cli-active-renderer = 使用中的播放裝置：{ $name } => { $addr }
cli-default-player-ip = 預設播放器 IP = { $ip }
cli-no-renderers = 找不到任何播放裝置！！！

# CLI: Ctrl-C shutdown
cli-received-ctrlc = 收到 ^C -> 正在結束。
cli-ctrlc-stopping = ^C：正在停止串流到 { $name }
cli-ctrlc-no-connections = ^C：沒有使用中的 HTTP 串流連線
cli-ctrlc-timeout = ^C：等待 HTTP 串流關閉逾時 - 正在結束。

# Streaming server messages
srv-listening = 串流伺服器正在監聽 http://{ $addr }/stream/swyh.wav
srv-default-streaming = 預設串流取樣率：{ $rate }，每個取樣的位元數：{ $bps }，格式：{ $format }
srv-start-error = 啟動伺服器執行緒時發生錯誤：{ $error }
srv-thread-error = 伺服器執行緒因錯誤而結束：{ $error }
srv-streaming-request = 來自 { $addr } 的串流要求 { $url }
srv-feedback-error = HTTP 伺服器：寫入回饋通道時發生錯誤 { $error }
srv-streaming-info = 正在串流 { $audio }，輸入取樣格式 { $fmt }，聲道數=2，取樣率={ $rate }，位元數 = { $bps }，目的地 { $addr }
srv-http-terminated = =>與 { $addr } 的 HTTP 連線已終止 [{ $error }]
srv-streaming-ended = 到 { $addr } 的串流已結束
srv-head-terminated = =>與 { $addr } 的 HTTP HEAD 連線已終止 [{ $error }]
srv-unsupported-method = 不支援的 HTTP 方法要求 { $method }，來自 { $addr }
srv-bad-request = 無法辨識的要求 '{ $url }'，來自 '{ $addr }'
srv-stream-terminated = =>與 { $addr } 的 HTTP 串流要求已終止 [{ $error }]

srv-range-not-satisfiable = 無法滿足來自 { $addr } 的範圍要求，回應 416

# About dialog
btn-about = 關於...
about-title = 關於 swyh-rs
about-tagline = Stream What You Hear，以 Rust 撰寫
about-fltk = swyh-rs 透過 fltk-rs 使用 FLTK 圖形介面工具組 (https://www.fltk.org)。
about-third-party = 第三方授權條款：請參閱 THIRD-PARTY-LICENSES.md
