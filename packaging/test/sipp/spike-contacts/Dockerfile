# Immagine della prova della rubrica (Fase 3, pezzo 6, Task 1): Debian 12 di
# BASE con Python 3, curl e SIPp (sip-tester). Asterisk arriva dal tarball
# della release montato in sola lettura; il server HTTP di prova, Asterisk,
# il telefono dell'interno (UAS) e il «provider» (UAC) girano tutti qui,
# su 127.0.0.1 con porte diverse.
ARG BASE
FROM ${BASE}
RUN apt-get update \
    && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
        python3 python3-websocket curl ca-certificates sip-tester procps \
    && rm -rf /var/lib/apt/lists/*
CMD ["sleep", "infinity"]
