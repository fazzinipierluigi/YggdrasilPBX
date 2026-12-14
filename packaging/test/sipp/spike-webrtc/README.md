# Prova WebRTC su Asterisk 22.11 (Fase 4, pezzo 12a, Task 1)

Prova usa e getta che scioglie i Dubbi 1-4 del piano
`docs/superpowers/plans/2026-12-14-phase4-webrtc-a.md` su Asterisk reale, in un
container senza rete. Esiti e righe salienti nel registro
`docs/progress/tasks/2026-12-14-prova-webrtc.md`.

```sh
packaging/test/sipp/spike-webrtc/run.sh          # suffisso `.web`
packaging/test/sipp/spike-webrtc/run.sh '~web'   # ripiego del Dubbio 1
```

- `run.sh`: costruisce l'immagine `yggdrasil-spike-webrtc:latest` (Debian 12 con
  Python 3 e curl; serve la rete solo per il `docker build`) e lancia un
  container `ygg-spike-webrtc-<pid>` con `--rm --network none`.
- `inside.sh`: estrae il tarball di `asterisk-build/dist/`, scrive `http.conf`
  come il supervisore (127.0.0.1:8088), sostituisce `@SFX@` in `pjsip.conf` ed
  `extensions.conf` e avvia `spike.py`.
- `pjsip.conf`: `transport-ws` in loopback, telefoni `acme-166`/`acme-167` senza
  autenticazione con contatti statici, dispositivo `acme-166@SFX@` con le
  sezioni del §9.3 della spec.
- `extensions.conf`: squillo del §9.4 (`YGG_WEB` da `PJSIP_AOR`), hint unito,
  `Dial` diretto del dispositivo, chiamata verso C.
- `spike.py` (sola libreria standard): telefoni UDP, client WebSocket verso
  `/ws` con sottoprotocollo `sip`, `REGISTER` con digest MD5, SDP WebRTC finto,
  `INVITE` in entrata e in uscita, chiusura del socket. Stampa `PASS`/`FAIL`;
  codice d'uscita 1 se c'è un `FAIL`.

Gli esiti vanno in `out/` (ignorata da git): `spike.log`, `asterisk-full.log`
(con il logger di PJSIP acceso), `asterisk-stdout.log`. Gli errori
`getaddrinfo`/`Unable to lookup` del log sono del container senza rete.
