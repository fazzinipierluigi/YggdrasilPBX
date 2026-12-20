#!/usr/bin/env bash
# Pool persistente dei database dei test degli script (Fase 5, pezzo 6, P1).
#   packaging/dev/db-pool.sh start            avvia (se mancano) tutte le istanze
#   packaging/dev/db-pool.sh ensure <motore>  avvia (se manca) un'istanza
#   packaging/dev/db-pool.sh stop             ferma e rimuove le istanze
#   packaging/dev/db-pool.sh status           istanze e porte
#   packaging/dev/db-pool.sh pull             scarica le immagini fissate (CI)
# Motori: postgres, mysql, mariadb, mssql, mongo.
#
# Una istanza per immagine, sul modello di mongo-pool.sh: container
# `yggdrasil-test-db-<motore>` con l'etichetta org.yggdrasil.test-db-pool=1,
# in ascolto solo su 127.0.0.1, dati su tmpfs (salvo SQL Server, che non
# accetta tmpfs: i suoi dati stanno nel container e spariscono con lui). Il
# file $POOL_DIR/slots ha una riga `<motore> <URI di amministrazione>` per
# istanza; i test (crate yggdrasil-testkit, modulo `db`) lo leggono, creano
# un database a nome casuale e lo cancellano alla fine. Ogni comando prende
# un flock su $POOL_DIR/.lock: due test non creano la stessa istanza insieme.
# Il file del lucchetto non si cancella mai, neanche con `stop`: chi aspetta
# sul vecchio file e chi ne apre uno nuovo terrebbero il lucchetto insieme.
#
# $POOL_DIR è leggibile solo dal proprietario (umask 077, chmod 700): `slots`
# contiene la password di prova e tls/ la chiave della CA. I container non ne
# risentono: docker monta tls/ dall'host come root, e dentro il container
# contano solo i permessi di tls/ e dei suoi file.
#
# Password di prova uguale per tutte le istanze (solo 127.0.0.1, dati
# effimeri); nei comandi `docker exec` viene dalle variabili d'ambiente del
# container, ma `sqlcmd -P` e `mongo -p` la espandono negli argomenti del
# processo, visibili con `ps` sull'host. I comandi dentro i container sono
# `sh -c` POSIX: sul runner di GitHub /bin/sh è dash.
#
# Il certificato di prova (CA propria, SAN DNS db.yggdrasil.test, nessun IP)
# sta in $POOL_DIR/tls e lo usano MySQL (indirizzo letterale con il nome TLS
# imposto) e PostgreSQL (TLS facoltativo: verify-full, verify-ca e require
# del Task 7; le connessioni in chiaro restano ammesse). SQL Server usa un
# certificato RSA della stessa CA e con lo stesso nome (mssql.pem), indicato
# in mssql.conf (`network.tlscert`/`tlskey`) senza forzare la cifratura.
#
# Revisione dei container: un container con un'etichetta
# org.yggdrasil.test-db-rev diversa da quella del motore (assente vale 1) si
# ricrea al prossimo ensure. Si alza quando cambiano gli argomenti di avvio.
set -euo pipefail
umask 077

# Deve coincidere con DEFAULT_DB_POOL_DIR di crates/yggdrasil-testkit/src/db.rs.
POOL_DIR=${YGG_TEST_DB_POOL:-/tmp/yggdrasil-db-pool}
PREFIX=yggdrasil-test-db
LABEL=org.yggdrasil.test-db-pool=1
PASSWORD=YggTest-Db-2026
ENGINES="postgres mysql mariadb mssql mongo"
# Deve coincidere con TLS_NAME di crates/yggdrasil-testkit/src/db.rs.
TLS_NAME=db.yggdrasil.test

# Immagini fissate. SQL Server: ultimo CU 2022 su ubuntu-22.04 al 2026-12-19
# (`docker manifest inspect`).
IMAGE_postgres=postgres:17
IMAGE_mysql=mysql:8.4
IMAGE_mariadb=mariadb:11.4
IMAGE_mssql=mcr.microsoft.com/mssql/server:2022-CU27-ubuntu-22.04
IMAGE_mongo=mongo:5.0.6

# Revisioni per motore (vedi sopra): PostgreSQL 2 con il TLS; MySQL 3 con
# il socket Unix in MYSQL_SOCKET (Task 8); SQL Server 2 con il TLS (Task 9).
REV_postgres=2
REV_mysql=3
REV_mariadb=1
REV_mssql=2
REV_mongo=1
REV_LABEL=org.yggdrasil.test-db-rev

# Socket Unix di MySQL (server e client del container, in /etc/my.cnf),
# annunciato in @@socket: il test
# mysql_never_uses_server_socket ascolta sullo stesso percorso dell'host e
# controlla che il driver non lo segua mai. Deve coincidere con
# MYSQL_SOCKET di crates/yggdrasil-server/tests/it/script_db_mysql.rs.
MYSQL_SOCKET=/tmp/yggdrasil-test-db-mysql.sock

PORT_postgres=27201
PORT_mysql=27202
PORT_mariadb=27203
PORT_mssql=27204
PORT_mongo=27205

image_of() { eval "printf '%s' \"\$IMAGE_$1\""; }
port_of() { eval "printf '%s' \"\$PORT_$1\""; }
rev_of() { eval "printf '%s' \"\$REV_$1\""; }

valid_engine() {
    case " $ENGINES " in
        *" $1 "*) return 0 ;;
        *) return 1 ;;
    esac
}

uri_of() {
    local engine=$1 port
    port=$(port_of "$engine")
    case "$engine" in
        postgres) printf 'postgres://postgres:%s@127.0.0.1:%s/postgres' "$PASSWORD" "$port" ;;
        mysql | mariadb) printf 'mysql://root:%s@127.0.0.1:%s/' "$PASSWORD" "$port" ;;
        mssql) printf 'mssql://sa:%s@127.0.0.1:%s/' "$PASSWORD" "$port" ;;
        mongo) printf 'mongodb://root:%s@127.0.0.1:%s/' "$PASSWORD" "$port" ;;
    esac
}

take_lock() {
    mkdir -p "$POOL_DIR"
    # Anche su un pool creato da una versione precedente dello script.
    chmod 700 "$POOL_DIR"
    exec 9>"$POOL_DIR/.lock"
    flock 9
}

# CA e certificato del server di prova, generati una volta per pool.
make_tls() {
    local dir=$POOL_DIR/tls
    if [ -s "$dir/server.pem" ]; then
        make_mssql_tls
        return 0
    fi
    mkdir -p "$dir"
    openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:P-256 -nodes \
        -keyout "$dir/ca.key" -out "$dir/ca.pem" -days 3650 \
        -subj "/CN=yggdrasil test db CA" \
        -addext "basicConstraints=critical,CA:TRUE" \
        -addext "keyUsage=critical,keyCertSign,cRLSign" 2>/dev/null
    openssl req -newkey ec -pkeyopt ec_paramgen_curve:P-256 -nodes \
        -keyout "$dir/server.key" -out "$dir/server.csr" \
        -subj "/CN=$TLS_NAME" 2>/dev/null
    printf 'subjectAltName=DNS:%s\nbasicConstraints=CA:FALSE\nextendedKeyUsage=serverAuth\n' \
        "$TLS_NAME" > "$dir/server.ext"
    openssl x509 -req -in "$dir/server.csr" -CA "$dir/ca.pem" -CAkey "$dir/ca.key" \
        -CAcreateserial -days 3650 -extfile "$dir/server.ext" -out "$dir/server.pem" 2>/dev/null
    # Leggibili dall'utente del database nel container (chiave di prova);
    # la chiave della CA non serve al container e resta del proprietario.
    chmod 755 "$dir"
    chmod 644 "$dir"/*
    chmod 600 "$dir/ca.key"
    make_mssql_tls
}

# Certificato RSA per SQL Server (stessa CA, stesso nome): SQL Server su
# Linux vuole una chiave RSA.
make_mssql_tls() {
    local dir=$POOL_DIR/tls
    if [ -s "$dir/mssql.pem" ]; then
        return 0
    fi
    openssl req -newkey rsa:2048 -nodes \
        -keyout "$dir/mssql.key" -out "$dir/mssql.csr" \
        -subj "/CN=$TLS_NAME" 2>/dev/null
    openssl x509 -req -in "$dir/mssql.csr" -CA "$dir/ca.pem" -CAkey "$dir/ca.key" \
        -CAcreateserial -days 3650 -extfile "$dir/server.ext" -out "$dir/mssql.pem" 2>/dev/null
    chmod 644 "$dir"/mssql.*
}

# Controllo di salute: un comando `sh -c` POSIX nel container.
health_cmd() {
    case "$1" in
        postgres) printf '%s' 'pg_isready -q -h 127.0.0.1 -U postgres && PGPASSWORD="$POSTGRES_PASSWORD" psql -h 127.0.0.1 -U postgres -tAc "SELECT 1" >/dev/null' ;;
        mysql) printf '%s' 'MYSQL_PWD="$MYSQL_ROOT_PASSWORD" mysql -h 127.0.0.1 -uroot -e "SELECT 1" >/dev/null 2>&1' ;;
        mariadb) printf '%s' 'healthcheck.sh --connect --innodb_initialized >/dev/null 2>&1' ;;
        mssql) printf '%s' '/opt/mssql-tools18/bin/sqlcmd -C -b -l 2 -S 127.0.0.1 -U sa -P "$MSSQL_SA_PASSWORD" -Q "SELECT 1" >/dev/null 2>&1' ;;
        mongo) printf '%s' 'mongo --quiet --port "$YGG_MONGO_PORT" -u root -p "$YGG_DB_PASSWORD" --authenticationDatabase admin --eval "db.hello().isWritablePrimary" 2>/dev/null | grep -q true' ;;
    esac
}

wait_healthy() {
    local engine=$1 name=$PREFIX-$1 cmd
    cmd=$(health_cmd "$engine")
    # SQL Server impiega fino a un minuto al primo avvio.
    for _ in $(seq 1 360); do
        if docker exec "$name" sh -c "$cmd" 2>/dev/null; then
            return 0
        fi
        sleep 0.5
    done
    echo "istanza $name non pronta" >&2
    docker logs --tail 30 "$name" >&2 || true
    return 1
}

# Replica set di un membro, annunciato come localhost:<porta>, e utente root.
# Prima dell'utente vale l'eccezione di localhost di MongoDB.
init_mongo() {
    local name=$PREFIX-mongo
    for _ in $(seq 1 120); do
        if docker exec "$name" sh -c 'mongo --quiet --port "$YGG_MONGO_PORT" --eval "db.runCommand({ping:1}).ok"' 2>/dev/null | grep -q 1; then
            break
        fi
        sleep 0.25
    done
    docker exec "$name" sh -c 'mongo --quiet --port "$YGG_MONGO_PORT" --eval "rs.initiate({_id: \"rs0\", members: [{_id: 0, host: \"localhost:$YGG_MONGO_PORT\"}]}).ok"' >/dev/null
    for _ in $(seq 1 120); do
        if docker exec "$name" sh -c 'mongo --quiet --port "$YGG_MONGO_PORT" --eval "db.hello().isWritablePrimary"' 2>/dev/null | grep -q true; then
            break
        fi
        sleep 0.25
    done
    docker exec "$name" sh -c 'mongo --quiet --port "$YGG_MONGO_PORT" admin --eval "db.createUser({user: \"root\", pwd: \"$YGG_DB_PASSWORD\", roles: [\"root\"]})"' >/dev/null
}

run_container() {
    local engine=$1 name=$PREFIX-$1 port image
    port=$(port_of "$engine")
    image=$(image_of "$engine")
    local common=(-d --name "$name" --label "$LABEL" --label "$REV_LABEL=$(rev_of "$engine")"
        --restart unless-stopped)
    case "$engine" in
        postgres)
            # La chiave del server va copiata: PostgreSQL rifiuta una chiave
            # leggibile da altri (quella del volume è 644).
            make_tls
            docker run "${common[@]}" -p "127.0.0.1:$port:5432" \
                --tmpfs /var/lib/postgresql/data:rw,size=1g --memory 512m \
                -v "$POOL_DIR/tls:/tls:ro" \
                -e POSTGRES_PASSWORD="$PASSWORD" \
                --entrypoint sh "$image" -c \
                'cp /tls/server.key /tmp/server.key && chown postgres:postgres /tmp/server.key && chmod 600 /tmp/server.key && exec docker-entrypoint.sh postgres -c fsync=off -c max_connections=200 -c ssl=on -c ssl_cert_file=/tls/server.pem -c ssl_key_file=/tmp/server.key' >/dev/null
            ;;
        mysql)
            make_tls
            docker run "${common[@]}" -p "127.0.0.1:$port:3306" \
                --tmpfs /var/lib/mysql:rw,size=1g --memory 1g \
                -v "$POOL_DIR/tls:/tls:ro" \
                -e MYSQL_ROOT_PASSWORD="$PASSWORD" \
                -e YGG_MYSQL_SOCKET="$MYSQL_SOCKET" \
                --entrypoint sh "$image" -c \
                'sed -i "s#^socket=.*#socket=$YGG_MYSQL_SOCKET#" /etc/my.cnf && exec docker-entrypoint.sh mysqld --ssl-ca=/tls/ca.pem --ssl-cert=/tls/server.pem --ssl-key=/tls/server.key --innodb-buffer-pool-size=64M --max-connections=200' >/dev/null
            ;;
        mariadb)
            docker run "${common[@]}" -p "127.0.0.1:$port:3306" \
                --tmpfs /var/lib/mysql:rw,size=1g --memory 768m \
                -e MARIADB_ROOT_PASSWORD="$PASSWORD" \
                "$image" --innodb-buffer-pool-size=64M --max-connections=200 >/dev/null
            ;;
        mssql)
            # TLS sul certificato di prova, cifratura non forzata (i test
            # provano anche `encrypt=false`).
            make_tls
            docker run "${common[@]}" -p "127.0.0.1:$port:1433" \
                --memory 2560m \
                -v "$POOL_DIR/tls:/tls:ro" \
                -e ACCEPT_EULA=Y -e MSSQL_SA_PASSWORD="$PASSWORD" \
                -e MSSQL_MEMORY_LIMIT_MB=2048 -e MSSQL_PID=Developer \
                --entrypoint sh "$image" -c \
                'printf "[network]\ntlscert = /tls/mssql.pem\ntlskey = /tls/mssql.key\ntlsprotocols = 1.2\nforceencryption = 0\n" > /var/opt/mssql/mssql.conf && exec /opt/mssql/bin/launch_sqlservr.sh /opt/mssql/bin/sqlservr' >/dev/null
            ;;
        mongo)
            # La porta interna è uguale a quella pubblicata: il membro si
            # annuncia come localhost:<porta> e il driver sull'host lo
            # raggiunge allo stesso indirizzo. Il keyFile (obbligatorio con
            # autenticazione e replica set) nasce nel container.
            docker run "${common[@]}" -p "127.0.0.1:$port:$port" \
                --tmpfs /data/db:rw,size=1g --memory 768m \
                -e YGG_MONGO_PORT="$port" -e YGG_DB_PASSWORD="$PASSWORD" \
                --entrypoint sh "$image" -c \
                'umask 077; head -c 756 /dev/urandom | base64 > /tmp/keyfile; exec mongod --replSet rs0 --keyFile /tmp/keyfile --bind_ip_all --port "$YGG_MONGO_PORT" --wiredTigerCacheSizeGB 0.25' >/dev/null
            ;;
    esac
}

running() {
    [ "$(docker inspect -f '{{.State.Running}}' "$PREFIX-$1" 2>/dev/null)" = true ]
}

# La revisione del container è quella del motore (etichetta assente = 1).
current_rev() {
    local rev
    rev=$(docker inspect -f "{{index .Config.Labels \"$REV_LABEL\"}}" "$PREFIX-$1" 2>/dev/null || true)
    [ "${rev:-1}" = "$(rev_of "$1")" ]
}

has_slot() {
    [ -s "$POOL_DIR/slots" ] && grep -q "^$1 " "$POOL_DIR/slots"
}

# Riscrive la riga del motore nel file slots (scrittura atomica).
set_slot() {
    local engine=$1
    {
        if [ -s "$POOL_DIR/slots" ]; then
            grep -v "^$engine " "$POOL_DIR/slots" || true
        fi
        printf '%s %s\n' "$engine" "$(uri_of "$engine")"
    } > "$POOL_DIR/slots.tmp"
    mv "$POOL_DIR/slots.tmp" "$POOL_DIR/slots"
}

# Controllo di salute di un'istanza già avviata: fino a 5 tentativi a un
# secondo l'uno dall'altro, perché sotto il carico della suite un controllo
# lento non basta a far ricreare un'istanza che altri test stanno usando.
healthy_now() {
    local cmd
    cmd=$(health_cmd "$1")
    for _ in 1 2 3 4 5; do
        if docker exec "$PREFIX-$1" sh -c "$cmd" >/dev/null 2>&1; then
            return 0
        fi
        sleep 1
    done
    return 1
}

ensure_one() {
    local engine=$1
    # In esecuzione e nel file slots non basta: dopo un riavvio del demone
    # docker, `--restart unless-stopped` fa ripartire l'istanza su un tmpfs
    # vuoto (MongoDB senza replica set né utente root) e il file slots resta.
    # Un'istanza che non risponde al controllo di salute si ricrea.
    if running "$engine" && has_slot "$engine" && current_rev "$engine" && healthy_now "$engine"; then
        return 0
    fi
    docker rm -f "$PREFIX-$engine" >/dev/null 2>&1 || true
    run_container "$engine"
    if [ "$engine" = mongo ]; then
        init_mongo
    fi
    wait_healthy "$engine"
    set_slot "$engine"
    echo "istanza $engine pronta su 127.0.0.1:$(port_of "$engine")"
}

stop() {
    local ids
    ids=$(docker ps -aq --filter "label=$LABEL")
    if [ -n "$ids" ]; then
        # shellcheck disable=SC2086
        docker rm -f $ids >/dev/null
    fi
    # Tutto tranne il file del lucchetto, che stop tiene in mano.
    rm -rf "$POOL_DIR/slots" "$POOL_DIR/slots.tmp" "$POOL_DIR/tls"
    echo "pool dei database fermato"
}

status() {
    if [ ! -s "$POOL_DIR/slots" ]; then
        echo "pool dei database non avviato"
        return 0
    fi
    local engine state
    for engine in $ENGINES; do
        state=assente
        if has_slot "$engine"; then
            if running "$engine"; then
                state=attiva
            else
                state=ferma
            fi
        fi
        echo "  $engine 127.0.0.1:$(port_of "$engine") $state"
    done
}

case "${1:-}" in
    start)
        take_lock
        for engine in $ENGINES; do
            ensure_one "$engine"
        done
        ;;
    ensure)
        if [ -z "${2:-}" ] || ! valid_engine "$2"; then
            echo "motore sconosciuto: ${2:-} (uno di: $ENGINES)" >&2
            exit 2
        fi
        take_lock
        ensure_one "$2"
        ;;
    stop)
        take_lock
        stop
        ;;
    status) status ;;
    pull)
        # Nella CI le immagini si scaricano in un passo a sé, prima di
        # avviare il pool: il tempo del download resta fuori dal tetto del
        # giro dei test e un registro irraggiungibile si vede subito.
        for engine in $ENGINES; do
            docker pull --quiet "$(image_of "$engine")"
        done
        ;;
    *)
        echo "uso: $0 start | ensure <motore> | stop | status | pull" >&2
        exit 2
        ;;
esac
