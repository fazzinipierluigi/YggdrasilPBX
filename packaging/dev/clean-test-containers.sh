#!/usr/bin/env bash
# Rimuove i container MongoDB lasciati dai test (testcontainers).
#
# Il watchdog di testcontainers li rimuove quando un test viene interrotto con
# SIGINT, SIGTERM o SIGQUIT. Un `kill -9` o un crash di Docker li lascia invece
# in giro, nello stato "created" o "exited". Questo script li toglie tutti.
#
# Rimuove solo i container con l'etichetta di testcontainers: quelli di altri
# progetti non vengono toccati. Non lanciarlo mentre una suite di test è in
# corso, perché rimuoverebbe anche i container ancora in uso.
set -euo pipefail

ids=$(docker ps -aq --filter label=org.testcontainers.managed-by=testcontainers)
if [ -z "$ids" ]; then
    echo "Nessun container di test da rimuovere."
    exit 0
fi

count=$(printf '%s\n' $ids | wc -l)
echo "Rimuovo $count container di test..."
# Ogni rimozione richiede qualche secondo: quattro alla volta.
printf '%s\n' $ids | xargs -n 4 -P 4 docker rm -f >/dev/null
echo "Fatto."
