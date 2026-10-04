ARG BASE
FROM ${BASE}
ENV DEBIAN_FRONTEND=noninteractive
# Niente curl né ca-certificates: li deve installare install.sh (è il ramo
# che il test esercita). openssl serve al test per la CA locale di HTTPS.
RUN apt-get update \
    && apt-get install -y --no-install-recommends systemd systemd-sysv dbus openssl python3 procps iproute2 \
    && rm -rf /var/lib/apt/lists/* \
    && systemctl mask getty.target console-getty.service
STOPSIGNAL SIGRTMIN+3
CMD ["/sbin/init"]
