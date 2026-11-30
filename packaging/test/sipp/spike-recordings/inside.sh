#!/usr/bin/env bash
# Eseguito DENTRO il container della prova (run.sh): estrae Asterisk, scrive
# una configurazione minima (stesse directory e moduli di asterisk_config.rs,
# più pjsip, dialplan, features, code e ARI della prova), avvia Asterisk come
# utente non root «yggdrasil» (come lo avvia il supervisore) e lancia
# spike.py. Con «explore» come primo argomento avvia solo Asterisk e resta in
# attesa (per le prove a mano con docker exec).
set -euo pipefail

ast=/opt/asterisk
var=/var/ast
etc=/etc/ast
mkdir -p "$ast" "$var"/{spool/recording,run,log,recordings} "$etc"
tar -xzf /dist/asterisk.tar.gz -C "$ast"

# Utente di servizio come in install.sh: Asterisk è un figlio del supervisore
# e gira con lo stesso utente di yggdrasil. Umask 0022 come systemd.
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
printf '[general]\nenabled = yes\nchannelvars = CHANNEL(linkedid)\n\n[spike]\ntype = user\nread_only = no\npassword = spike\n' > "$etc/ari.conf"
printf '[general]\nenabled = no\n' > "$etc/manager.conf"
printf '[default]\nmode = files\ndirectory = %s\n' "$ast/data/moh" > "$etc/musiconhold.conf"
printf '[general]\ndateformat = %%T.%%3q\n\n[logfiles]\nfull => notice,warning,error,verbose(4),debug(0)\n' > "$etc/logger.conf"
cp /spike/pjsip.conf /spike/extensions.conf /spike/features.conf /spike/queues.conf "$etc/"
chown -R yggdrasil:yggdrasil "$var" "$etc"

runuser -u yggdrasil -- "$ast/asterisk" -C "$etc/asterisk.conf" -f > "$var/log/stdout.log" 2>&1 &
for _ in $(seq 1 60); do
    if curl -sf -u spike:spike http://127.0.0.1:8088/ari/asterisk/info > /dev/null 2>&1; then
        break
    fi
    sleep 0.5
done
curl -sf -u spike:spike http://127.0.0.1:8088/ari/asterisk/info | python3 -c 'import json,sys; print("Asterisk", json.load(sys.stdin)["system"]["version"])'
"$ast/asterisk" -C "$etc/asterisk.conf" -rx "pjsip set logger on" > /dev/null
# Il wrapper del tarball avvia asterisk.bin attraverso il loader
# (comm «ld-linux-x86-64»): si cerca nella riga di comando.
for p in /proc/[0-9]*; do
    case "$(tr '\0' ' ' < "$p/cmdline" 2>/dev/null)" in
        *asterisk.bin*) echo "processo: $(tr '\0' ' ' < "$p/cmdline") utente $(stat -c %U "$p")" ;;
    esac
done

if [ "${1:-}" = explore ]; then
    exec sleep infinity
fi

export AST_BIN="$ast/asterisk" AST_CONF="$etc/asterisk.conf" AST_ETC="$etc" \
    AST_VAR="$var" AST_SPOOL="$var/spool" AST_LOG="$var/log/full"
status=0
python3 -I /spike/spike.py "$@" 2>&1 | tee /out/spike.log || status=$?
[ "${PIPESTATUS[0]}" -eq 0 ] || status=${PIPESTATUS[0]}
cp "$var/log/full" /out/asterisk-full.log
find "$var/recordings" "$var/spool/recording" "$var/spool/monitor" -printf '%M %u:%g %s %p\n' 2>/dev/null \
    | sort -k4 > /out/recordings-tree.txt || true
"$ast/asterisk" -C "$etc/asterisk.conf" -rx "core stop now" > /dev/null 2>&1 || true
chown -R "$HOST_UID:$HOST_GID" /out
exit "$status"
