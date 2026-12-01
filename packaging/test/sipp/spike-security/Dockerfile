# Immagine della prova della sicurezza (Fase 2, pezzo 7, Task 1): la stessa
# delle prove dei pezzi 4, 5 e 6 (Debian 12 di DEBIAN_IMAGE con Python 3, il
# client WebSocket e curl). Serve sia al container di Asterisk sia ai
# telefoni. Asterisk arriva dal tarball montato in sola lettura ed è estratto
# nel container; nessun pacchetto per Asterisk.
ARG BASE
FROM ${BASE}
RUN apt-get update \
    && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
        python3 python3-websocket curl ca-certificates \
    && rm -rf /var/lib/apt/lists/*
CMD ["sleep", "infinity"]
