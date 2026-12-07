# Immagine della prova del TFTP e del Plug-and-Play (Fase 3, pezzo 5, Task 1):
# Debian 12 di BASE con Python 3, tftp-hpa (client), curl, nftables, capsh
# (libcap2-bin), setpriv (util-linux), iproute2 e SIPp. Asterisk arriva dal
# tarball della release montato in sola lettura (come spike-tls).
ARG BASE
FROM ${BASE}
RUN apt-get update \
    && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
        python3 curl ca-certificates iproute2 nftables libcap2-bin tftp-hpa tcpdump \
    && rm -rf /var/lib/apt/lists/*
CMD ["sleep", "infinity"]
