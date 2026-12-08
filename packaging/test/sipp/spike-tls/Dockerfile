# Immagine della prova del SIP su TLS e SRTP (Fase 3, pezzo 4, Task 1): Debian
# 12 di DEBIAN_IMAGE con Python 3, curl, openssl (CA e certificati della prova,
# s_client), iproute2 (ss), SIPp di Debian alla versione del test di
# installazione e pylibsrtp (SRTP del telefono python3). Serve sia al container
# di Asterisk sia ai telefoni. Asterisk arriva dal tarball della release montato
# in sola lettura ed è estratto nel container; nessun pacchetto per Asterisk.
ARG BASE
FROM ${BASE}
RUN apt-get update \
    && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
        python3 curl ca-certificates openssl iproute2 \
        sip-tester=1:3.6.1-1+b2 python3-pylibsrtp=0.8.0-1 \
    && rm -rf /var/lib/apt/lists/*
CMD ["sleep", "infinity"]
