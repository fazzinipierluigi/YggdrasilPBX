# Immagine della prova dei comandi sulle chiamate (Fase 4, pezzo 5, Task 1):
# Debian 12 (DEBIAN_IMAGE di asterisk-build/versions.env) con Python 3 e il
# client WebSocket del sistema, come spike-services. Asterisk arriva dal
# tarball montato in sola lettura ed è estratto nel container.
ARG BASE
FROM ${BASE}
RUN apt-get update \
    && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
        python3 python3-websocket curl ca-certificates \
    && rm -rf /var/lib/apt/lists/*
CMD ["sleep", "infinity"]
