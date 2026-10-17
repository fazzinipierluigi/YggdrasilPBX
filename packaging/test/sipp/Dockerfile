# Immagine SIPp del test di installazione (packaging/install-test.sh): Debian
# 12 con il pacchetto sip-tester a versione fissata (`apt-cache policy
# sip-tester` nel container: 1:3.6.1-1+b2). BASE è DEBIAN_IMAGE di
# asterisk-build/versions.env (debian 12 per digest). Gli scenari e run.sh
# arrivano con un bind mount in sola lettura su /sipp.
ARG BASE
FROM ${BASE}
RUN apt-get update \
    && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
        sip-tester=1:3.6.1-1+b2 \
    && rm -rf /var/lib/apt/lists/*
RUN mkdir /work
CMD ["sleep", "infinity"]
