# Fase 3 — Provisioning e rubriche: scomposizione in pezzi

Data: 2026-12-04. Fonte: `docs/kickoff.md` §15 («Fase 3 — Provisioning e rubriche»), catalogo
`docs/feature-catalog.md` §1 (riga «EndPoint Manager») e §7 (righe «Rubrica aziendale condivisa»
e «Directory provisioning verso i telefoni»), roadmap `docs/roadmap.md`.

L'utente ha chiesto di procedere in autonomia: la scomposizione, l'ordine e i confini fra i pezzi
sono scelte del progettista, elencate in fondo nel formato
`Ruling: <cosa> — <perché> — <costo se sbagliato>`.

## Perimetro della fase

Dentro:
- **Provisioning dei telefoni** (catalogo §1, «EndPoint Manager»): inventario dei telefoni per
  MAC, template per produttore e modello, server HTTP(S) e TFTP integrati nel binario
  `yggdrasil`, nessun container e nessun servizio esterno.
- **SIP cifrato** (TLS e SRTP): la spec del pezzo 7 della Fase 2 l'ha assegnato esplicitamente
  alla Fase 3 («TLS/SRTP per SIP e WebRTC: appartengono alla Fase 3, cioè provisioning e
  telefoni»), perché un telefono provisionato è il primo cliente che lo usa davvero.
- **Rubriche** (catalogo §7): rubrica condivisa per tenant, contatti personali per utente,
  directory XML/JSON per i telefoni.

Fuori:
- **Fax** (catalogo §7, prima riga). Il titolo della fase nel kickoff nomina solo provisioning e
  rubriche; il fax è un add-on di Kalliope e va con i «servizi avanzati equivalenti a Kalliope»
  della Fase 8. Nessun documento lo assegna alla Fase 3.
- **WebRTC e softphone nel browser**: appartengono alla Web CTI della Fase 4, che porta il
  canale WebSocket e il pannello utente. In Fase 3 si cifra solo il SIP dei telefoni.
- **Presenza e BLF via WebSocket, notifiche in tempo reale, API pubbliche nuove per la CTI**:
  Fase 4. I tasti BLF dei telefoni usano invece i `hint` SIP di Asterisk già generati in Fase 2
  e restano in Fase 3.
- **Ricerca nei CRM esterni** per il nome del chiamante: è instradamento dinamico o tool degli
  agenti (Fasi 5 e 6). In Fase 3 il nome si cerca solo nella rubrica del tenant.
- **Servizi di reindirizzamento dei produttori** (Yealink RPS, Snom SRAPS, Grandstream GDMS),
  che richiedono account presso il produttore: backlog della Fase 11.
- **Minori e backlog** dei pezzi: si chiudono in Fase 11 (regola dell'utente del 2026-10-16).

## Uscita della fase

Su un'installazione pulita:
1. un amministratore di tenant registra un telefono per MAC e lo assegna a un interno; il
   telefono, puntato all'URL di provisioning (DHCP opzione 66 o configurazione a mano), scarica
   la configurazione in HTTPS e si registra senza altri interventi;
2. un file di configurazione non si può scaricare senza conoscere il segreto del tenant, e
   chi prova a indovinarlo viene bloccato dal firewall del pezzo 7;
3. un interno può essere obbligato a SIP su TLS con media SRTP;
4. la rubrica condivisa e i contatti personali compaiono sul telefono e danno il nome del
   chiamante sulle chiamate in entrata;
5. tutto si gestisce da REST, pannello web e TUI, con la prova end-to-end su debian-12 e
   alpine-3.22.

## I pezzi

Ogni pezzo segue il ciclo della Fase 2: brainstorming, spec, piano, esecuzione con sub-agent,
review, prova end-to-end in una sezione nuova di `packaging/test/in-container-test.sh` (16o, 16p,
…), merge fast-forward locale in `develop`.

### Pezzo 1 — Telefoni e provisioning HTTPS (sezione 16o)

- **Contenuto.**
  - Entità «telefono» per tenant: MAC, produttore, modello, interno assegnato (anche una
    postazione condivisa), trasporto, nota, ultimo scaricamento.
  - URL di provisioning segreto per tenant (`/_prov/<token>/<file>`), con rotazione e periodo
    di grazia.
  - Generatori dei file per due famiglie: Yealink (T3x, T4x, T5x) e Snom (D7xx, D8xx). Sono
    funzioni pure con snapshot `insta`.
  - Sicurezza:
    - solo HTTPS, salvo l'HTTP in chiaro dalle sole reti fidate, se la piattaforma lo abilita;
    - servizio nuovo `provisioning` nell'accesso per servizio del pezzo 7;
    - regola di rilevamento nuova `prov_scan`;
    - limite di frequenza per IP;
    - token e password mai nei log.
  - Elenco dei telefoni sconosciuti (MAC che hanno chiesto un file col token giusto), da cui si
    aggiungono con un clic.
  - Impostazioni di piattaforma: URL pubblico, indirizzo SIP, HTTP in chiaro.
  - Modulo ACL nuovo `Phones`, REST, pagine web, TUI, audit, controllo 14 di `check-security`.
- **Dipendenze.**
  - Fase 2, pezzo 1: interni, più telefoni per interno (`max_devices`), postazioni.
  - Fase 2, pezzo 7: reti, zone, accesso per servizio, rilevamento, blocchi.
  - Fase 2, pezzo 8: catalogo delle collezioni del backup, da aggiornare.
- **Spec:** `docs/superpowers/specs/2026-12-04-phase3-provisioning-design.md`.

### Pezzo 2 — Catalogo dei modelli e tasti programmabili (sezione 16p)

- **Contenuto.**
  - Altre famiglie, con generatori e snapshot: Grandstream (GRP, GXP), Fanvil (X), Poly (VVX,
    Edge E) e Gigaset (basi DECT N-series), più i modelli DECT Yealink (W-series).
  - Catalogo dei modelli con numero di linee e di tasti, e con le pagine di espansione.
  - Tasti programmabili per telefono e per modello predefinito del tenant:
    - linea;
    - BLF di un interno, con i `hint` già generati;
    - slot di parcheggio, con i `hint` del pezzo 4;
    - chiamata rapida;
    - codici di servizio: postazione `*11`/`*12`, operatore di coda `*45`/`*46`, segreteria
      `*97`.
  - Impostazioni del telefono ereditate dal tenant (lingua, fuso, formato dell'ora, suoneria),
    con override per telefono.
- **Dipendenze:** pezzo 1 (modello del telefono, generatori, servizio di provisioning).

### Pezzo 3 — Template personalizzati e firmware (sezione 16q)

- **Contenuto.**
  - Override del file generato per tenant e per modello, con un motore di template sandboxato:
    nessun accesso a file, rete o ambiente, variabili documentate ed escape per formato.
  - Anteprima con la password mascherata, validazione, ritorno al predefinito.
  - Firmware per modello caricati dalla piattaforma (file nel `data_dir`, con SHA-256 e
    versione), versione desiderata per modello e per tenant, serviti dallo stesso server di
    provisioning con lo stesso token.
- **Dipendenze:** pezzi 1 e 2.
- **Nota:** il motore di template è un crate nuovo (candidato `minijinja`); la sua scelta va
  verificata in questo pezzo, non nel pezzo 1.

### Pezzo 4 — SIP su TLS e SRTP (sezione 16r)

- **Contenuto.**
  - Trasporto TLS su 5061 (certificato: quello del pannello o uno dedicato, ricaricato al
    rinnovo).
  - `media_encryption = sdes` e, per interno, l'opzione «cifratura»: `nessuna`, `preferita` o
    `obbligatoria`.
  - I template scelgono TLS e SRTP quando l'interno lo richiede.
  - ACL, «Reti ammesse» e rilevamento valgono anche per il trasporto TLS.
  - `check-security` controlla certificato e scadenza.
  - Trunk su TLS facoltativo.
- **Dipendenze:** pezzo 1 (trasporto per telefono), pezzo 2 (tutti i generatori lo devono
  supportare). Va prima di TFTP e PnP, perché i canali in chiaro devono già sapere che una
  configurazione TLS non si serve in chiaro.

### Pezzo 5 — TFTP integrato e Plug-and-Play (sezione 16s)

- **Contenuto.**
  - Server TFTP nel binario, in sola lettura, spento di default. Usa la porta 6969 di default,
    perché il servizio gira senza capability e la 69 è privilegiata; la 69 resta possibile con
    un reindirizzamento documentato.
  - Il TFTP risponde solo dalle reti fidate, solo con il token nel percorso e mai per gli
    interni con cifratura obbligatoria.
  - Plug-and-Play SIP multicast (SUBSCRIBE `ua-profile` su 224.0.1.75), solo dalle reti fidate:
    risponde con l'URL HTTPS del tenant scelto dalla piattaforma per quella rete.
  - Guida DHCP (opzioni 66, 160, 43).
  - La prova del Task 1 verifica la convivenza del PnP con Asterisk sulla porta 5060.
- **Dipendenze:** pezzi 1, 2 e 4.

### Pezzo 6 — Rubrica condivisa del tenant (sezione 16t)

- **Contenuto.**
  - Contatti del tenant: nome, azienda, più numeri con tipo, email e note.
  - CRUD, ricerca, importazione ed esportazione CSV, con la protezione dalle formule del pezzo 6
    della Fase 2.
  - Modulo ACL nuovo `Contacts` («Rubrica»).
  - Nome del chiamante dalla rubrica sulle chiamate in entrata, e nome nel registro chiamate.
  - REST, pagine web, TUI e audit.
- **Dipendenze:** nessuna dentro la Fase 3 (solo Fase 2: rotte in entrata e registro chiamate).
  Si può costruire in parallelo ai pezzi 2-5, ma senza prove end-to-end in parallelo (regola dei
  container di test).

### Pezzo 7 — Contatti personali e legame utente-interno (sezione 16u)

- **Contenuto.**
  - Legame facoltativo fra un utente del pannello e un interno.
  - Contatti personali per utente: pagina «I miei contatti» per ogni utente autenticato, solo
    sui propri dati, e REST `/{slug}/me/contacts`.
  - Regole di riservatezza: un amministratore non legge i contatti personali altrui.
  - Il nome del chiamante usa anche i contatti personali dell'utente dell'interno chiamato.
- **Dipendenze:** pezzo 6 (modello dei contatti, validazioni, CSV).
- **Limite:** il pannello personale completo dell'utente (stato, segreteria, chiamate) resta
  alla Web CTI della Fase 4. Qui entra solo la pagina dei contatti.

### Pezzo 8 — Directory per i telefoni (sezione 16v)

- **Contenuto.**
  - Rubrica servita ai telefoni dal server di provisioning, con lo stesso token e lo stesso MAC.
  - Formati: XML Yealink (remote phonebook), Snom (tbook e minibrowser), Grandstream, Fanvil e
    Poly, più un JSON generico documentato.
  - Contenuto: interni del tenant, rubrica condivisa e contatti personali dell'utente legato
    all'interno del telefono.
  - Ricerca remota dove il telefono la supporta, limite di voci e tasto «Rubrica» nei template.
  - Accesso registrato sul telefono (ultimo scaricamento della rubrica).
- **Dipendenze:** pezzi 1, 2, 6 e 7. Chiude la fase.

## Ordine e grafo delle dipendenze

```
Fase 2 (p1 interni, p7 sicurezza, p8 backup)
   └─ 1 Telefoni e provisioning HTTPS
        ├─ 2 Catalogo modelli e tasti
        │    ├─ 3 Template personalizzati e firmware
        │    └─ 4 SIP TLS e SRTP
        │         └─ 5 TFTP e Plug-and-Play
        └──────────────────────────────┐
   6 Rubrica condivisa (solo Fase 2)   │
        └─ 7 Contatti personali        │
             └─ 8 Directory per i telefoni (dipende anche da 1 e 2)
```

Ordine di esecuzione: 1, 2, 3, 4, 5, 6, 7, 8. Il ramo delle rubriche (6-7) è indipendente da
2-5 e potrebbe andare prima del pezzo 3, se l'utente preferisce vedere prima le rubriche.

## Regole comuni a tutti i pezzi

- Solo Linux x86_64; nessun container nel prodotto; tutto nel binario `yggdrasil`.
- Database per tenant (ADR-0003): telefoni, rubriche e contatti nel DB del tenant; nel DB di
  controllo solo le impostazioni di piattaforma (`platform_config`) e l'audit di piattaforma.
- Ogni collezione nuova va classificata nel catalogo del backup (inclusa o esclusa), che
  altrimenti fa fallire il test del pezzo 8 della Fase 2.
- Testi dell'interfaccia in italiano nel crate condiviso `yggdrasil-ui`; web solo con
  componenti e blocchi rust-ui, a tutta larghezza; TUI con le stesse regole e permessi.
- Password SIP, token di provisioning, PIN e contatti personali mai nei log né nell'audit.
- Permesso dichiarato su ogni rotta, test 200/403, snapshot `insta` dei file generati.

## Scelte prese in autonomia

- Ruling: fax fuori dalla Fase 3, rinviato alla Fase 8 — il kickoff intitola la fase solo a
  provisioning e rubriche e il fax è un add-on Kalliope («servizi avanzati») — se l'utente lo
  voleva qui, si aggiunge un nono pezzo indipendente dopo l'8, senza toccare gli altri.
- Ruling: SIP TLS e SRTP dentro la Fase 3 (pezzo 4) — la spec del pezzo 7 della Fase 2 li
  assegna esplicitamente alla Fase 3, e senza cifratura il provisioning porta password su reti
  che poi viaggiano in chiaro nel SIP — se andavano in Fase 11, il pezzo 4 si sposta senza
  dipendenze rotte (i template hanno già il campo trasporto).
- Ruling: WebRTC fuori, in Fase 4 — serve la Web CTI e il canale WebSocket, che la roadmap mette
  in Fase 4 — costo nullo: nessun pezzo della Fase 3 dipende da WebRTC.
- Ruling: provisioning prima delle rubriche — la directory per i telefoni (pezzo 8) dipende dal
  server di provisioning e dai generatori per produttore — se l'utente preferisce le rubriche
  prima, i pezzi 6 e 7 si anticipano senza cambiamenti; solo l'8 resta in fondo.
- Ruling: solo due famiglie (Yealink e Snom) nel pezzo 1 — bastano a provare un formato a
  chiavi (`.cfg`) e uno XML, con escape diversi, e tengono piccolo il pezzo che fissa la
  sicurezza — un cliente con altri telefoni aspetta il pezzo 2.
- Ruling: TFTP e PnP dopo TLS (pezzo 5) — sono canali in chiaro e devono già rispettare la regola
  «niente configurazione TLS in chiaro» — costo: chi ha solo telefoni TFTP aspetta più a lungo.
- Ruling: porta TFTP 6969 di default, niente `CAP_NET_BIND_SERVICE` — il pezzo 7 ha fissato
  «servizio senza capability» come invariante dell'hardening — costo: una riga di
  reindirizzamento da documentare per i telefoni che accettano solo la 69.
- Ruling: nome del chiamante dalla rubrica dentro la Fase 3 (pezzo 6) — è una funzione di
  rubrica (Kalliope e FreePBX la offrono con la rubrica) e non richiede API esterne — se
  l'utente la considera CTI, si toglie dal pezzo 6 senza effetti sugli altri.
- Ruling: legame utente-interno nel pezzo 7, non in Fase 4 — senza quel legame i contatti
  personali non possono arrivare sul telefono (pezzo 8) — costo: la Fase 4 dovrà riusare questo
  legame invece di disegnarlo da zero.
- Ruling: nessuna ADR nuova per la fase — provisioning e rubriche stanno dentro le ADR esistenti
  (MongoDB unico, nessun container, binario unico); l'unico punto di frizione (porta 69) si
  risolve senza toccare l'hardening — se il pezzo 5 scopre che serve una capability, ci si ferma
  e si chiede (kickoff §16).
