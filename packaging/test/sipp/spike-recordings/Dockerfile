# Immagine della prova delle registrazioni (Fase 2, pezzo 6, Task 1):
# Debian 12 (DEBIAN_IMAGE di asterisk-build/versions.env) con Python 3 e il
# client WebSocket del sistema, come le prove dei pezzi 4 e 5 (stessa immagine).
# Asterisk arriva dal tarball montato in sola lettura ed è estratto nel
# container; nessun pacchetto per Asterisk.
ARG BASE
FROM ${BASE}
RUN apt-get update \
    && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
        python3 python3-websocket curl ca-certificates \
    && rm -rf /var/lib/apt/lists/*
CMD ["sleep", "infinity"]
