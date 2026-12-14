# Catalogo funzionale — parità con FreePBX/PBXact e KalliopePBX

Aggiornato: 2026-09-22

## Scopo e metodo

Questo documento ricostruisce, macro-area per macro-area, l'insieme di funzionalità
offerte da **FreePBX** (con la variante commerciale **PBXact** di Sangoma) e da
**KalliopePBX**, e indica per ciascuna voce come si traduce nell'architettura di
**Yggdrasil PBX**: Rust, MongoDB (pattern database-per-tenant, vedi ADR-0003),
distribuzione a **due eseguibili precompilati** (`yggdrasil` + `asterisk`),
installazione tramite `yggdrasil setup` e supervisione via **systemd** — nessun
componente containerizzato nel prodotto finale.

Fonti consultate: `freepbx.org` (pagina PBXact Features, Add-Ons), la wiki tecnica
Sangoma (`wiki.freepbx.org` / `sangomakb.atlassian.net`, spazio "PBX GUI" e "FreePBX
Community Documentation"), la documentazione GitHub dei moduli FreePBX (`FreePBX/core`,
`FreePBX/arimanager`, `FreePBX/api`), e la wiki tecnica Kalliope
(`wiki.kalliope.com/it/latest`, sezione "Kalliope Applications", "Funzionalità
avanzate", "Kalliope Call Center").

Destinatari: chi implementa la Fase 2 (Applicazioni core), la Fase 5 (Instradamento
dinamico e Attuatori), la Fase 6 (AI Agents) e la Fase 7 (Contact center).

Legenda colonna "Traduzione in Yggdrasil": `[F2]`/`[F5]`/`[F6]`/`[F7]` indicano la
fase di roadmap in cui la voce è prevista; `[core]` indica funzionalità di base non
legata a una fase specifica del prompt di kickoff.

---

## 1. Gestione interni (extensions) e provisioning telefoni SIP

| Funzionalità FreePBX/PBXact | Funzionalità KalliopePBX | Traduzione in Yggdrasil PBX |
|---|---|---|
| Modulo Extensions: creazione interni chan_pjsip/chan_sip, IAX2, virtuali, DAHDI | Interni SIP/PJSIP, interni virtuali, hot desking (login su qualsiasi telefono via PIN) | `[F2]` Entità "extension" in MongoDB per tenant, CRUD via API + UI web; supporto chan_pjsip come unico driver SIP lato Asterisk |
| Class of Service (permessi per interno/gruppo) | Advanced Call Routing (ACR): regolazione accesso a linee e rotte per utente | `[F2]` Modello di permessi per interno/ruolo, valutato nel motore di instradamento |
| EndPoint Manager: provisioning automatico di 300+ modelli di telefono via TFTP/FTP/HTTP, template per dispositivo | Provisioning centralizzato per i client Kalliope Phone/WebCTI | `[F2]` Modulo di provisioning con template per vendor/modello, server HTTP/TFTP integrato nel binario `yggdrasil`, nessuna dipendenza da container esterni |
| Hot Desking / Login-Logout da interno condiviso | Hot Desking con autenticazione PIN | `[F2]` Stato "occupante corrente" sull'interno condiviso, persistito in MongoDB |
| Forking a più device (Follow-Me lato device) / Single Number Reach | Single Number, Forking to Mobile | `[F2]` Regole di forking su più endpoint associati allo stesso interno |
| Presence / BLF | Presence via WebCTI | `[F2]` Stato presenza esposto via WebSocket (vedi §6) |

## 2. Trunk (SIP/PJSIP) e rotte in ingresso/uscita

| Funzionalità FreePBX/PBXact | Funzionalità KalliopePBX | Traduzione in Yggdrasil PBX |
|---|---|---|
| Modulo Trunks: trunk PJSIP/chan_sip/IAX2, registrazione, autenticazione | Servizi telefonici tradizionali, trunk SIP verso operatori | `[F2]` Entità "trunk" con configurazione PJSIP generata per Asterisk, gestita da `yggdrasil` |
| Inbound Routes: instradamento per DID/CallerID verso IVR/interno/coda/ring group | Instradamento chiamate in ingresso su DID | `[F2]` Motore di routing dichiarativo con nodi (IVR, coda, interno, ring group...) |
| Outbound Routes: pattern di composizione, selezione trunk, dial patterns | Advanced Call Routing (selezione trunk per costo/permesso) | `[F2]` Regole di uscita con pattern matching e selezione trunk basata su permessi/costo |
| Time Conditions / Time Groups (orari, festività) | Condizioni orarie nei servizi | `[F2]` Nodo "condizione temporale" nel motore di routing, riutilizzabile anche dall'instradamento dinamico (§12) |
| Route/Trunk failover, LCR (least cost routing) su versioni commerciali | — | `[F2]` Failover multi-trunk configurabile per rotta d'uscita |

## 3. IVR, code (queues), ring group, follow-me, parcheggio

| Funzionalità FreePBX/PBXact | Funzionalità KalliopePBX | Traduzione in Yggdrasil PBX |
|---|---|---|
| Modulo IVR: menu vocali multilivello, selezione DTMF | IVR: instradamento tramite selezione numerica | `[F2]` Nodo IVR nel motore di routing, con opzioni configurabili e fallback |
| Modulo Queues: code ACD, strategie di distribuzione (ringall, leastrecent, rrmemory, wanimate...), priorità, agenti statici/dinamici | Automatic Call Distribution (ACD): gestione code con priorità e notifica tempo di attesa | `[F2]`/`[F7]` Entità "coda" con strategie di distribuzione configurabili; base per il contact center di Fase 7 |
| Ring Groups: squillo simultaneo/progressivo su più interni | — (coperto da Director/Secretary e Paging) | `[F2]` Nodo "ring group" con strategie ring-all/hunt/memory-hunt |
| Follow-Me: catena di destinazioni per interno, con conferma chiamata | Forking to Mobile, Single Number | `[F2]` Regole follow-me per interno, valutate dal motore di routing |
| Call Parking: parcheggio e recupero chiamata su slot numerati | Parcheggio chiamata nei servizi Kalliope | `[F2]` Slot di parcheggio persistiti in MongoDB, con timeout e recupero da interno/coda |
| Paging/Intercom: broadcast audio su gruppi di interni | Paging Service: diffusione messaggi audio a più destinatari | `[F2]` Nodo "paging" con gruppo di interni target |
| Director/Secretary Service (filtro chiamate tramite segretaria) | Director/Secretary Service | `[F2]` Nodo di instradamento condizionale interno→segretaria |

## 4. Voicemail e conferenze

| Funzionalità FreePBX/PBXact | Funzionalità KalliopePBX | Traduzione in Yggdrasil PBX |
|---|---|---|
| Voicemail: caselle per interno, notifica email, PIN, saluti multipli | Voicemail con notifica email e inoltro messaggi | `[F2]` Casella voicemail per interno, audio in storage locale/MongoDB GridFS, notifica via mail |
| Voicemail Reports / Voicemail Notify (moduli commerciali PBXact) | — | `[F2]` Report di utilizzo voicemail incluso nel CDR/reportistica (§5) |
| Conference Rooms / Conference Pro: stanze di conferenza, PIN, moderatore | Audioconferencing: partecipanti interni/esterni | `[F2]` Entità "sala conferenza" con PIN, ruoli moderatore/partecipante |
| Video Call (su versioni con WebRTC) | Video Call: H263/H264/VP8, integrazione WebRTC | `[F2]` Supporto WebRTC per estensioni via PJSIP/Asterisk, video opzionale nelle conferenze (**WebRTC fatto in Fase 4, solo audio**: telefono nel browser dal pannello, pezzi 12a e 12b; il video resta fuori) |

## 5. CDR e reportistica chiamate

| Funzionalità FreePBX/PBXact | Funzionalità KalliopePBX | Traduzione in Yggdrasil PBX |
|---|---|---|
| Modulo CDR core: log chiamate, ricerca, esportazione | CDR API: consultazione dettagliata dei record chiamata | `[F2]` Collezione MongoDB dedicata al CDR (valutare time-series collection per tenant, come da ADR-0003), API di ricerca/esportazione |
| Call Recording Reports (modulo commerciale) | Call Recording con regole configurabili, accesso riservato a privacy officer | `[F2]` Registrazione chiamate opzionale per rotta/coda/interno, con ruolo dedicato per l'accesso (privacy) |
| Queue Reporting / Supervisor stats (PBXact Contact Center) | Statistiche code nel Supervisor Panel | `[F7]` Reportistica code (SLA, tempi di attesa, abbandono) nel modulo contact center |
| CDR Lookup per interlocutore (community/di terze parti) | — | `[F6]` Vedi §12: tool di sistema "CDR lookup per interlocutore" per agenti AI |

## 6. Web CTI, API REST/WebSocket

| Funzionalità FreePBX/PBXact | Funzionalità KalliopePBX | Traduzione in Yggdrasil PBX |
|---|---|---|
| UCP (User Control Panel) / Zulu UC: pannello utente web per stato, voicemail, chiamate | Kalliope WebCTI: interfaccia web per servizi telefonici, gestione code/trasferimenti/contatti | `[F2]` Pannello web utente (stato, voicemail, chiamate, contatti) incluso nel binario `yggdrasil` |
| XactView Operator Panel: consolle operatore, drag&drop trasferimenti | Kalliope Attendant Console (storica) | `[F2]`/`[F7]` Consolle operatore web con vista interni/code, trasferimenti drag&drop |
| API core (GraphQL, dal modulo API di FreePBX 15+): CRUD extensions/trunk/rotte | Kalliope REST API: gestione code, CDR, operatività | `[F2]`/`[core]` API REST (e, dove utile, GraphQL-like query) per CRUD di tutte le entità di configurazione; wording e superficie sostanzialmente invariati rispetto a FreePBX/Kalliope, solo reimplementati in Rust |
| ARI Manager: Asterisk REST Interface per app custom, eventi in tempo reale | — | `[core]` Layer di integrazione con ARI di Asterisk per eventi chiamata in tempo reale, esposto a sua volta via WebSocket verso i client `yggdrasil` |
| Notifiche realtime UCP (stato interni, codi, chiamate) | Notifiche realtime WebCTI | `[core]` Canale WebSocket per notifiche realtime (stato interni, code, chiamate), stessa superficie funzionale, protocollo proprio Yggdrasil |

## 7. Fax e rubriche

| Funzionalità FreePBX/PBXact | Funzionalità KalliopePBX | Traduzione in Yggdrasil PBX |
|---|---|---|
| Fax Pro: ricezione/invio fax, inoltro a email, coda fax virtuali | Add-on FAX: ricezione/invio fax digitale | `[F2]` Modulo fax T.38/email-to-fax opzionale, integrato nel binario `yggdrasil` |
| Rubrica aziendale condivisa, contatti personali UCP | Rubrica contatti personali in WebCTI | `[F2]` Rubrica condivisa per tenant + contatti personali per utente, esposta via API/CTI |
| Directory provisioning verso i telefoni (XML phone directory) | Provisioning rubrica verso i client Kalliope | `[F2]` Endpoint di directory (XML/JSON) per provisioning rubrica sui telefoni SIP |

## 8. Contact center

| Funzionalità PBXact Contact Center | Funzionalità Kalliope Call Center | Traduzione in Yggdrasil PBX |
|---|---|---|
| Queue Agents (login/logout, pausa, wrap-up) | Gestione pause operatori, operatori dinamici (login/logout su coda) | `[F7]` Stato agente (disponibile/pausa/wrap-up) persistito in MongoDB, esposto via WebSocket |
| Supervisor dashboard: stato code e agenti in tempo reale | Kalliope Supervisor Panel: statistiche code per ruolo, monitoraggio/cambio stato operatori | `[F7]` Dashboard supervisore realtime (code, agenti, SLA) |
| Wallboard (visualizzazione a muro KPI code) | Wall Monitor | `[F7]` Vista "wallboard" pubblicabile su schermo, alimentata dallo stesso canale WebSocket del pannello supervisore |
| Call recording e queue reporting per contact center | SPY (ascolto passivo), richiamata automatica, statistiche CDR per coda | `[F7]` Ascolto/spy e whisper su agente, callback automatica su coda, reportistica per coda basata sul CDR (§5) |
| CRM Link Module (integrazione CRM/screen-pop) | Integrazione CTI con sistemi esterni | `[F6]`/`[F7]` Screen-pop e arricchimento chiamata tramite i Tool AI (Tool API/MCP, §12), non un modulo CRM dedicato ma componibile via agenti |

## 9. Sicurezza, firewall applicativo, fail2ban-style

| Funzionalità FreePBX/PBXact | Funzionalità KalliopePBX | Traduzione in Yggdrasil PBX |
|---|---|---|
| Firewall module: zone (trusted/local/internet/other), whitelist/blacklist IP, integrazione con Intrusion Detection | Sicurezza a livello di servizio (regole di accesso su interni/trunk) | `[core]` Firewall applicativo integrato in `yggdrasil`: zone di rete, whitelist/blacklist, applicato a livello di reverse proxy/servizio SIP |
| Intrusion Detection (ex fail2ban): scansione log, ban temporaneo su tentativi falliti, ban/find time e retry configurabili | — (gestito a livello di infrastruttura) | `[core]` Modulo "intrusion detection" ispirato a fail2ban: parsing log Asterisk/HTTP, ban temporaneo IP con soglie configurabili, sincronizzato con le zone del firewall |
| Responsive Firewall (adattivo su eventi SIP sospetti) | — | `[core]` Regole adattive collegate agli eventi ARI/SIP sospetti (registrazioni fallite, scan REGISTER) |
| Security Best Practices (hardening guidato, es. su SysAdmin) | — | `[core]` Checklist di hardening applicata/validata da `yggdrasil setup` |

## 10. Multi-tenancy

| Funzionalità PBXact/FreePBX | Funzionalità KalliopePBX | Traduzione in Yggdrasil PBX |
|---|---|---|
| Non nativa in FreePBX community; PBXact orientato a singolo tenant con Class of Service per segmentare utenti | Kalliope V4 Multitenant: più aziende indipendenti su un solo sistema, Tenant migration guides, Hybrid deployment | `[core]` Multi-tenancy nativa via pattern **database-per-tenant** in MongoDB (ADR-0003): un database di controllo `yggdrasil_control` + un database `tenant_{slug}` per ciascun tenant, isolamento strutturale contro tenant-leak |
| — | Omnia Manager per gestione centralizzata multi-tenant | `[core]` Pannello di amministrazione globale per il provisioning e la gestione dei tenant nel database di controllo |

## 11. Backup/restore e aggiornamenti

| Funzionalità FreePBX/PBXact | Funzionalità KalliopePBX | Traduzione in Yggdrasil PBX |
|---|---|---|
| Backup and Restore module: backup pianificati/manuali di configurazione e moduli, restore selettivo | Sistema di Backup nativo Kalliope (Enterprise) | `[core]` Backup/restore di configurazione (MongoDB per tenant + configurazione Asterisk) pianificabile da `yggdrasil`, senza dipendenza da tool esterni |
| SysAdmin Pro: aggiornamenti di sistema, gestione notifiche, licenze | Aggiornamenti gestiti da Kalliope Nexus (piattaforma di management/monitoring) | `[core]` Aggiornamenti gestiti da `yggdrasil setup`/CLI dedicata, distribuzione a **due eseguibili precompilati** (`yggdrasil` + `asterisk`) supervisionati da **systemd**; nessun deployment container-based (né Docker né Docker Compose) nel prodotto finale |
| High Availability (Master-Slave, versioni commerciali) | Kalliope High Reliability: ridondanza Master-Slave | Non nel perimetro delle fasi correnti; da valutare come estensione futura sopra al modello a due eseguibili |

---

## 12. Feature nuove rispetto a FreePBX/KalliopePBX

Le funzionalità seguenti **non hanno equivalente** in FreePBX/PBXact né in
KalliopePBX: sono proprie di Yggdrasil PBX e definiscono le Fasi 5 e 6 della
roadmap. Non sono state (né vanno) cercate nella documentazione dei due prodotti
di riferimento.

- **Instradamento dinamico** `[F5]`: nodo di sola lettura nel percorso di una
  chiamata che interroga un'API esterna (es. CRM) e decide dove instradare la
  chiamata in base a condizioni, senza produrre mai effetti esterni.
- **Attuatori** `[F5]`: interni telefonici (con numero come un interno normale)
  che, se chiamati, eseguono una pipeline di azioni con effetti esterni reali
  (chiamate HTTP, sleep, trasferimento, esecuzione script, hangup).
- **Portafoglio credenziali (vault) per provider AI** `[F6]`: cifrato at-rest,
  riferimento per id.
- **Tool per agenti AI** `[F6]`: Tool MCP, Tool API, Tool Script (Python/JavaScript
  in sandbox `muspell`).
- **Tool di sistema pronti all'uso per agenti AI** `[F6]`: timezone, mail,
  webhook, CDR lookup per interlocutore.
- **Modello ad agenti AI a tre fasi** `[F6]`: precall (opzionale, con messaggio
  di attesa troncabile), call (conversazione con tool), postcall (email/webhook
  a chiamata terminata).
- **Self-update sicuro integrato nel pannello** `[core]` (`yggdrasil` +
  `asterisk`), con verifica firma/checksum (vedi ADR-0004).
