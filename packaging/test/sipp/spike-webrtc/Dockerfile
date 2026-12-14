# Immagine della prova WebRTC (Fase 4, pezzo 12a, Task 1): Debian 12
# (DEBIAN_IMAGE di asterisk-build/versions.env) con Python 3 e curl.
# Asterisk arriva dal tarball montato in sola lettura ed è estratto nel
# container; il client WebSocket è in spike.py (sola libreria standard).
ARG BASE
FROM ${BASE}
RUN apt-get update \
    && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
        python3 curl ca-certificates \
    && rm -rf /var/lib/apt/lists/*
CMD ["sleep", "infinity"]
