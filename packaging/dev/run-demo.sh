#!/usr/bin/env bash
# Demo di sviluppo di Yggdrasil PBX in Docker: un container con systemd in cui
# install.sh installa la release locale (packaging/dist/) e Asterisk
# (asterisk-build/dist/), più un container MongoDB. Il pannello web è
# pubblicato SOLO su 127.0.0.1:$YGGDRASIL_DEMO_PORT (default 8090), pensato
# per un reverse proxy locale in HTTPS (per esempio un virtual host httpd
# https://yggdrasil.local -> http://127.0.0.1:8090 con X-Forwarded-Proto
# https). Il cookie di sessione di Yggdrasil è sempre Secure: in HTTP il
# browser lo accetta solo da localhost (http://localhost:8090), non da un
# nome come yggdrasil.local.
#
#   packaging/dev/run-demo.sh build    compila la release (build-release.sh)
#   packaging/dev/run-demo.sh start    crea la demo la prima volta, poi la riavvia
#   packaging/dev/run-demo.sh stop     ferma i container, i dati restano
#   packaging/dev/run-demo.sh status   stato dei container e del servizio
#   packaging/dev/run-demo.sh logs     log del servizio (journalctl -f)
#   packaging/dev/run-demo.sh tui      apre la TUI nel container
#   packaging/dev/run-demo.sh seed     dati d'esempio (interni, coda, trunk, rotte,
#                                      classe di servizio, postazione 104 e PIN
#                                      2468 di 102, orari, regole delle rotte,
#                                      listini e limite, audio, IVR, ring group,
#                                      operatori dinamici, follow-me, lotto di
#                                      parcheggio con due slot occupati, paging,
#                                      filtro segretaria, casella vocale di 101
#                                      con due messaggi, sala 850 con due
#                                      persone, 15 chiamate nel registro, 4
#                                      registrazioni con file di prova,
#                                      provisioning di piattaforma e un
#                                      telefono sconosciuto); si può ripetere
#   packaging/dev/run-demo.sh shots [dir]  screenshot di tutte le pagine (Node e
#                                      chromium sull'host; default ./ui-shots;
#                                      YGGDRASIL_DEMO_URL, default http://localhost:8090)
#   packaging/dev/run-demo.sh reset    rimuove container, volume e immagine
#
# Variabili (facoltative):
#   YGGDRASIL_DEMO_KEY      chiave privata di firma per "build" (default
#                           ~/.config/yggdrasil-dev/asterisk-signing.priv; solo
#                           il percorso, il file non viene letto da qui)
#   YGGDRASIL_VERIFY_KEY    chiave pubblica di firma (default
#                           ~/.config/yggdrasil-dev/asterisk-signing.pub)
#   YGGDRASIL_DEMO_PORT     porta del pannello web (default 8090)
#
# Solo per sviluppo: credenziali note (admin / mrossi, password
# "password123"), MongoDB senza autenticazione, container --privileged per
# systemd. Nulla viene installato sull'host.
set -euo pipefail
export LC_ALL=C

here=$(cd "$(dirname "$0")" && pwd)
packaging=$(cd "$here/.." && pwd)
repo=$(cd "$packaging/.." && pwd)

port="${YGGDRASIL_DEMO_PORT:-8090}"
sign_key="${YGGDRASIL_DEMO_KEY:-$HOME/.config/yggdrasil-dev/asterisk-signing.priv}"
verify_key="${YGGDRASIL_VERIFY_KEY:-$HOME/.config/yggdrasil-dev/asterisk-signing.pub}"
tenant=demo
password=password123

name=yggdrasil-demo
mongo_name=yggdrasil-demo-mongo
mongo_volume=yggdrasil-demo-mongo-data
network=yggdrasil-demo
image=yggdrasil-demo:debian-12
work="$packaging/dist/demo"

# shellcheck source=../../asterisk-build/versions.env
. "$repo/asterisk-build/versions.env"
version=$(sed -n '/^\[package\]/,/^\[/{s/^version = "\(.*\)"$/\1/p}' "$repo/crates/yggdrasil-server/Cargo.toml" | head -n1)
tarball="$packaging/dist/yggdrasil-$version-linux-x86_64.tar.gz"
tool="$packaging/dist/yggdrasil-sign-linux-x86_64"
asterisk="$repo/asterisk-build/dist/asterisk-$ASTERISK_VERSION-linux-x86_64.tar.gz"

die() {
    echo "run-demo.sh: $*" >&2
    exit 1
}

exists() { docker container inspect "$1" >/dev/null 2>&1; }
running() { [ "$(docker container inspect -f '{{.State.Running}}' "$1" 2>/dev/null)" = "true" ]; }

build() {
    [ -f "$sign_key" ] || die "chiave privata di firma non trovata: $sign_key (YGGDRASIL_DEMO_KEY)"
    YGGDRASIL_SIGNING_KEY="$sign_key" "$packaging/build-release.sh"
}

check_artifacts() {
    local f
    for f in "$tarball" "$tool" "$tool.sha256" "$asterisk"; do
        [ -f "$f" ] || die "artefatto mancante: $f (release: 'run-demo.sh build'; Asterisk: asterisk-build/build.sh)"
    done
    [ -f "$verify_key" ] || die "chiave pubblica di firma non trovata: $verify_key (YGGDRASIL_VERIFY_KEY)"
    [ "$(wc -c <"$verify_key")" -eq 32 ] || die "$verify_key non è una chiave pubblica di 32 byte"
    # Avviso, non errore: una release più vecchia dell'ultimo commit non
    # contiene le ultime modifiche.
    local built head
    built=$(stat -c %Y "$tarball")
    head=$(git -C "$repo" log -1 --format=%ct)
    if [ "$built" -lt "$head" ]; then
        echo "attenzione: $(basename "$tarball") è più vecchio dell'ultimo commit; 'run-demo.sh build' per ricompilarlo" >&2
    fi
}

# demo_exec <argomenti di docker exec...>: comando nel container della demo
# con le variabili che servono a demo-provision.sh.
demo_exec() {
    docker exec \
        -e YGGDRASIL_VERSION="$version" -e ASTERISK_VERSION="$ASTERISK_VERSION" \
        -e VERIFY_TOOL_SHA256="$(awk 'NR == 1 { print $1 }' "$tool.sha256")" \
        -e PUBLIC_KEY_B64="$(base64 -w0 <"$verify_key")" \
        -e DEMO_PORT="$port" -e DEMO_TENANT="$tenant" -e DEMO_PASSWORD="$password" \
        "$@"
}

# seed_cdr: 15 chiamate in tenant_demo.cdr (forma di cdr/record.rs), scritte
# con mongosh del container MongoDB. _id fissi e $setOnInsert: ripetibile.
seed_cdr() {
    docker exec -i "$mongo_name" mongosh --quiet tenant_demo --file /dev/stdin <<'JSEOF'
const now = Date.now();
const L = (n) => NumberLong(String(n));
const ext = (n, name) => ({ kind: "extension", number: n, name: name, e164: null, country: null });
const out = (n, e164, country) => ({ kind: "external", number: n, name: null, e164: e164, country: country });
const did = (n) => ({ kind: "tenant_number", number: n, name: null, e164: null, country: null });
const step = (off, kind, subject, sk, outcome, dur, detail) => ({
  offset_ms: L(off), kind: kind, subject: subject, subject_kind: sk,
  outcome: outcome, duration_ms: dur === null ? null : L(dur), detail: detail });
const mario = ext("101", "Mario Rossi"), lucia = ext("102", "Lucia Bianchi"), rec = ext("103", "Reception");
// [minuti fa, direzione, chiamante, chiamato, esito, risposto da, durata totale s, parlato s, passi]
const calls = [
  [5, "internal", mario, lucia, "answered", "102", 94, 88, [
    step(0, "ring", "102", "extension", "risposto", 6000, null)]],
  [22, "internal", lucia, rec, "no_answer", null, 30, 0, [
    step(0, "ring", "103", "extension", "nessuna risposta", 30000, null)]],
  [47, "internal", rec, mario, "busy", null, 4, 0, [
    step(0, "ring", "101", "extension", "occupato", 4000, null)]],
  [65, "outbound", mario, out("0612345678", "+390612345678", "IT"), "answered", null, 312, 305, [
    step(0, "outbound_route", "esterne", "tenant_number", null, null, "_0X."),
    step(200, "outbound_trunk", "provider_demo", "tenant_number", "risposto", 311000, null)]],
  [90, "outbound", lucia, out("0287654321", "+390287654321", "IT"), "no_answer", null, 45, 0, [
    step(0, "outbound_route", "esterne", "tenant_number", null, null, "_0X."),
    step(200, "outbound_trunk", "provider_demo", "tenant_number", "nessuna risposta", 44000, null)]],
  [130, "outbound", mario, out("00442079460958", "+442079460958", "GB"), "failed", null, 3, 0, [
    step(0, "outbound_route", "esterne", "tenant_number", null, null, "_0X."),
    step(150, "outbound_trunk", "provider_demo", "tenant_number", "non raggiungibile", 2500, "503")]],
  [180, "inbound", out("3331234567", "+393331234567", "IT"), did("0212345678"), "answered", "102", 258, 241, [
    step(0, "inbound_trunk", "provider_demo", "tenant_number", null, null, null),
    step(100, "inbound_route", "centralino", "tenant_number", null, null, "coda 800"),
    step(200, "queue_enter", "800", "tenant_number", null, null, null),
    step(9000, "queue_leave", "800", "tenant_number", "risposta", 8800, null),
    step(9100, "ring", "102", "extension", "risposto", 6000, null)]],
  [240, "inbound", out("3479876543", "+393479876543", "IT"), did("0212345678"), "lost_in_queue", null, 62, 0, [
    step(0, "inbound_trunk", "provider_demo", "tenant_number", null, null, null),
    step(100, "inbound_route", "centralino", "tenant_number", null, null, "coda 800"),
    step(200, "queue_enter", "800", "tenant_number", null, null, null),
    step(61800, "queue_leave", "800", "tenant_number", "persa", 61600, null)]],
  [300, "inbound", out("0698765432", "+390698765432", "IT"), did("0212345678"), "answered", "103", 421, 402, [
    step(0, "inbound_trunk", "provider_demo", "tenant_number", null, null, null),
    step(100, "inbound_route", "centralino", "tenant_number", null, null, "coda 800"),
    step(200, "queue_enter", "800", "tenant_number", null, null, null),
    step(4000, "queue_leave", "800", "tenant_number", "risposta", 3800, null),
    step(4100, "ring", "103", "extension", "risposto", 3000, null),
    step(150000, "transfer", "101", "extension", null, null, "trasferita"),
    step(150100, "ring", "101", "extension", "risposto", 2000, null)]],
  [420, "inbound", out("+4930123456", "+4930123456", "DE"), did("0212345678"), "no_answer", null, 28, 0, [
    step(0, "inbound_trunk", "provider_demo", "tenant_number", null, null, null),
    step(100, "inbound_route", "centralino", "tenant_number", null, null, "coda 800"),
    step(200, "queue_enter", "800", "tenant_number", null, null, null),
    step(27800, "queue_leave", "800", "tenant_number", "persa", 27600, null)]],
  [600, "inbound", out("0255512345", "+390255512345", "IT"), did("0212345678"), "busy", null, 6, 0, [
    step(0, "inbound_trunk", "provider_demo", "tenant_number", null, null, null),
    step(100, "inbound_route", "centralino", "tenant_number", null, null, "coda 800"),
    step(5900, "hangup", "0255512345", "external", "occupato", null, null)]],
  [1500, "outbound", rec, out("0645678901", "+390645678901", "IT"), "answered", null, 1180, 1166, [
    step(0, "outbound_route", "esterne", "tenant_number", null, null, "_0X."),
    step(200, "outbound_trunk", "provider_demo", "tenant_number", "risposto", 1179000, null)]],
  // Instradamento (Fase 2, pezzo 2): regole orarie, failover, trunk pieno.
  [12, "inbound", out("0698123456", "+390698123456", "IT"), did("0212345678"), "answered", "102", 75, 70, [
    step(0, "inbound_trunk", "provider_demo", "tenant_number", null, null, null),
    step(100, "inbound_route", "centralino", "tenant_number", null, null, null),
    step(150, "schedule", "ufficio", "tenant_number", "no", null, "coda 800"),
    step(200, "schedule", "pranzo", "tenant_number", "sì", null, "interno 102"),
    step(300, "ring", "102", "extension", "risposto", 4000, null)]],
  [35, "outbound", mario, out("00493012345678", "+493012345678", "DE"), "answered", null, 140, 131, [
    step(0, "outbound_route", "esterne", "tenant_number", null, null, "_0X."),
    step(150, "trunk_try", "provider_due", "tenant_number", "congestionato", null, "provider_demo"),
    step(400, "outbound_trunk", "provider_demo", "tenant_number", "risposto", 139000, null)]],
  [55, "inbound", out("0233344455", "+390233344455", "IT"), did("0212345678"), "busy", null, 1, 0, [
    step(0, "inbound_trunk", "provider_demo", "tenant_number", null, null, null),
    step(50, "trunk_full", "provider_demo", "tenant_number", null, null, null)]],
];
let created = 0;
calls.forEach((c, i) => {
  const [ago, direction, caller, callee, outcome, answeredBy, totalS, talkS, steps] = c;
  const started = new Date(now - ago * 60000);
  const ended = new Date(started.getTime() + totalS * 1000);
  const answered = talkS > 0 ? new Date(ended.getTime() - talkS * 1000) : null;
  const ids = [caller, callee].filter(p => p.kind === "extension").map(p => p.number);
  const nums = [caller, callee].filter(p => p.kind === "external").flatMap(p => [p.e164, p.number]);
  const id = "demo-seed-" + String(i + 1).padStart(2, "0");
  const r = db.cdr.updateOne({ _id: id }, { $setOnInsert: {
    started_at: started, answered_at: answered, ended_at: ended,
    total_ms: L(totalS * 1000), talk_ms: L(talkS * 1000), direction: direction,
    caller: caller, callee: callee, outcome: outcome, answered_by: answeredBy,
    incomplete: false, steps: steps, search_numbers: [...new Set(nums)], search_extensions: ids } }, { upsert: true });
  created += r.upsertedCount;
});
print("   registro chiamate: " + created + " nuovi, " + (calls.length - created) + " già presenti");
JSEOF
}

# seed_parked: due slot occupati nel lotto «principale» (una chiamata in
# attesa su 752, una consultazione su 754), scritti con mongosh come le
# righe di parked_calls del runtime, per vedere la vista dal vivo senza
# telefoni. Senza un canale vero non si riprendono: la prima riconciliazione
# (riavvio del servizio o di Asterisk) li toglie. Ripetibile: rinnova gli
# orari.
seed_parked() {
    docker exec -i "$mongo_name" mongosh --quiet tenant_demo --file /dev/stdin <<'JSEOF'
const now = Date.now();
const slots = [
  { slot: 752, state: "parked", caller: "+393331234567", parked_by: "101", ago: 25 },
  { slot: 754, state: "reserved", caller: "", parked_by: "102", ago: 5 },
];
for (const s of slots) {
  db.parked_calls.updateOne({ lot: "principale", slot: s.slot }, { $set: {
    channel: "PJSIP/demo-" + s.slot, state: s.state, parked_by: s.parked_by, caller: s.caller,
    parked_at: new Date(now - s.ago * 1000), deadline: new Date(now + 3600 * 1000), bridge: null } },
    { upsert: true });
}
print("   parcheggio: " + slots.length + " slot occupati in principale");
JSEOF
}

# seed_conference: due persone nella sala «Riunione» (850), un moderatore e
# un partecipante silenziato, scritte con mongosh come le righe di
# conference_sessions del runtime, per vedere la vista dal vivo senza
# telefoni. Senza canali veri i comandi rispondono «non più in sala» o 503.
seed_conference() {
    docker exec -i "$mongo_name" mongosh --quiet tenant_demo --file /dev/stdin <<'JSEOF'
const now = Date.now();
const people = [
  { channel: "demo-conf-1", role: "admin", muted: false, ago: 310 },
  { channel: "demo-conf-2", role: "user", muted: true, ago: 95 },
];
for (const p of people) {
  db.conference_sessions.updateOne({ _id: p.channel }, { $set: {
    room: "850", role: p.role, muted: p.muted, joined_at: new Date(now - p.ago * 1000) } },
    { upsert: true });
}
print("   conferenza: " + people.length + " persone nella sala 850");
JSEOF
}

# seed_recordings: quattro registrazioni (una per origine: coda, tasto *1,
# sala, rotta in uscita) con i passi `recording` nelle chiamate del registro.
# I file sono toni WAV di pochi secondi scritti dal container; quello della
# rotta in uscita manca apposta («File mancante»). Ripetibile.
seed_recordings() {
    local root=/var/lib/yggdrasil/asterisk/asterisk-var/recordings/demo
    local day
    day=$(date -u +%Y/%m/%d)
    docker exec "$name" sh -c 'command -v python3 >/dev/null' ||
        die "python3 manca nel container della demo: serve a seed_recordings per scrivere i file WAV di prova"
    docker exec "$name" sh -c "mkdir -p '$root/$day' && python3 - '$root/$day' <<'PYEOF'
import math, struct, sys, wave
for name, hz, seconds in [('rec-coda.wav', 440, 6), ('rec-tasto.wav', 523, 4), ('rec-sala.wav', 330, 8)]:
    with wave.open(sys.argv[1] + '/' + name, 'wb') as w:
        w.setnchannels(1); w.setsampwidth(2); w.setframerate(8000)
        w.writeframes(b''.join(struct.pack('<h', int(6000 * math.sin(2 * math.pi * hz * i / 8000))) for i in range(8000 * seconds)))
PYEOF
chown -R yggdrasil: /var/lib/yggdrasil/asterisk/asterisk-var/recordings"
    docker exec -i "$mongo_name" mongosh --quiet tenant_demo --file /dev/stdin <<JSEOF
// mrossi ha anche il ruolo «privacy-admin»: registrazioni e dati personali
// non sono nel ruolo del tenant (spec §6).
db.role_assignments.updateOne({ _id: db.users.findOne({ username: "mrossi" })._id },
  { \$addToSet: { role_slugs: "privacy-admin" } });
const now = Date.now();
const day = "demo/$day";
const L = (n) => NumberLong(String(n));
// [id, linkedid, origine, file, minuti fa, durata s, byte, chiamante, chiamato, interni, numeri, mancante]
const recs = [
  ["demo-rec-1", "demo-seed-07", { kind: "queue", id: "800", name: "supporto" }, day + "/rec-coda.wav", 180, 241, 96000, "3331234567", "102", ["102"], ["+393331234567", "3331234567"], false],
  ["demo-rec-2", "demo-seed-01", { kind: "on_demand", extension: "101" }, day + "/rec-tasto.wav", 5, 88, 64000, "101", "102", ["101", "102"], [], false],
  ["demo-rec-3", "demo-conf-seed", { kind: "conference", id: "850", name: "Riunione" }, day + "/rec-sala.wav", 120, 640, 128000, "850", "850", [], [], false],
  ["demo-rec-4", "demo-seed-04", { kind: "outbound_route", id: "esterne", name: "esterne" }, day + "/rec-uscita.wav", 28800, 305, 2440000, "101", "0612345678", ["101"], ["+390612345678", "0612345678"], true],
];
let created = 0;
for (const [id, linkedid, origin, file, ago, dur, size, caller, called, extensions, numbers, missing] of recs) {
  const ended = new Date(now - ago * 60000);
  const r = db.recordings.updateOne({ _id: id }, { \$setOnInsert: {
    linkedid: linkedid, origin: origin, file: file, started_at: new Date(ended.getTime() - dur * 1000),
    ended_at: ended, duration_s: dur, size_bytes: L(size), caller: caller, called: called,
    extensions: extensions, search_numbers: numbers, missing: missing } }, { upsert: true });
  created += r.upsertedCount;
}
const steps = [
  ["demo-seed-07", { offset_ms: L(150), kind: "recording", subject: "supporto", subject_kind: "tenant_number", outcome: null, duration_ms: null, detail: "regola", name: "queue" }],
  ["demo-seed-01", { offset_ms: L(6000), kind: "recording", subject: "101", subject_kind: "extension", outcome: null, duration_ms: null, detail: "tasto", name: "on_demand" }],
  ["demo-seed-04", { offset_ms: L(250), kind: "recording", subject: "esterne", subject_kind: "tenant_number", outcome: null, duration_ms: null, detail: "regola", name: "outbound_route" }],
];
for (const [id, step] of steps) {
  db.cdr.updateOne({ _id: id, "steps.kind": { \$ne: "recording" } }, { \$push: { steps: step } });
}
print("   registrazioni: " + created + " nuove, " + (recs.length - created) + " già presenti");
JSEOF
}

# seed_provisioning: provisioning di piattaforma configurato (URL pubblico e
# host SIP della demo, HTTP in chiaro spento) e un telefono sconosciuto in
# tenant_demo. $setOnInsert: ripetibile, non tocca valori già salvati. Il
# giro dell'indice (60 s) porta la piattaforma nel servizio.
seed_provisioning() {
    docker exec -i "$mongo_name" mongosh --quiet yggdrasil_control --file /dev/stdin <<'JSEOF'
db.platform_config.updateOne(
  { _id: "provisioning" },
  { $setOnInsert: { public_url: "https://pbx.demo.example", sip_host: "pbx.demo.example", allow_plain_http: false } },
  { upsert: true });
JSEOF
    docker exec -i "$mongo_name" mongosh --quiet tenant_demo --file /dev/stdin <<'JSEOF'
const now = new Date();
db.provisioning_unknown.updateOne(
  { _id: "805ec0bb3003" },
  { $setOnInsert: { first_seen: new Date(now.getTime() - 3600000), last_seen: now, ip: "192.168.1.57",
      file: "805ec0bb3003.cfg", user_agent: "Yealink SIP-T46U 108.86.0.70 80:5e:c0:bb:30:03", count: 4 } },
  { upsert: true });
JSEOF
}

seed() {
    running "$name" || die "la demo non è avviata ('run-demo.sh start')"
    running "$mongo_name" || die "MongoDB della demo non è avviato"
    [ -d "$work" ] && cp "$here/demo-provision.sh" "$work/" && chmod 0644 "$work/demo-provision.sh"
    demo_exec "$name" bash /artifacts/demo-provision.sh seed
    seed_cdr
    seed_parked
    seed_conference
    seed_recordings
    seed_provisioning
}

shots() {
    local dir=${1:-./ui-shots}
    command -v node >/dev/null || die "serve Node (>= 22) sull'host"
    node "$here/ui-screenshots.mjs" "$dir"
}

wait_systemd() {
    local i state
    for ((i = 0; i < 60; i++)); do
        state=$(docker exec "$name" systemctl is-system-running 2>/dev/null || true)
        case "$state" in
        running | degraded) return 0 ;;
        esac
        sleep 2
    done
    die "systemd non si è avviato nel container (stato: '$state')"
}

create() {
    check_artifacts
    echo "==> preparazione degli artefatti in $work"
    rm -rf "$work"
    mkdir -p "$work"
    cp "$tarball" "$tool" "$asterisk" "$packaging/install.sh" "$here/demo-provision.sh" "$work/"
    chmod 0755 "$work"
    chmod 0644 "$work"/*
    chmod 0755 "$work/$(basename "$tool")"

    echo "==> immagine $image"
    docker build -q -t "$image" --build-arg BASE=debian:12 \
        -f "$packaging/test/Dockerfile.deb" "$packaging/test" >/dev/null

    docker network inspect "$network" >/dev/null 2>&1 || docker network create "$network" >/dev/null
    if ! exists "$mongo_name"; then
        echo "==> MongoDB ($mongo_name, dati nel volume $mongo_volume)"
        docker run -d --name "$mongo_name" --network "$network" --network-alias mongodb \
            -v "$mongo_volume:/data/db" mongo:8 >/dev/null
    fi

    echo "==> container $name (pannello su 127.0.0.1:$port)"
    docker run -d --name "$name" --hostname yggdrasil-demo --privileged \
        --cgroupns=host -v /sys/fs/cgroup:/sys/fs/cgroup:rw --tmpfs /run --tmpfs /run/lock \
        --network "$network" -p "127.0.0.1:$port:$port" \
        -v "$work:/artifacts:ro" "$image" >/dev/null
    wait_systemd

    echo "==> installazione e setup (alcuni minuti: Asterisk viene scaricato e verificato)"
    if ! demo_exec "$name" bash /artifacts/demo-provision.sh install; then
        die "installazione fallita: 'run-demo.sh logs' o 'docker exec -it $name bash' (log in /root/demo-*.log)"
    fi
}

start() {
    if exists "$name"; then
        echo "==> riavvio della demo esistente"
        exists "$mongo_name" && { running "$mongo_name" || docker start "$mongo_name" >/dev/null; }
        running "$name" || docker start "$name" >/dev/null
        wait_systemd
        demo_exec "$name" bash /artifacts/demo-provision.sh serve
        docker exec "$name" systemctl start yggdrasil
    else
        create
    fi
    cat <<EOF

Demo avviata.
  Pannello:   https://yggdrasil.local (proxy HTTPS verso http://127.0.0.1:$port)
              oppure direttamente http://localhost:$port
  Piattaforma: /platform/login   utente admin   password $password
  Tenant:      /$tenant/login     utente mrossi  password $password
  TUI:         packaging/dev/run-demo.sh tui
  Fermare:     packaging/dev/run-demo.sh stop   (i dati restano; 'reset' li cancella)
EOF
}

stop() {
    exists "$name" && docker stop "$name" >/dev/null
    exists "$mongo_name" && docker stop "$mongo_name" >/dev/null
    echo "demo fermata"
}

status() {
    docker ps -a --filter "name=^yggdrasil-demo" --format '{{.Names}}\t{{.Status}}\t{{.Ports}}'
    if running "$name"; then
        docker exec "$name" systemctl --no-pager --lines=0 status yggdrasil || true
    fi
}

reset() {
    docker rm -f -v "$name" "$mongo_name" >/dev/null 2>&1 || true
    docker volume rm "$mongo_volume" >/dev/null 2>&1 || true
    docker network rm "$network" >/dev/null 2>&1 || true
    docker image rm "$image" >/dev/null 2>&1 || true
    rm -rf "$work"
    echo "demo rimossa"
}

case "${1:-}" in
build) build ;;
start) start ;;
stop) stop ;;
status) status ;;
logs)
    running "$name" || die "la demo non è avviata"
    docker exec -it "$name" journalctl -u yggdrasil -f
    ;;
tui)
    running "$name" || die "la demo non è avviata"
    docker exec -it "$name" /var/lib/yggdrasil/current/yggdrasil tui
    ;;
seed) seed ;;
shots) shots "${2:-}" ;;
reset) reset ;;
*)
    awk 'NR > 1 && /^#/ { sub(/^# ?/, ""); print; next } NR > 1 { exit }' "$0"
    exit 2
    ;;
esac
