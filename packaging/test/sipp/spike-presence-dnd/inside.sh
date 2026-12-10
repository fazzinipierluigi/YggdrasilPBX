#!/usr/bin/env bash
# Eseguito DENTRO il container della prova (run.sh): estrae Asterisk, scrive
# una configurazione minima (stesse directory, moduli, `channelvars` di ARI e
# features.conf di asterisk_config.rs, più pjsip, dialplan, code, caselle
# vocali e ARI della prova), avvia Asterisk e lancia spike.py.
set -euo pipefail

ast=/opt/asterisk
var=/var/ast
etc=/etc/ast
mkdir -p "$ast" "$var"/{spool,run,log} "$etc"
tar -xzf /dist/asterisk.tar.gz -C "$ast"

cat > "$etc/asterisk.conf" <<CONF
[directories]
astetcdir => $etc
astmoddir => $ast/modules
astvarlibdir => $var
astdbdir => $var
astkeydir => $var
astdatadir => $ast/data
astagidir => $var/agi-bin
astspooldir => $var/spool
astrundir => $var/run
astlogdir => $var/log
CONF
printf '[modules]\nautoload = yes\n' > "$etc/modules.conf"
printf '[general]\nenabled = yes\nbindaddr = 127.0.0.1\nbindport = 8088\n' > "$etc/http.conf"
printf '[general]\nenabled = yes\nchannelvars = CHANNEL(linkedid)\n\n[spike]\ntype = user\nread_only = no\npassword = spike\n' > "$etc/ari.conf"
printf '[general]\nenabled = no\n' > "$etc/manager.conf"
printf '[default]\nmode = files\ndirectory = %s\n' "$ast/data/moh" > "$etc/musiconhold.conf"
printf '[general]\ndateformat = %%T.%%3q\n\n[logfiles]\nfull => notice,warning,error,verbose(4),debug(0)\n' > "$etc/logger.conf"
# features.conf del prodotto (FEATURES_CONF_TEXT di asterisk_config.rs).
printf '[general]\nrecordingfailsound = beeperr\n\n[featuremap]\nautomixmon => *1\n\n[applicationmap]\nygg_recdeny => *1,self,Playback,beeperr\n' > "$etc/features.conf"
printf '[general]\nformat = wav\n\n[tenant-acme]\n101 => 1234,Luigi\n' > "$etc/voicemail.conf"
# Coda 500 come la scrive config_gen_apps.rs: operatori come Local verso
# sys_agent, state_interface sull'hint di sys_agent, ringinuse = no, e con
# l'uscita «nessun operatore» joinempty/leavewhenempty.
cat > "$etc/queues.conf" <<'CONF'
[general]
persistentmembers = no

[acme-500]
strategy = ringall
timeout = 15
retry = 1
wrapuptime = 0
ringinuse = no
musicclass = default
announce-frequency = 0
announce-position = no
announce-holdtime = no
joinempty = paused,unavailable,invalid
leavewhenempty = paused,unavailable,invalid
member => Local/102@tenant-acme-sys_agent/n,0,102,hint:102@tenant-acme-sys_agent
member => Local/104@tenant-acme-sys_agent/n,0,104,hint:104@tenant-acme-sys_agent

; Fix round 1 del Task 2: 501 con il solo operatore non registrato 106, 502
; con il solo 102 (registrato).
[acme-501]
strategy = ringall
timeout = 15
retry = 1
wrapuptime = 0
ringinuse = no
musicclass = default
announce-frequency = 0
announce-position = no
announce-holdtime = no
joinempty = paused,unavailable,invalid
leavewhenempty = paused,unavailable,invalid
member => Local/106@tenant-acme-sys_agent/n,0,106,hint:106@tenant-acme-sys_agent

[acme-502]
strategy = ringall
timeout = 15
retry = 1
wrapuptime = 0
ringinuse = no
musicclass = default
announce-frequency = 0
announce-position = no
announce-holdtime = no
joinempty = paused,unavailable,invalid
leavewhenempty = paused,unavailable,invalid
member => Local/102@tenant-acme-sys_agent/n,0,102,hint:102@tenant-acme-sys_agent
CONF
cp /spike/pjsip.conf /spike/extensions.conf "$etc/"

"$ast/asterisk" -C "$etc/asterisk.conf" -f > "$var/log/stdout.log" 2>&1 &
for _ in $(seq 1 60); do
    if curl -sf -u spike:spike http://127.0.0.1:8088/ari/asterisk/info > /dev/null 2>&1; then
        break
    fi
    sleep 0.5
done
curl -sf -u spike:spike http://127.0.0.1:8088/ari/asterisk/info | python3 -c 'import json,sys; print("Asterisk", json.load(sys.stdin)["system"]["version"])'
"$ast/asterisk" -C "$etc/asterisk.conf" -rx "pjsip set logger on" > /dev/null

status=0
python3 -I /spike/spike.py "$@" 2>&1 | tee /out/spike.log || status=$?
[ "${PIPESTATUS[0]}" -eq 0 ] || status=${PIPESTATUS[0]}
cp "$var/log/full" /out/asterisk-full.log
"$ast/asterisk" -C "$etc/asterisk.conf" -rx "core stop now" > /dev/null 2>&1 || true
chown -R "$HOST_UID:$HOST_GID" /out
exit "$status"
