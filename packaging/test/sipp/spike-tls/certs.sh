#!/bin/sh
# Eseguito in un container usa e getta della prova (run.sh): genera in /out
# (packaging/test/sipp/spike-tls/out/certs, ignorata da git) due CA e i
# certificati della prova con l'openssl di Debian 12. Mai committati.
#   ca1         CA della prova (quella che Asterisk e i telefoni conoscono)
#   ca2         un'altra CA (certificato di un operatore non fidato)
#   pbx-a       Asterisk, SAN IP 10.1.3.10 (ca1)
#   pbx-b       Asterisk, rinnovo: stessa SAN, chiave e seriale nuovi (ca1)
#   uas-ip      operatore, SAN IP 10.1.3.5 (ca1)
#   uas-name    operatore, SAN DNS other.example (ca1): nome sbagliato per l'IP
#   uas-otherca operatore, SAN IP 10.1.3.5 (ca2)
#   uas-dns     operatore, SAN DNS prov.example (ca1)
set -eu
cd /out
ca() {
    openssl req -x509 -newkey rsa:2048 -nodes -keyout "$1.key" -out "$1.crt" \
        -days 30 -subj "/CN=Ygg spike $1" 2> /dev/null
}
leaf() { # leaf NOME CA SAN
    openssl req -newkey rsa:2048 -nodes -keyout "$1.key" -out "$1.csr" -subj "/CN=$1" 2> /dev/null
    printf 'subjectAltName=%s\nextendedKeyUsage=serverAuth,clientAuth\n' "$3" > "$1.ext"
    openssl x509 -req -in "$1.csr" -CA "$2.crt" -CAkey "$2.key" -CAcreateserial \
        -days 20 -extfile "$1.ext" -out "$1.crt" 2> /dev/null
    rm -f "$1.csr" "$1.ext"
}
ca ca1
ca ca2
leaf pbx-a ca1 IP:10.1.3.10
leaf pbx-b ca1 IP:10.1.3.10
leaf uas-ip ca1 IP:10.1.3.5
leaf uas-name ca1 DNS:other.example
leaf uas-otherca ca2 IP:10.1.3.5
leaf uas-dns ca1 DNS:prov.example
for c in pbx-a pbx-b uas-ip uas-name uas-otherca uas-dns; do
    echo "$c $(openssl x509 -in "$c.crt" -noout -serial)"
done
