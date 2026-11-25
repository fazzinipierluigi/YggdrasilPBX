# Immagine SIPp del test di installazione (packaging/install-test.sh): Debian
# 12 con il pacchetto sip-tester a versione fissata (`apt-cache policy
# sip-tester` nel container: 1:3.6.1-1+b2). BASE è DEBIAN_IMAGE di
# asterisk-build/versions.env (debian 12 per digest). Gli scenari e run.sh
# arrivano con un bind mount in sola lettura su /sipp. python3 (versione
# fissata come sip-tester) serve al telefono del trasferimento assistito
# (attended.py), che SIPp non sa fare: due dialoghi e Replaces.
ARG BASE
FROM ${BASE}
RUN apt-get update \
    && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
        sip-tester=1:3.6.1-1+b2 \
        python3=3.11.2-1+b1 \
    && rm -rf /var/lib/apt/lists/*
RUN mkdir /work
CMD ["sleep", "infinity"]
