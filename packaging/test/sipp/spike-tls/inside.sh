#!/usr/bin/env bash
# Eseguito DENTRO il container di Asterisk della prova del SIP su TLS e SRTP
# (run.sh), come quello della prova della sicurezza: estrae Asterisk, scrive
# una configurazione minima (stesse directory di asterisk_config.rs,
# autoload = yes, ARI su 127.0.0.1), copia i certificati della prova in
# /etc/ast/tls (0700, file 0600 di yggdrasil, come <config_dir>/tls/ della
# spec §8.3), avvia Asterisk come utente non root «yggdrasil» con umask 0022
# e resta in attesa: le prove le guida run.sh dall'host con docker exec.
set -euo pipefail

ast=/opt/asterisk
var=/var/ast
etc=/etc/ast
mkdir -p "$ast" "$var"/{spool,run,log} "$etc"
tar -xzf /dist/asterisk.tar.gz -C "$ast"

id yggdrasil > /dev/null 2>&1 || useradd --system --user-group --no-create-home \
    --home-dir /var/lib/yggdrasil --shell /usr/sbin/nologin yggdrasil
umask 0022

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
cp /spike/pjsip.conf /spike/extensions.conf /spike/logger.conf "$etc/"
printf 'exten => _[*#+0-9]!,1,Goto(${YGG_SECURE_CTX},${EXTEN},1)\n' > "$etc/guard.conf"
install -d -m 0700 "$etc/tls"
for f in ca1.crt pbx-a.crt pbx-a.key pbx-b.crt pbx-b.key; do
    install -m 0600 "/spike/out/certs/$f" "$etc/tls/$f"
done
chown -R yggdrasil:yggdrasil "$var" "$etc"

rm -f "$var/run/pronto"
runuser -u yggdrasil -- "$ast/asterisk" -C "$etc/asterisk.conf" -f > "$var/log/stdout.log" 2>&1 &
for _ in $(seq 1 60); do
    if curl -sf -u spike:spike http://127.0.0.1:8088/ari/asterisk/info > /dev/null 2>&1; then
        break
    fi
    sleep 0.5
done
curl -sf -u spike:spike http://127.0.0.1:8088/ari/asterisk/info \
    | python3 -c 'import json,sys; print("Asterisk", json.load(sys.stdin)["system"]["version"])'
"$ast/asterisk" -C "$etc/asterisk.conf" -rx "pjsip set logger on" > /dev/null
touch "$var/run/pronto"
exec sleep infinity
