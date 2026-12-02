# Sicurezza: firewall applicativo, rilevamento delle intrusioni, controllo dell'hardening (Fase 2, pezzo 7) — spec

Data: 2026-12-01. Catalogo: §9 (`docs/feature-catalog.md`), roadmap Fase 2 pezzo 7.

L'utente ha chiesto di procedere in autonomia, nella notte del 2026-12-01 («procedi a oltranza con le prossime fasi»). Per questo tutte le scelte di questa spec sono del progettista e sono segnate «(mia scelta)». Sono raccolte anche nel report del mattino, perché l'utente possa rivederle. Vale il principio fissato nel pezzo 4: ogni comportamento che varia da un'installazione all'altra è un'opzione, con un valore predefinito sensato.

## Perché

Un centralino esposto su Internet riceve scansioni SIP e tentativi di indovinare le password degli interni fin dal primo minuto. Una password indovinata vuol dire chiamate internazionali a carico del cliente. Il pannello web, se esposto, è un secondo bersaglio.

Il §9 del catalogo chiede quattro cose:
- un firewall applicativo con zone di rete e liste di IP ammessi e bloccati;
- un rilevamento delle intrusioni ispirato a fail2ban;
- regole adattive sugli eventi SIP sospetti;
- una checklist di hardening.

Oggi Yggdrasil non ha niente di tutto questo:
- nessun limite ai tentativi di login;
- nessuna ACL SIP;
- l'IP del client dietro proxy si prende dal primo `X-Forwarded-For`, che il client può falsificare.

## Obiettivi

- **Liste di reti a livello di piattaforma:**
  - *fidate*: mai bloccate automaticamente, e le uniche ammesse quando un servizio è limitato;
  - *bloccate*: sempre rifiutate.
- **Accesso ai servizi.** Per ciascun servizio la piattaforma sceglie chi può raggiungerlo: «tutti» oppure «solo reti fidate». I servizi sono tre:
  - SIP;
  - pannello e REST dei tenant;
  - pannello e REST della piattaforma.
- **Rilevamento delle intrusioni.**
  - Fonti:
    - gli eventi di sicurezza SIP di Asterisk (password errate, account inesistenti);
    - i login falliti al pannello, alla REST e alla TUI, per tenant e piattaforma.
  - Ogni IP che supera una soglia in una finestra di tempo viene bloccato per un tempo che cresce se l'IP ci ricasca.
- **Blocchi applicati su entrambi i fronti:**
  - SIP, con un'ACL generata per Asterisk;
  - HTTP, con un middleware di Yggdrasil.
  - In più, blocco e sblocco manuale.
- **Regole d'accesso per interno:** reti da cui un interno può registrarsi e chiamare. Corrispondono alle «regole di accesso su interni» di Kalliope.
- **Controllo dell'hardening:** una pagina di piattaforma e un comando `yggdrasil check-security` che verificano la configurazione e dicono cosa sistemare.
- **IP del client affidabile dietro proxy**, con l'elenco dei proxy fidati.
- **Audit di piattaforma** per le azioni di sicurezza.
- Pannello web, TUI e REST per tutto quello che sopra si configura.
- **Prova end-to-end** con SIPp su Asterisk reale.

## Non obiettivi (questo pezzo)

- Regole nel firewall del kernel (nftables o iptables).
  - Il catalogo colloca il firewall «a livello di reverse proxy/servizio SIP».
  - Il servizio gira senza privilegi (`NoNewPrivileges`, nessuna capability), e così deve restare.
  - Un'integrazione col kernel facoltativa resta per la Fase 9.
- Protezione dagli attacchi volumetrici (DoS): è compito della rete.
- TLS/SRTP per SIP e WebRTC: appartengono alla Fase 3, cioè provisioning e telefoni.
- Autenticazione a due fattori: Fase 9.
- Notifiche email dei blocchi: Fase 9, insieme alle altre notifiche operative.
- Geolocalizzazione degli IP.

## Anti-obiettivi (sarebbe un fallimento anche se funziona)

- **L'amministratore si chiude fuori.** Una modifica che escluderebbe l'IP da cui l'amministratore la sta facendo va rifiutata. La TUI sul socket locale resta sempre una via di recupero, perché non passa per la rete.
- **Un ufficio intero bloccato.** Un telefono configurato male dietro il NAT dell'ufficio non deve bloccare l'intero ufficio senza che si possa rimediare. Le reti fidate esistono per questo, e lo sblocco è a un clic dal pannello e dalla TUI.
- **Un trunk del provider bloccato.** Gli IP dei trunk approvati non si bloccano mai automaticamente.
- **Bloccare chi non ha colpa** perché l'IP letto è falso: dietro proxy, `X-Forwarded-For` si legge solo se viene da un proxy fidato.
- **Rallentare ogni richiesta HTTP o SIP.** Il controllo deve essere una ricerca in memoria.
- **Numeri di telefono o password nei log e nell'audit.**

## Stato attuale (da cui si parte)

- **HTTP.** Ci sono tre modi d'esposizione: `direct_http`, `direct_tls` e `behind_proxy` (`config.rs`, `serve.rs`).
  - Dietro proxy, `proxy.rs` prende il primo `X-Forwarded-For` senza controllare da chi arriva. La `ClientAddr` che ne risulta non la usa nessuno.
  - Il login dei tenant (`login.rs`) e quello di piattaforma (`platform_auth.rs`) non contano i fallimenti.
- **SIP.** `config_gen.rs` scrive `pjsip.conf`:
  - due trasporti su `0.0.0.0:5060`, condivisi da tutti i tenant;
  - endpoint `[{slug}-{numero}]` con `identify_by = username`;
  - trunk per IP con `identify`;
  - nessuna ACL.
- **Asterisk.**
  - Il reload passa per ARI (`supervisor.rs`) ed è accorpato in 500 ms.
  - AMI è spento.
  - Il `logger.conf` generato (`asterisk_config.rs`) non abilita il canale `security`.
- **Packaging.** Il servizio gira come utente `yggdrasil`, con `NoNewPrivileges` e senza capability.
- **Comandi.** Non esiste un comando `yggdrasil setup`: il setup è il wizard web di primo avvio.
- **Modello dati.** Le impostazioni di piattaforma stanno in `platform_config` del DB di controllo. L'audit esiste solo per i tenant. Il modello da imitare per una sezione di piattaforma con REST, pannello e TUI sono i trunk di piattaforma (`services/platform_trunks.rs`, `ui_platform.rs`, `pages/platform_trunks.rs`, TUI `platform_trunks.rs`).

## Approcci considerati

1. **Solo applicativo** (mia scelta). Funziona così:
   - Asterisk riceve un'ACL generata (sezioni `type=acl` di `res_pjsip_acl`, che valgono per tutte le richieste SIP in arrivo prima dell'identificazione), ricaricata via ARI;
   - Yggdrasil filtra l'HTTP con un middleware;
   - gli eventi SIP si leggono dal canale `security` del log di Asterisk, come fa fail2ban.

   Pro e contro:
   - nessun privilegio in più e lo stesso comportamento su ogni distribuzione;
   - si prova nei container di installazione senza `NET_ADMIN`;
   - il pacchetto SIP raggiunge comunque Asterisk, che lo rifiuta subito: costa poco, ma non ferma un DoS.
2. **Firewall del kernel tramite un aiutante privilegiato.** Il blocco è più robusto, ma:
   - servono `CAP_NET_ADMIN` o un helper setuid, contro l'hardening attuale;
   - ci sono differenze fra nftables, iptables e firewalld fra le distribuzioni;
   - c'è il rischio di rompere il firewall dell'host.

   Scartato per ora, vedi i Non obiettivi.
3. **Eventi di sicurezza via AMI invece del log.** Sono più strutturati, ma bisognerebbe riaccendere AMI, che oggi è spento di proposito perché i suoi permessi non si restringono abbastanza. Il log `security` dà gli stessi campi in formato stabile.

## Decisioni

### 1. Reti e zone (mia scelta)

- **Elenco unico di piattaforma.** Le voci stanno in `platform_config`, `_id: "security"`. Ogni voce ha:
  - una rete CIDR (IPv4 o IPv6; un IP singolo vale `/32` o `/128`);
  - una zona, `fidata` oppure `bloccata`;
  - una nota facoltativa, al massimo 200 caratteri.
- **Zone implicite**, mostrate in sola lettura con il motivo:
  - `127.0.0.0/8` e `::1` sono sempre fidati;
  - gli host dei trunk approvati di tutti i tenant sono fidati per il rilevamento (mai bloccati automaticamente). Non lo sono per l'accesso ai servizi limitati.
- **Accesso per servizio.** Ogni servizio ha `accesso: tutti | solo_fidate`, con predefinito `tutti` per tutti e tre:
  - `sip`;
  - `web_tenant`, cioè pannello e REST dei tenant;
  - `web_piattaforma`, cioè pannello e REST della piattaforma.
- **Precedenza:** vedi il §10, punto 4.
- **Contro la chiusura fuori:** un salvataggio che renderebbe l'IP della richiesta corrente non ammesso al servizio usato per salvare viene rifiutato. L'errore dice «questa modifica bloccherebbe il tuo accesso da <IP>; aggiungi prima la tua rete alle fidate».

### 2. IP del client (mia scelta)

- Nuova chiave `trusted_proxies` in `config.toml`, sezione del modo `behind_proxy`. È una lista di CIDR, predefinito `["127.0.0.1/32", "::1/128"]`.
- `X-Forwarded-For` si legge solo se il peer TCP è un proxy fidato. Si percorre da destra verso sinistra saltando i proxy fidati, e il primo IP non fidato è il client. Negli altri casi vale il peer TCP.
- `ClientAddr` diventa disponibile in tutti e tre i modi, e lo usano il firewall, il rilevamento, l'audit e il controllo anti-chiusura.

### 3. Rilevamento delle intrusioni (mia scelta)

**Fonti e regole.** Ogni regola ha soglia, finestra e attivazione.

| Regola | Eventi | Soglia predefinita | Finestra |
|---|---|---|---|
| `sip_password` | `InvalidPassword`, `ChallengeResponseFailed` | 5 | 10 min |
| `sip_scan` | `InvalidAccountID`, `FailedACL` verso un endpoint inesistente | 3 | 10 min |
| `web_login` | login fallito (tenant, piattaforma, TUI via REST) | 10 | 10 min |

- I login dal socket TUI locale non contano: non c'è IP di rete.
- **Durata del blocco.**
  - Il primo blocco dura 1 ora.
  - Se lo stesso IP viene ribloccato entro 24 ore dalla fine del blocco precedente, la durata raddoppia, fino a 7 giorni.
  - I tre valori sono opzioni, con limiti:
    - durata base da 1 minuto a 7 giorni;
    - massimo da 1 ora a 30 giorni;
    - memoria delle recidive da 1 ora a 30 giorni.
- **Uffici dietro NAT.**
  - Per `sip_password`, se dall'IP ci sono contatti registrati con successo, la soglia si moltiplica per 4, quindi è 20 con il predefinito. Così un telefono configurato male non blocca l'ufficio; un attaccante, invece, viene bloccato comunque.
  - Le reti fidate non si bloccano mai. Il tentativo si conta solo per la pagina «Eventi».
- **Lettura degli eventi SIP.**
  - Il `logger.conf` generato aggiunge `security.log => [json]security`, nella stessa cartella di `asterisk.log`. Il supervisore lo ruota come `asterisk.log`. Il formato JSON serve perché l'`AccountID` scelto dal client può contenere virgolette e ritorni a capo veri (prova del 2026-12-02): l'IP è l'ultima `RemoteAddress` del messaggio.
  - Yggdrasil legge il file in coda e gestisce la rotazione (nuovo inode o file accorciato).
  - Ricava `SecurityEvent`, `RemoteAddress` (IP senza porta) e `AccountID`. `AccountID` serve solo per contare gli account distinti: non si salva mai.
  - Se `res_security_log` non è caricato, il controllo dell'hardening lo segnala come errore.
- **Contatori in memoria.** Contare in memoria basta: un riavvio azzera le finestre, non i blocchi.
- **Blocchi nel DB di controllo**, collezione `security_bans`. Ogni documento ha:
  - IP;
  - regola, cioè `sip_password`, `sip_scan`, `web_login` o `manuale`;
  - inizio e fine;
  - numero di recidiva;
  - chi l'ha messo, per i blocchi manuali.

  Un indice TTL sulla fine più 30 giorni tiene lo storico per le recidive e la pagina.

### 4. Applicazione dei blocchi (mia scelta)

- **SIP.** `config_gen` scrive in `pjsip.conf` una sezione `[ygg-firewall] type=acl`:
  - `deny` per le reti bloccate e per gli IP con blocco attivo;
  - con «solo fidate», `deny=0.0.0.0/0` e `::/0` più `permit` per le reti fidate e implicite;
  - le eccezioni fidate dentro un blocco diventano `permit` dopo i `deny`, secondo l'ordine delle ACL di Asterisk.

  Un blocco nuovo o scaduto rigenera e ricarica `res_pjsip` con il meccanismo attuale (accorpato in 500 ms). Un task scade i blocchi all'ora giusta.
- **Prova reale.** La prova del Task 1 verifica:
  - che la sezione `type=acl` blocchi REGISTER e INVITE prima dell'autenticazione;
  - cosa risponde Asterisk (403 o nessuna risposta);
  - che il reload non faccia cadere le chiamate in corso.
- **HTTP.** Un middleware prima dell'autenticazione controlla l'IP (`ClientAddr`) contro un'istantanea in memoria. L'istantanea si aggiorna a ogni modifica di reti, blocchi e impostazioni. La risposta è `403` con un testo generico, «Accesso non consentito da questa rete», senza dire se si tratta di un blocco o di una regola.
- **Asset statici e `/health`.** Restano sempre raggiungibili, anche con «solo fidate». `/health` serve ai controlli locali e non espone dati.

### 5. Regole d'accesso per interno (mia scelta)

- Nuovo campo facoltativo `reti_ammesse` sull'interno: lista di CIDR, al massimo 20.
- Se non è vuoto:
  - l'endpoint riceve `deny=0.0.0.0/0.0.0.0` e `::/0`, più un `permit` per ogni rete. Il controllo è sull'IP sorgente della richiesta. Non si usano `contact_permit`/`contact_deny`, che guardano l'header Contact: dietro NAT quell'header è privato;
  - una richiesta per quell'interno da un'altra rete viene rifiutata da Asterisk come «FailedACL». Conta per la regola `sip_password`: un attaccante che ha la password giusta da fuori è comunque un attacco.
- Si modifica con il permesso `Extensions: Scrittura`, come le altre opzioni dell'interno, ed è un campo dei form web e TUI.

### 6. Controllo dell'hardening (mia scelta)

- **Comando e interfacce.**
  - Il comando `yggdrasil check-security` stampa i controlli ed esce con codice 0 se non ci sono errori, 1 altrimenti.
  - Prende `--config` come gli altri comandi.
  - Le stesse verifiche compaiono nella pagina di piattaforma «Sicurezza › Controllo» e nella TUI.
- **Esiti.** Ogni controllo ha un esito `ok`, `avviso` o `errore`, un titolo e una frase su come rimediare.
- **Elenco iniziale.** Ogni voce è una funzione pura su un'istantanea della configurazione, quindi si può testare:
  1. Esposizione web: `direct_http` su un indirizzo non loopback è un **errore** (password in chiaro); `behind_proxy` senza `trusted_proxies` personalizzati è un avviso, se il proxy non è locale.
  2. ARI legato solo a `127.0.0.1`.
  3. AMI spento.
  4. Permessi dei file: `config.toml`, `pjsip.conf` e `ari.conf` non leggibili da altri.
  5. Canale `security` di Asterisk attivo e file letto negli ultimi 10 minuti, se Asterisk è su.
  6. Rilevamento delle intrusioni attivo.
  7. Interni con password deboli. «Debole» vuol dire meno di 12 caratteri o una password uguale al numero dell'interno. Il risultato è un conteggio per tenant, senza nomi.
  8. Accesso del pannello di piattaforma: «tutti» con almeno una rete fidata configurata è un avviso, con il suggerimento di limitarlo.
  9. Wizard di setup chiuso, cioè piattaforma inizializzata.
  10. Servizio in esecuzione senza privilegi: `NoNewPrivs` a 1 in `/proc/self/status` e utente diverso da root.
- **Avvio del servizio:** il servizio non rifiuta di partire per un errore del controllo. Lo scrive nel log all'avvio, una riga per errore.

### 7. Audit di piattaforma (mia scelta)

- Nuova collezione `platform_audit` nel DB di controllo, con la stessa forma di `audit_log` dei tenant: `{at, user, action, subject}`, più l'IP del client.
- Le azioni sono:
  - `security.network.add` e `.remove`;
  - `security.access.set`;
  - `security.ban.add` e `.remove`, manuali;
  - `security.settings.set`.
- I blocchi automatici non vanno nell'audit, perché sono già in `security_bans`.

### 8. Pannello web, TUI, REST (mia scelta)

- **Pagina di piattaforma «Sicurezza»**, in `/platform/admin/security`, solo per gli amministratori di piattaforma. Ha quattro schede:
  - **Reti:**
    - elenco delle reti con zona e nota;
    - aggiunta e rimozione;
    - le zone implicite in sola lettura;
    - l'accesso dei tre servizi, con avviso e conferma per «solo fidate».
  - **Blocchi:**
    - blocchi attivi con IP, regola, scadenza e recidiva;
    - sblocco;
    - blocco manuale con IP e durata;
    - storico dei 30 giorni.
  - **Eventi:** gli ultimi 500 eventi in memoria, con ora, fonte, regola, IP ed esito (contato, ignorato perché fidato, blocco). Non si salvano.
  - **Controllo:** gli esiti della checklist e un pulsante «Ricontrolla».
- **Impostazioni del rilevamento:** soglie, finestre, durate e attivazione per regola, nella scheda Blocchi.
- **TUI:** stessa sezione, nel menu di piattaforma. Reti, blocchi (con sblocco) e controllo sono completi; gli eventi sono in sola lettura.
- **REST** in `/platform/security/...`:
  - `networks`;
  - `access`;
  - `bans`;
  - `events`;
  - `settings`;
  - `check`.
- **Interno:** il campo «Reti ammesse» compare nelle opzioni dell'interno, nel pannello e nella TUI, e nella REST esistente come campo facoltativo che, se manca, lascia il valore salvato.
- Testi e validazioni comuni stanno nel crate condiviso, come nei pezzi precedenti. L'interfaccia usa solo componenti rust-ui, a tutta larghezza.

### 9. Prova end-to-end

Nuova sezione `16m` in `packaging/test/in-container-test.sh`, su debian-12 e alpine-3.22, con i container SIPp esistenti (IP distinti sulla rete di prova):

1. Il telefono SIPp sbaglia la password 5 volte. Il suo IP finisce bloccato (`security_bans`), e il REGISTER successivo con la password giusta viene rifiutato. Un altro container SIPp, con altro IP, si registra regolarmente.
2. Si sblocca via REST e la registrazione torna a funzionare.
3. Con l'IP del telefono fra le reti fidate, 10 password sbagliate non bloccano.
4. La scansione `sip_scan` (account inesistenti, 3 tentativi) blocca.
5. Una chiamata in corso fra due IP non bloccati sopravvive al reload dell'ACL dovuto a un blocco nuovo.
6. Login web sbagliato 10 volte da un IP: la richiesta successiva da quell'IP riceve 403, anche con le credenziali giuste. Dietro proxy, un `X-Forwarded-For` falsificato da un peer non fidato non sposta il blocco.
7. Un interno con «Reti ammesse» si registra dalla rete ammessa ed è rifiutato da un'altra.
8. «Solo fidate» per SIP: un IP non fidato è rifiutato, uno fidato passa.
9. La scadenza del blocco, con una durata di 1 minuto, riapre l'accesso.
10. `yggdrasil check-security` esce con 0 sull'installazione di prova, oppure elenca solo avvisi attesi.
11. La rotazione di `security.log` non perde eventi.

### 10. Punti chiariti dopo il controllo del costruttore (tutti mia scelta)

1. **Ambito del blocco.**
   - Un blocco automatico vale solo per la famiglia che l'ha generato:
     - `sip_password` e `sip_scan` bloccano solo SIP;
     - `web_login` blocca solo HTTP.
   - Così 10 login web sbagliati non fermano i telefoni dell'ufficio, e viceversa.
   - Il blocco manuale sceglie l'ambito fra `sip`, `web` e `tutti`; il predefinito è `tutti`.
   - `security_bans` ha il campo `ambito`. L'ACL SIP legge gli ambiti `sip` e `tutti`, il middleware HTTP gli ambiti `web` e `tutti`.
   - La recidiva si conta per IP e ambito.
2. **Trunk con SIP «solo fidate».** Gli host dei trunk approvati di tutti i tenant sono sempre ammessi dall'ACL SIP generata, anche con «solo fidate». Altrimenti le chiamate in ingresso dal provider si fermerebbero. Restano sempre esclusi dai blocchi automatici.
3. **Host dei trunk espressi come nome DNS.**
   - Yggdrasil li risolve quando genera la configurazione e poi ogni 10 minuti. Gli IP risolti entrano nelle zone implicite, e un cambio di IP rigenera l'ACL.
   - Un nome che non si risolve resta fuori, con un `warn` nel log e un avviso nel controllo dell'hardening.
   - Un IP risolto non si blocca mai automaticamente; se c'era un blocco automatico, si toglie.
4. **Precedenza fra reti fidate e bloccate.**
   - Vince la rete con il prefisso più lungo, cioè la più specifica. A parità di prefisso vince fidata.
   - Esempi:
     - un `/32` bloccato dentro un `/16` fidato è bloccato;
     - un `/32` fidato dentro un `/8` bloccato è ammesso.
   - Le zone implicite (loopback e trunk) sono fidate con prefisso pieno.
   - Un blocco automatico o manuale di un IP vale come un `/32` (`/128`) bloccato, ma non tocca mai un IP fidato: il blocco non si crea.
   - Nell'ACL di Asterisk vince l'ultima regola che combacia, quindi le voci si generano in ordine di prefisso crescente: prima le reti più larghe.
5. **Dimensione dell'ACL e reload.**
   - Nell'ACL SIP entrano al massimo **2000** blocchi attivi, i più recenti. Oltre, i blocchi restano nel DB, l'evento lo dice e il controllo dell'hardening mostra un avviso.
   - Le rigenerazioni dovute ai blocchi si accorpano in modo che ci sia almeno **5 s** fra un reload e il successivo.
   - Il Task 1 misura il reload con 2000 voci. Il criterio è meno di 1 s, senza chiamate cadute.
6. **«Contatti registrati con successo» per il moltiplicatore ×4.**
   - La fonte è l'evento `SuccessfulAuth` del log di sicurezza: un IP con almeno un'autenticazione riuscita nelle ultime 24 ore ha la soglia `sip_password` moltiplicata per 4.
   - La memoria è nello stesso stato in memoria dei contatori, e si perde con un riavvio.
   - Non si usano i contatti ARI, perché dietro NAT riportano l'IP privato.
7. **Lettura di `security.log`.** Asterisk è un sottoprocesso del servizio e gira con lo stesso utente `yggdrasil`. Il file è suo con modo 0600, nella cartella dei log già esistente, quindi il packaging non cambia.
8. **Classificazione degli eventi.**
   - `sip_scan` conta solo `InvalidAccountID`.
   - `FailedACL` dovuto all'ACL globale, cioè con un IP già bloccato o non fidato con «solo fidate», non conta: altrimenti un IP bloccato si ribloccherebbe da solo e farebbe crescere la recidiva.
   - `FailedACL` dovuto alle «Reti ammesse» di un interno esistente conta per `sip_password`.
   - Si distinguono dal campo `ACLName` dell'evento, se c'è: il Task 1 lo verifica. Altrimenti si distinguono dalla presenza dell'IP fra i blocchi o le reti non ammesse.
9. **Formato di `RemoteAddress`.** È `IPV4/UDP/1.2.3.4/5060`, con un formato analogo per IPv6 e TCP. Il parser estrae l'IP. Il Task 1 registra esempi reali per i test.
10. **Nomi degli eventi PJSIP.** Il Task 1 conferma quali eventi arrivano davvero con PJSIP su Asterisk 22. Probabilmente è `ChallengeResponseFailed` per la password errata, invece di `InvalidPassword`. Le regole si allineano a quello che la prova osserva.

## Scostamenti decisi in esecuzione

Esiti della prova del Task 1: `docs/progress/tasks/2026-12-01-prova-sicurezza.md`.

1. **L'ACL globale non scrive eventi di sicurezza** (cambia il §10.8, ultimo punto).
   - **Perché.** Con `[ygg-firewall] type = acl` Asterisk 22.11 risponde `403` a REGISTER e
     INVITE senza sfida, e scrive solo due righe in `asterisk.log` (`SIP ACL: Rejecting …` e
     `did not pass ACL test`). In `security.log` non arriva niente.
   - **Cosa cambia.** Ogni `FailedACL` del log viene dalle «Reti ammesse» di un interno esistente,
     con `ACLName="not_match_endpoint_acl"`, e conta per `sip_password`. Non serve distinguere
     con la lista dei blocchi. Un IP bloccato non genera eventi, quindi non si riblocca da solo;
     le sue richieste non compaiono nella pagina «Eventi».
2. **Classificazione degli eventi PJSIP** (precisa il §3, tabella delle regole, e il §10.10).
   - **Perché.** La password errata è `ChallengeResponseFailed`; `InvalidPassword` non arriva mai.
     Per un account inesistente e per le «Reti ammesse» Asterisk sfida con un endpoint
     artificiale e scrive anche `ChallengeResponseFailed` con `AccountID="<unknown>"`, dopo
     `InvalidAccountID` o `FailedACL` della stessa richiesta. Un tentativo normale (richiesta,
     sfida, richiesta con la password) produce due `InvalidAccountID` o due `FailedACL`.
     `SessionID` è il Call-ID, scelto dal client.
   - **Cosa cambia.**
     - `sip_password` conta `ChallengeResponseFailed` solo con `AccountID` diverso da
       `<unknown>`, più `FailedACL` (e `InvalidPassword`, se mai arrivasse);
     - `sip_scan` conta `InvalidAccountID`;
     - `ChallengeResponseFailed` con `<unknown>` si ignora;
     - si conta ogni evento, senza raggruppare per `SessionID`. Le soglie restano in eventi.
3. **Modo di `security.log`** (cambia il §10.7).
   - **Perché.** Asterisk crea il file con `0666 & ~umask`, cioè 0644 sotto systemd. Se il file
     esiste già, lo apre in append e ne conserva il modo, anche dopo `logger reload`.
   - **Cosa cambia.** Il supervisore crea `security.log` vuoto con modo 0600 prima di avviare
     Asterisk, se manca. La cartella dei log resta 0750 di `yggdrasil`.
4. **«Reti ammesse»: le regole stanno nella sezione dell'endpoint** (precisa il §5).
   - **Perché.** Una seconda sezione con lo stesso nome e tipo non ha effetto. Il rifiuto arriva
     come `401`, anche con la password giusta, non come `403`.
   - **Cosa cambia.** `config_gen` scrive `deny`/`permit` dentro la sezione endpoint
     dell'interno. Nessun cambiamento per l'utente.
5. **`security.log` in JSON e IP robusto ai valori del client** (revisione finale, I1 e
   I1-bis; prova `run.sh inject`, caso 8 della prova).
   - **Perché.** `AccountID` (utente del From/To, decodificato da pjsip, al massimo 36
     caratteri) e `SessionID` (il Call-ID, così com'è) si scrivono senza escape: possono
     contenere `",RemoteAddress="…` e, l'`AccountID`, ritorni a capo veri. Entrambi stanno prima
     della `RemoteAddress` vera. Dopo, `Challenge` e `Response` del digest non si decodificano
     e un `"` nudo fa scartare la richiesta.
   - **Cosa cambia.**
     - `logger.conf`: `security.log => [json]security`; il lettore accetta solo righe JSON;
     - il tipo è il primo campo del messaggio, l'IP l'ultima `RemoteAddress`;
     - con un campo ripetuto l'evento conta per l'ultima `RemoteAddress` solo se dopo di essa
       ci sono esattamente i campi che Asterisk scrive per quel tipo (`InvalidAccountID`:
       nessuno; `ChallengeResponseFailed`: `Challenge`, `Response`, `ExpectedResponse`;
       `SuccessfulAuth`: `UsingPassword`; `FailedACL`: `ACLName`); altrimenti si scarta, con un
       contatore e un `debug` senza l'account. Scartare sempre gli eventi con campi ripetuti
       non va: un Call-ID forgiato non impedisce l'autenticazione, e i tentativi di password
       non sarebbero contati;
     - `check-security` (controllo 5) avvisa se `logger.conf` non ha `[json]security`.

## Lasciato a chi costruisce

- La struttura interna del lettore del log, cioè `notify` oppure un polling di 1 s, purché gestisca la rotazione.
- La forma esatta dell'istantanea in memoria, con condivisione e ricostruzione.
- L'ordine delle sezioni ACL generate, purché la prova del Task 1 confermi la semantica.
