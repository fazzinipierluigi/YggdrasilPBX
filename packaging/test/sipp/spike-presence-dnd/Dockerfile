# Immagine della prova della presenza e del non disturbare (Fase 4, pezzo 6,
# Task 1): Debian 12 (DEBIAN_IMAGE di asterisk-build/versions.env) con
# Python 3, il client WebSocket del sistema e SIPp (stessa versione fissata
# dell'immagine di packaging/test/sipp) per il SUBSCRIBE `as-feature-event`
# della V1. Asterisk arriva dal tarball montato in sola lettura ed è estratto
# nel container.
ARG BASE
FROM ${BASE}
RUN apt-get update \
    && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
        python3 python3-websocket curl ca-certificates sip-tester=1:3.6.1-1+b2 \
    && rm -rf /var/lib/apt/lists/*
CMD ["sleep", "infinity"]
