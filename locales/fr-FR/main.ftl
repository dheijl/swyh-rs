# Window title
window-title = swyh-rs UPNP/DLNA streaming V{ $version }

# Configuration panel
config-options = Options de configuration
choose-color-theme = Choisir le thème de couleur
color-theme-label = Thème de couleur : { $name }
widget-style-label = Style des widgets : { $style }
language-label = Langue : { $lang }
warn-language-changed = Langue changée en { $lang }, redémarrage requis !!
warn-widget-style-changed = Style des widgets changé en { $style }, redémarrage requis !!
active-network = Réseau actif : { $addr }
new-network-label = Nouveau réseau : { $name }
audio-source-label = Source audio : { $name }
new-audio-source-label = Nouvelle source audio : { $name }

# Checkboxes and controls
chk-autoresume = Auto-reprise
chk-autoreconnect = Auto-reconnexion
chk-enable-slimproto = Activer SlimProto
chk-enable-ssdp = Activer la découverte SSDP
enable-ssdp-tooltip = Rechercher automatiquement les renderers UPnP/DLNA. Si désactivé, les lecteurs peuvent toujours ouvrir eux-mêmes l'URL du flux (redémarrage requis)
ssdp-interval-label = Intervalle SSDP (min)
ssdp-interval-tooltip = 0 = désactiver la découverte UPnP/DLNA (redémarrage requis)
btn-ssdp-discover = Lancer la découverte SSDP maintenant
log-level-label = Log : { $level }
fmt-label = Format : { $format }
chk-24bit = 24 bits
sample-rate-label = Fréquence (Hz) :
sr-system-default = Défaut système ({ $rate } Hz)
http-port-label = Port HTTP :
chk-use-dither = Dither TPDF 16 bits
chk-inject-silence = Injecter du silence
capture-buffer-label = Tampon de capture :
capture-buffer-default = Par défaut
capture-buffer-tooltip = La valeur par défaut convient à la plupart des systèmes. Utilisez 20 ou 40 ms si swyh-rs consomme beaucoup de CPU avec PulseAudio (par ex. dans une VM sans PipeWire). Redémarrage requis.
strmsize-label = Streamsize : { $size }
buffer-label = Tampon initial (msec) :
latency-reduction-delay-label = Délai de réduction de latence (msec) :
latency-reduction-label = quantité (msec) :
latency-reduction-status-label = Réduction de latence : { $amount } ms après { $delay } ms
chk-rms-monitor = Moniteur RMS
btn-apply-config = Cliquer pour appliquer les changements de configuration
upnp-devices = Périphériques UPNP sur le réseau { $addr }

# Titres des onglets
tab-audio = Audio
tab-network = Réseau
tab-app = App
tab-status = État

# Status messages
status-setup-audio = Configuration des sources audio
status-injecting-silence = Injection de silence dans le flux de sortie
status-starting-ssdp = Démarrage de la découverte SSDP
status-ssdp-interval-zero = Intervalle SSDP 0 => Découverte SSDP ignorée
status-starting-slimproto = Démarrage de la découverte SlimProto
status-slimproto-disabled = Découverte SlimProto désactivée
status-loaded-config = Configuration chargée -c { $id }
status-serving-started = Serveur démarré sur le port { $port }...
status-playing-to = Lecture vers { $name }
status-paused-no-resume = { $name } est en pause, pas de reprise automatique.
status-shutting-down = Arrêt de { $name }
status-dry-run-exit = dry-run - fermeture...
status-new-renderer = Nouveau lecteur { $name } sur { $addr }

# Format / stream size change notifications
info-format-changed = Format de streaming actuel changé en { $format }
info-streamsize-changed = TailleFlux pour { $format } changée en { $size }

# Warning messages (restart required)
warn-network-changed = Réseau changé en { $name }, redémarrage requis !!
warn-audio-changed = Source audio changée en { $name }, redémarrage requis !!
warn-ssdp-changed = Intervalle SSDP changé en { $interval } minutes, redémarrage requis !!
warn-slimproto-changed = Support SlimProto modifié, redémarrage requis !!
warn-log-changed = Niveau de log changé en { $level }, redémarrage requis !!

# Audio capture
audio-capturing-from = Capture audio depuis : { $name }
audio-default-config = Audio par défaut { $cfg }
audio-capture-format = Format d'échantillon audio = { $fmt }
err-capture-format-stream = Erreur lors de la capture du flux audio { $fmt } : { $error }
audio-capture-buffer = Demande d'un tampon de capture fixe de { $ms } ms ({ $frames } trames)
audio-capture-buffer-fallback = Tampon de capture fixe refusé ({ $error }), utilisation de la valeur par défaut du backend audio
err-capture-stream = Erreur { $error } lors de la capture du flux d'entrée audio
audio-capture-receiving = La capture audio reçoit maintenant des échantillons.

# FLAC encoder
err-flac-cant-start = Impossible de démarrer l'encodeur FLAC
err-flac-start-error = Erreur de démarrage de l'encodeur Flac { $error }
flac-encoder-end = Thread encodeur Flac : fin.
flac-encoder-silence-end = Thread encodeur Flac (injection de quasi-silence) : fin.
flac-encoder-exit = Thread encodeur Flac terminé.
err-flac-spawn = Échec du démarrage du thread encodeur Flac : { $error }.
err-client-too-slow = Le client lit trop lentement, fin du flux.

# Silence injection
err-inject-silence-stream = Injection de silence : une erreur s'est produite sur le flux audio de sortie : { $error }
err-inject-silence-format = Injection de silence : format d'échantillon non pris en charge : { $format }
err-inject-silence-play = Impossible de lire le flux d'injection de silence.
err-inject-silence-build = Impossible de créer le flux d'injection de silence : { $error }

# SSDP discovery errors
err-ssdp-no-network = SSDP : aucun réseau actif dans la configuration.
err-ssdp-parse-ip = SSDP : impossible d'analyser l'adresse IP locale.
err-ssdp-bind = SSDP : impossible de lier au socket.
err-ssdp-broadcast = SSDP : impossible de configurer le socket en broadcast.
err-ssdp-ttl = SSDP : impossible de définir DEFAULT_SEARCH_TTL sur le socket.
err-ssdp-oh-send = SSDP : impossible d'envoyer le message de découverte OpenHome
err-ssdp-av-send = SSDP : impossible d'envoyer le message de découverte AV Transport

# Process priority
priority-nice = Maintenant actif avec la valeur nice -10
priority-above-normal = Maintenant actif avec ABOVE_NORMAL_PRIORITY_CLASS
err-priority-windows = Échec de la définition de la priorité du processus à ABOVE_NORMAL, erreur={ $error }
err-priority-linux = Désolé, vous n'avez pas les permissions pour augmenter la priorité...

# Error messages
err-no-audio-device = Aucun périphérique audio par défaut trouvé !
warn-local-address-fallback = Aucune route vers Internet trouvée, utilisation de l'adresse réseau locale { $addr }
err-local-address-loopback = Impossible d'obtenir l'adresse réseau locale ! Streaming disponible uniquement sur { $addr }
err-capture-audio = Impossible de capturer l'audio... Veuillez vérifier la configuration.
err-play-stream = Impossible de lire le flux audio.
err-inject-silence = Impossible d'injecter du silence !!
err-ssdp-spawn = Impossible de démarrer le thread de découverte SSDP : { $error }
err-rms-spawn = Impossible de démarrer le thread du moniteur RMS : { $error }
err-server-spawn = Impossible de démarrer le thread du serveur HTTP de streaming : { $error }

# Debug build indicator
debug-build-warning = Exécution en mode DEBUG => niveau de log défini sur DEBUG !

# CLI: audio source discovery
cli-found-audio-source = Source audio trouvée : index = { $index }, nom = { $name }
cli-selected-audio-source-idx = Source audio sélectionnée : { $name }[#{ $index }]
cli-selected-audio-source = Source audio sélectionnée : { $name }
cli-selected-audio-source-pos = Source audio sélectionnée : { $name }:{ $pos }

# CLI: network / renderer discovery
cli-found-network = Réseau trouvé : { $ip }
cli-available-renderer = Lecteur disponible #{ $n } : { $name } sur { $addr }
cli-default-renderer-ip = IP du lecteur par défaut : { $ip } => { $addr }
cli-active-renderer = Lecteur actif : { $name } => { $addr }
cli-default-player-ip = IP du lecteur par défaut = { $ip }
cli-no-renderers = Aucun lecteur trouvé !!!

# CLI: Ctrl-C shutdown
cli-received-ctrlc = ^C reçu -> fermeture.
cli-ctrlc-stopping = ^C : Arrêt du streaming vers { $name }
cli-ctrlc-no-connections = ^C : Aucune connexion HTTP de streaming active
cli-ctrlc-timeout = ^C : Délai d'attente dépassé pour l'arrêt du streaming HTTP - fermeture.

# Streaming server messages
srv-listening = Le serveur de streaming écoute sur http://{ $addr }/stream/swyh.wav
srv-default-streaming = Fréquence d'échantillonnage par défaut : { $rate }, bits par échantillon : { $bps }, format : { $format }
srv-start-error = Erreur lors du démarrage du thread serveur : { $error }
srv-thread-error = Le thread serveur s'est terminé avec l'erreur { $error }
srv-streaming-request = Requête de streaming { $url } depuis { $addr }
srv-feedback-error = Serveur HTTP : erreur d'écriture sur le canal de retour { $error }
srv-streaming-info = Streaming { $audio }, format d'échantillon d'entrée { $fmt }, canaux=2, fréquence={ $rate }, bps = { $bps }, vers { $addr }
srv-http-terminated = =>Connexion HTTP avec { $addr } terminée [{ $error }]
srv-streaming-ended = Le streaming vers { $addr } est terminé
srv-head-terminated = =>Connexion HTTP HEAD avec { $addr } terminée [{ $error }]
srv-unsupported-method = Méthode HTTP non prise en charge { $method } depuis { $addr }
srv-bad-request = Requête non reconnue '{ $url }' depuis '{ $addr }'
srv-stream-terminated = =>Requête de streaming HTTP avec { $addr } terminée [{ $error }]

srv-range-not-satisfiable = Requête de plage de { $addr } non satisfaisable, réponse 416
audio-downmix = Mixage de l'entrée à { $channels } canaux vers stéréo pour la diffusion (ITU-R BS.775)

# About dialog
btn-about = À propos...
about-title = À propos de swyh-rs
about-tagline = Stream What You Hear, écrit en Rust
about-fltk = swyh-rs utilise la boîte à outils graphique FLTK (https://www.fltk.org) via fltk-rs.
about-third-party = Licences tierces : voir THIRD-PARTY-LICENSES.md
