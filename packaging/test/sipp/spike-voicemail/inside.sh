#!/usr/bin/env bash
# Eseguito DENTRO il container della prova (run.sh): estrae Asterisk, scrive
# una configurazione minima (stesse directory e moduli di asterisk_config.rs,
# più pjsip, dialplan, voicemail e ARI della prova), avvia Asterisk e lancia
# spike.py.
set -euo pipefail

ast=/opt/asterisk
var=/var/ast
etc=/etc/ast
mkdir -p "$ast" "$var"/{spool,run,log} "$etc"
tar -xzf /dist/asterisk.tar.gz -C "$ast"

cat > "$etc/asterisk.conf" <<EOT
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
EOT
printf '[modules]\nautoload = yes\n' > "$etc/modules.conf"
printf '[general]\nenabled = yes\nbindaddr = 127.0.0.1\nbindport = 8088\n' > "$etc/http.conf"
printf '[general]\nenabled = yes\n\n[spike]\ntype = user\nread_only = no\npassword = spike\n' > "$etc/ari.conf"
printf '[general]\nenabled = no\n' > "$etc/manager.conf"
printf '[default]\nmode = files\ndirectory = %s\n' "$ast/data/moh" > "$etc/musiconhold.conf"
printf '[general]\ndateformat = %%T.%%3q\n\n[logfiles]\nfull => notice,warning,error,verbose(4),debug(0)\n' > "$etc/logger.conf"
cp /spike/pjsip.conf /spike/extensions.conf "$etc/"
# voicemail.conf come lo scriverà yggdrasil: permessi 0640.
install -m 0640 /spike/voicemail.conf "$etc/voicemail.conf"
cp -p "$etc/voicemail.conf" /out/voicemail.conf.before
stat -c '%a %U:%G %i' "$etc/voicemail.conf" > /out/voicemail.conf.stat.before

"$ast/asterisk" -C "$etc/asterisk.conf" -f > "$var/log/stdout.log" 2>&1 &
for _ in $(seq 1 60); do
    if curl -sf -u spike:spike http://127.0.0.1:8088/ari/asterisk/info > /dev/null 2>&1; then
        break
    fi
    sleep 0.5
done
curl -sf -u spike:spike http://127.0.0.1:8088/ari/asterisk/info | python3 -c 'import json,sys; print("Asterisk", json.load(sys.stdin)["system"]["version"])'
"$ast/asterisk" -C "$etc/asterisk.conf" -rx "pjsip set logger on" > /dev/null

export AST_BIN="$ast/asterisk" AST_CONF="$etc/asterisk.conf" AST_ETC="$etc" \
    AST_SPOOL="$var/spool" AST_LOG="$var/log/full"
status=0
python3 -I /spike/spike.py "$@" 2>&1 | tee /out/spike.log || status=$?
[ "${PIPESTATUS[0]}" -eq 0 ] || status=${PIPESTATUS[0]}
cp "$var/log/full" /out/asterisk-full.log
cp -p "$etc/voicemail.conf" /out/voicemail.conf.after
stat -c '%a %U:%G %i' "$etc/voicemail.conf" > /out/voicemail.conf.stat.after
find "$var/spool/voicemail" -printf '%M %s %p\n' | sort -k3 > /out/spool-tree.txt
"$ast/asterisk" -C "$etc/asterisk.conf" -rx "core stop now" > /dev/null 2>&1 || true
chown -R "$HOST_UID:$HOST_GID" /out
exit "$status"
