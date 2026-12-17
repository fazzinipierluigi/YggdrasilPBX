# Portafoglio credenziali (Fase 5, pezzo 1) — spec

Data: 2026-12-16. Scomposizione: `docs/superpowers/specs/2026-12-16-phase5-decomposition.md`,
«Pezzo 1 — Portafoglio credenziali» e «Regole comuni». Kickoff §6.1. Convenzioni della v1: spec
di scomposizione della Fase 4 («Convenzioni della v1») e spec dei pezzi 7a-10, riprese senza
ripeterle dove non cambiano. Backup: spec `2026-12-02-phase2-backup-design.md`.

Parte da `develop` dopo il commit di questa spec e del suo piano; branch `feat/phase5-vault`.
Crate `yggdrasil-vault` (oggi vuoto). Migrazioni nuove `VAULT_MIGRATIONS` (versione 1), seed
delle ACL **15**, un modulo RBAC nuovo (`Vault`), controllo 18 di `check-security`, nessuna
ADR. Sezione di prova nuova **f5a**. Conteggio: **6 rotte v1** del tenant, nessuna rotta
vecchia, nessuna rotta interna del pannello; ~8 task: il pezzo non si divide.

L'utente ha chiesto di andare avanti senza domande: le scelte che le fonti non fissano sono del
redattore, segnate **[scelta nostra]** e raccolte in fondo (§17) nel formato
`N. Ruling: <cosa> — <perché> — <costo se sbagliato>`.

## 1. Perché

I passi HTTP degli attuatori e dell'instradamento dinamico (pezzi 2-3) e gli script (pezzi 4-6)
parlano con sistemi esterni: un CRM, un cancello, un database. Ognuno vuole una chiave API, un
token o una password. Se la chiave stesse nella configurazione del passo, finirebbe in chiaro in
MongoDB, nelle risposte della v1, nell'editor del pannello, nell'audit, nei log e nel backup
leggibile da chiunque abbia accesso al database. Il portafoglio la custodisce una volta, cifrata,
e i passi la usano **per riferimento** (id). La Fase 6 vi aggiunge i provider AI.

## 2. Obiettivi

1. Segreti del tenant con nome, descrizione, tipo e valore; il valore si scrive, si sostituisce,
   non si rilegge mai da nessuna interfaccia.
2. Valore cifrato a riposo con una chiave che **non** sta in MongoDB: chi ha solo il database
   (o un suo dump) non legge i segreti.
3. Un'interfaccia interna del server (`resolve`) che restituisce il valore ai soli consumatori
   del processo (motore dei passi, `muspell` dal pezzo 4), mai attraverso rete.
4. Backup e ripristino che rimettono i segreti in funzione, anche su una macchina nuova.
5. Gestione da v1, pannello e TUI; audit di ogni scrittura; controllo di sicurezza dedicato.

## 3. Non obiettivi (questo pezzo)

- Consumatori: nessun passo usa ancora i segreti (pezzi 2-6). Il controllo d'uso alla
  cancellazione nasce con l'interfaccia ma senza riferimenti finché il pezzo 2 non la riempie.
- Rotazione della chiave maestra, segreti esterni (HashiCorp Vault, KMS), chiave da variabile
  d'ambiente: backlog della Fase 11 (il formato porta già `key_version`).
- Provider AI e tipi di segreto della Fase 6.
- Migrazione dei segreti esistenti fuori dal portafoglio (password SMTP, password SIP, segreti dei
  webhook): restano dove sono **[scelta nostra]** (Ruling 6).

## 4. Anti-obiettivi

- Un valore che compare in una risposta (v1, server function, TUI) dopo la scrittura, in un log,
  nell'audit, in un messaggio d'errore, in un `Debug`.
- Una chiave maestra rigenerata in silenzio mentre esistono segreti cifrati con la precedente:
  i segreti diventerebbero illeggibili senza che nessuno se ne accorga.
- Un segreto di un tenant decifrabile nel contesto di un altro tenant.
- Un ripristino che lascia segreti presenti ma non decifrabili senza dirlo.

## 5. Stato attuale

- `crates/yggdrasil-vault`: vuoto (`Cargo.toml` senza dipendenze, `lib.rs` di scaffolding).
- Cifratura nel progetto: solo `age` per i backup (`backup/`), identità in
  `/var/lib/yggdrasil/backups/chiavi.age-identity` (0600). Il backup è un archivio cifrato che
  contiene già password SIP, dei trunk, SMTP e segreti dei webhook in chiaro.
- Dipendenze di workspace utili: `sha2`, `hmac`, `rand 0.8`. Mancano AEAD e HKDF.
- Migrazioni dei tenant: `TENANT_MIGRATIONS` in `crates/yggdrasil-server/src/tenant_migrations.rs`
  (seed ACL 14, telefonia 20, utenti 6). Backup: `backup/catalog.rs` (`TENANT_INCLUDED`),
  file della cartella dati collocati con `place_files`. Controlli di sicurezza fino al 17
  (`security/check.rs`).

## 6. Chi può: modulo `Vault`

- Modulo RBAC nuovo `Module::Vault` («Credenziali»: «Segreti usati da attuatori, instradamenti
  dinamici e script»). Livelli come oggi: `Elenco` vede nomi e tipi, `Lettura` il dettaglio
  (senza valore: non esiste un livello che lo mostri), `Scrittura` crea, modifica, sostituisce il
  valore, cancella.
- Seed **15**: `Vault: Scrittura` al ruolo `tenant-admin`; nessun altro ruolo di sistema.
- Concedibile alle applicazioni e ai token personali **[scelta nostra]** (Ruling 3): un
  integratore può predisporre le credenziali da programma; nessuna rotta né pagina gli mostra i
  valori.
- Nota (pezzo 2, revisione finale del 2026-12-17): gli attuatori mandano il valore di un
  segreto a un host remoto per costruzione, e chi scrive il passo sceglie l'host. Per questo
  usare una credenziale in un passo (scrivere o cambiare un `auth`) è riservato a chi ha `Vault:
  Scrittura`, cioè a chi gestisce già i valori; `Vault: Elenco` basta solo per elencarle nei
  selettori. Il legame fra segreto e host ammessi è nel backlog del pezzo 4 (spec degli
  attuatori, §12 e §15).

## 7. Segreto

### 7.1 Risorsa

| Campo | Tipo | Note |
|---|---|---|
| `id` | stringa (ObjectId) | |
| `name` | stringa 1-64 | unico nel tenant (senza distinzione di maiuscole), lettere, cifre, spazi, `-_.` |
| `description` | stringa 0-500 | |
| `kind` | `token` \| `basic` \| `database` | non modificabile dopo la creazione |
| `username` | stringa 0-256 | solo `basic`; visibile, non segreto |
| `value_set` | bool | sempre vero dopo la creazione; per coerenza con `password_set` di SMTP |
| `value_hint` | stringa | ultimi 4 caratteri del valore se lungo almeno 16, altrimenti vuoto **[scelta nostra]** (Ruling 4) |
| `value_updated_at` | RFC 3339 | |
| `created_at`, `updated_at` | RFC 3339 | |
| `decryptable` | bool | solo nel dettaglio: il valore si decifra con la chiave corrente (§9.4) |
| `used_by` | lista | solo nel dettaglio: riferimenti `{kind, id, name}`; vuota fino al pezzo 2 |

Tipi **[scelta nostra]** (Ruling 2):
- `token`: un valore (chiave API, token Bearer, segreto qualunque). Il modo in cui lo si manda
  (intestazione, query, `Bearer`) lo decide il passo che lo usa (pezzo 2).
- `basic`: `username` visibile e `value` = password.
- `database`: `value` = URI di connessione (`postgres://…`, `mysql://…`, `mssql://…`,
  `mongodb://…`) con le credenziali dentro; usato dal pezzo 6.

Valore: 1-8192 byte UTF-8, senza caratteri di controllo salvo per `token` (che può contenere
`\n`, per esempio una chiave PEM). Al più **500** segreti per tenant (409 `limit_reached`).

### 7.2 Operazioni

- **Creazione**: `name`, `description`, `kind`, `username` (solo `basic`), `value`. Risposta: la
  risorsa senza valore.
- **Modifica** (`PATCH`): `name`, `description`, `username`. `kind` e `value` rifiutati (422,
  `field`).
- **Sostituzione del valore** (`PUT …/value`): `{"value": "..."}`. Aggiorna `value_updated_at` e
  `value_hint`. Si usa anche per riparare un segreto non decifrabile (§9.4).
- **Cancellazione**: 409 `in_use` se `used_by` non è vuoto, con l'elenco nel `message`; nessuna
  cancellazione forzata **[scelta nostra]** (Ruling 5): chi vuole cancellare toglie prima il
  riferimento.

### 7.3 Interfaccia interna

In `yggdrasil-vault`:
- `Vault` (stato condiviso nel server: chiave maestra caricata, `Arc`), `Vault::resolve(&self,
  db, tenant_slug, id) -> Result<SecretValue, VaultError>` con `SecretValue { kind, username,
  value: Zeroizing<String> }`, `Debug` che non mostra `value`.
- Trait `SecretReferences` (registrato dal server: `fn used_by(tenant, id) -> Vec<Reference>`),
  implementazione vuota in questo pezzo; il pezzo 2 la riempie con attuatori e instradamenti.
- Nessuna rotta, server function o operazione TUI chiama `resolve`. Un test d'inventario lo
  verifica in modo semplice (nessun modulo `api_v1`, `ui_*` o `tui` importa `resolve`).

## 8. Modello dati

Collezione del tenant **`vault_secrets`**:

```
{ _id, name, name_lower, description, kind, username,
  value: { v: 1, key_version: 1, nonce: Binary(24), ciphertext: Binary },
  value_hint, value_updated_at, created_at, updated_at }
```

`VAULT_MIGRATIONS` (proprietario `yggdrasil-vault`), versione 1: indice unico `name_lower` e
indice `{created_at: -1, _id: -1}` per l'elenco; `down` toglie gli indici. Aggiunta in coda a
`TENANT_MIGRATIONS` (4 elementi).

## 9. Cifratura

### 9.1 Algoritmo

- **XChaCha20-Poly1305** (crate `chacha20poly1305`, RustCrypto) con nonce casuale di 24 byte per
  ogni scrittura **[scelta nostra]** (Ruling 1): nonce lungo, nessun rischio di ripetizione con
  nonce casuali, Rust puro, stessa famiglia di crate già vagliata per `age`.
- **Chiave del tenant** = HKDF-SHA256 (crate `hkdf`) della chiave maestra con `salt` vuoto e
  `info = "yggdrasil-vault/v1/" + slug`. Un ciphertext copiato nel database di un altro tenant
  non si decifra.
- **AAD** = `slug \0 id \0 key_version`: un ciphertext spostato su un altro segreto dello
  stesso tenant non si decifra.
- Valori in chiaro in `Zeroizing` (crate `zeroize`) dal corpo della richiesta alla cifratura e
  dalla decifratura al consumatore.

### 9.2 Chiave maestra

- 32 byte casuali (`OsRng`) nel file **`<data_dir>/vault/master.key`** (di norma
  `/var/lib/yggdrasil/vault/master.key`), cartella 0700 e file 0600 dell'utente del servizio,
  scritto con file temporaneo, `fsync` e `rename` **[scelta nostra]** (Ruling 1). Contenuto:
  riga `yggdrasil-vault-key v1 <key_version> <base64>`.
- **Generata al primo bisogno** (prima creazione di un segreto in qualunque tenant, o ripristino
  che la porta: §10), non all'avvio, come la chiave del backup.
- Caricata all'avvio se esiste. Se **manca** ma esistono segreti in qualche tenant: il server
  **non** la rigenera; ogni operazione che deve cifrare o decifrare risponde 503
  `vault_unavailable` («Chiave del portafoglio mancante: ripristinala dal backup»), il
  controllo 18 segnala errore, il pannello mostra un `Alert`. Elenco e dettaglio funzionano
  (`decryptable: false`).
- Permessi sbagliati del file (più larghi di 0600) o proprietario diverso: il server la carica
  lo stesso ma il controllo 18 dà errore **[scelta nostra]** (Ruling 7: non fermare la
  telefonia per un permesso di file).
- Mai nei log, nell'audit, nelle risposte; nessuna CLI la stampa **[scelta nostra]** (Ruling 8):
  il recupero passa dal backup, che la contiene (§10).

### 9.3 Formato e versioni

`value.v = 1` (formato), `value.key_version = 1`. Un valore con `v` o `key_version`
sconosciuti è `decryptable: false`. La rotazione (Fase 11) aggiungerà versioni senza migrare.

### 9.4 Non decifrabile

Un valore che non si decifra (chiave mancante o diversa, dati manomessi) non è un errore fatale:
il dettaglio dice `decryptable: false`, `resolve` restituisce `VaultError::Undecryptable`, il
controllo 18 li conta per tenant. La riparazione è sostituire il valore (§7.2) o ripristinare la
chiave giusta. Il calcolo di `decryptable` decifra e scarta subito il valore.

## 10. Backup e ripristino

- `vault_secrets` in `TENANT_INCLUDED` (ciphertext).
- Il file `vault/master.key` entra nell'archivio come gli altri file della cartella dati
  (manifesto e `place_files`), **solo se esiste** **[scelta nostra]** (Ruling 9): l'archivio è
  già cifrato con `age` e contiene già password in chiaro, quindi la chiave non vi abbassa la
  protezione; senza, un ripristino su una macchina nuova perderebbe tutti i segreti.
- Al **ripristino**:
  1. macchina senza chiave: si scrive quella del backup;
  2. stessa chiave: niente da fare;
  3. chiave diversa (la macchina ha già la sua, magari con segreti di altri tenant): i segreti
     dei tenant ripristinati si **ricifrano**: decifrati con la chiave dell'archivio (tenuta solo
     in memoria) e cifrati con quella locale; la chiave locale non cambia.
  Un segreto che non si decifra con la chiave dell'archivio resta com'è e il ripristino lo
  riporta nel suo riepilogo («N segreti del portafoglio non decifrabili»), senza fallire.
- Un backup fatto prima di questo pezzo non ha chiave né collezione: il ripristino non tocca il
  portafoglio.
- README del packaging e `docs/mongodb.md`: la chiave del portafoglio sta nel backup; chi ha
  l'archivio e la chiave di recupero del backup ha anche i segreti.

## 11. Rotte v1

| # | Metodo | Percorso | Permesso | Audit |
|---|---|---|---|---|
| 1 | GET | `/api/v1/vault/secrets` | Vault: Elenco | — |
| 2 | POST | `/api/v1/vault/secrets` | Vault: Scrittura | `vault.secret.create` |
| 3 | GET | `/api/v1/vault/secrets/{id}` | Vault: Lettura | — |
| 4 | PATCH | `/api/v1/vault/secrets/{id}` | Vault: Scrittura | `vault.secret.update` |
| 5 | PUT | `/api/v1/vault/secrets/{id}/value` | Vault: Scrittura | `vault.secret.value` |
| 6 | DELETE | `/api/v1/vault/secrets/{id}` | Vault: Scrittura | `vault.secret.delete` |

- Elenco a cursore come gli altri (`limit`, `cursor`), filtri `kind` e `q` (contiene, maiuscole ignorate, cerca in nome e descrizione).
  Elenco senza `decryptable` e `used_by` (costosi); dettaglio con entrambi.
- Risposte: 200, 201 (creazione, con `Location`), 204 (cancellazione), 400, 401, 403, 404, 409
  (`conflict` per nome duplicato, `in_use`, `limit_reached`), 413, 422, 429, 503
  (`vault_unavailable`).
- OpenAPI: tag `vault` con la descrizione del modello (valore mai restituito, cifratura, backup);
  schemi `VaultSecretBody`, `VaultSecretDetailBody`, `NewVaultSecretBody`,
  `VaultSecretPatchBody`, `VaultSecretValueBody`. Il campo `value` è `writeOnly`.
- Inventari esistenti (`every_v1_route_is_documented_and_vice_versa`,
  `every_v1_route_declares_permission`) coprono le rotte nuove.

## 12. Audit, log, segreti

- Voci: `vault.secret.create` (soggetto `<name> (<kind>)`), `vault.secret.update` (campi
  cambiati, mai il valore), `vault.secret.value` (solo il nome), `vault.secret.delete`.
  Attore come oggi (utente, `applicazione:<id>`, `personale:<utente>:<token>`).
- Log: id, nome, tenant; mai valore, `value_hint` compreso **[scelta nostra]**, chiave, nonce.
- Il corpo delle richieste v1 con `value` non va mai nei log di traccia: verificare che il
  livello `debug` del server non stampi i corpi (oggi non lo fa: un test lo fissa per le rotte
  del portafoglio).
- I tipi con valore (`NewVaultSecretBody`, `VaultSecretValueBody`, `SecretValue`, gli input
  della server function e della TUI) hanno `Debug` scritto a mano che nasconde il valore.

## 13. Controllo 18 di `check-security`: «Portafoglio credenziali»

- `ok`: nessun segreto in nessun tenant (con o senza chiave), oppure chiave presente, 0600,
  dell'utente del servizio, e tutti i segreti decifrabili.
- `avviso` **[scelta nostra]**: esistono segreti e nessun backup riuscito è più recente della
  creazione della chiave (la chiave non è ancora in nessun backup).
- `errore`: segreti presenti e chiave mancante; permessi o proprietario sbagliati; almeno un
  segreto non decifrabile (conteggio per tenant, mai nomi di segreti nell'output **[scelta
  nostra]**: solo slug e numero).
- Anche da `yggdrasil check-security` della riga di comando, che legge la chiave dal file.

## 14. Pannello (solo componenti e blocchi rust-ui)

- Gruppo di navigazione nuovo **«Automazioni»** **[scelta nostra]** (Ruling 10), che ospiterà
  anche «Attuatori» e «Instradamenti dinamici»; in questo pezzo una voce: **«Credenziali»**
  (`/:tenant/admin/vault`), con `Vault: Elenco`.
- Pagina: `PageHeader` con «Nuova credenziale» (`Button`, con `Vault: Scrittura`); `Table` con
  nome, tipo (`Badge`: «Token», «Utente e password», «Database»), utente (solo `basic`),
  indizio (`…abcd` monospazio o «—»), valore aggiornato il, azioni nel menu ⋮
  (`DropdownMenu`): «Modifica», «Sostituisci valore», «Elimina» (`AlertDialog`; con `in_use`
  il messaggio del server nel toast). `Empty` senza segreti. «Carica altri» a cursore.
- `Alert` distruttivo in cima se il server segnala `vault_unavailable` o se il dettaglio di un
  segreto ha `decryptable: false` (badge «Non decifrabile» sulla riga, calcolato dalla server
  function della pagina sul solo tenant).
- Dialogo «Nuova credenziale» (`Dialog`): `Field`+`Input` nome, `Textarea` descrizione, `Select`
  tipo, `Input` utente (solo `basic`), valore con `Input type=password` (per `token` una
  `Textarea` per le chiavi su più righe, con il testo «Il valore non si potrà più rileggere»).
  Dialogo «Sostituisci valore» con lo stesso campo. Dialogo «Modifica» senza valore.
- Il valore non torna mai indietro: dopo il salvataggio i campi si svuotano.
- Deviazioni dell'implementazione: le azioni di riga sono icone e non un menu ⋮, perché
  `ListGrid` non ammette menu; con `in_use` il messaggio del server resta nel dialogo di
  conferma (non in un toast); il suggerimento per il valore segue il tipo scelto.
- Testi in `yggdrasil-ui/src/vault.rs`; server function in `ui_vault.rs`, dichiarate come le
  altre (`ui_routes_declared`).

## 15. TUI

Schermata «Credenziali» nel gruppo «Automazioni» di `tenant_nav`: elenco, dettaglio (con
`decryptable` e `used_by`), nuova credenziale (valore con input mascherato), modifica,
sostituzione del valore, cancellazione con conferma. Operazioni nuove in `protocol.rs`:
`VaultSecretsList`, `VaultSecretGet`, `VaultSecretCreate`, `VaultSecretUpdate`,
`VaultSecretSetValue`, `VaultSecretDelete`. Deviazione: la schermata non ha un gruppo
«Automazioni» nella TUI (voce semplice del menu del tenant). Aggiornare il conteggio di
`op_name_is_the_wire_tag_for_every_variant`.

## 16. Prove

### 16.1 Test Rust

- **Unitari** (`yggdrasil-vault`): cifra/decifra; AAD sbagliata (altro id, altro slug) fallisce;
  nonce diversi a ogni scrittura; formato del file della chiave (lettura, versione sconosciuta,
  base64 rotto); `Debug` di `SecretValue` senza valore; `value_hint`; validazione di nome,
  valore, tipo.
- **Servizio** (con Mongo del pool): creazione, elenco a cursore e filtri, nome duplicato
  (anche con maiuscole diverse), limite 500, `PATCH` che rifiuta `kind`/`value`, sostituzione,
  cancellazione con `used_by` finto (implementazione di prova di `SecretReferences`), chiave
  mancante con segreti presenti → 503 e nessuna rigenerazione, `resolve` di un tenant con l'id
  di un altro → `NotFound`, ciphertext copiato fra tenant → `Undecryptable`.
- **v1**: le 6 rotte, permessi (403 senza modulo), `value` mai nella risposta (test che cerca il
  valore in ogni corpo di risposta della sequenza), OpenAPI.
- **Backup**: `vault_secrets` incluso; chiave nell'archivio; ripristino nei tre casi del §10
  (assente, uguale, diversa con ricifratura), segreto non decifrabile riportato nel riepilogo.
- **Controllo 18**: i casi del §13.
- **Log**: un segreto creato e risolto non compare nel log catturato (`tracing` con livello
  `trace`).

### 16.2 Prova end-to-end: sezione f5a

In `packaging/test/in-container-test.sh`, prerequisito `f4a` (utenti e sessione):
1. `POST /api/v1/vault/secrets` (`token`, valore marcatore casuale); 201 senza valore.
2. Il marcatore non compare: in nessuna risposta v1 della sezione, nel giornale del servizio
   (`journalctl`/log del server), nell'audit, in un `mongoexport` di `vault_secrets`.
3. File `master.key`: 0600, utente del servizio, cartella 0700.
4. `PATCH`, `PUT …/value`, `DELETE`; nome duplicato 409; senza permesso 403.
5. `check-security`: controllo 18 `ok` o `avviso` (chiave più recente dell'ultimo backup).
6. Backup, cancellazione del file della chiave e del segreto, controllo 18 in errore con il
   segreto ricreato da Mongo senza chiave (503 alla sostituzione), ripristino, controllo 18
   `ok` o `avviso` (chiave più recente dell'ultimo backup) e dettaglio `decryptable: true`.
7. Pulizia.

## 17. Ruling

1. Ruling: XChaCha20-Poly1305 con chiave per tenant da HKDF e chiave maestra in un file 0600
   fuori da MongoDB — separa il furto del database dal furto dei segreti, nonce casuali sicuri,
   Rust puro — costo se sbagliato: cambiare algoritmo o sorgente della chiave richiede una
   ricifratura, prevista dal campo `key_version`.
2. Ruling: tre tipi (`token`, `basic`, `database`) — coprono HTTP e database dei pezzi 2-6 senza
   un tipo per ogni schema di autenticazione — costo: un tipo nuovo si aggiunge senza migrare.
3. Ruling: `Vault` concedibile ad applicazioni e token personali — nessuno legge i valori, e
   l'automazione della configurazione è lo scopo della v1 — costo: un'applicazione può
   sostituire un valore; l'audit lo registra.
4. Ruling: `value_hint` con gli ultimi 4 caratteri solo per valori ≥16 caratteri — aiuta a
   riconoscere quale chiave è salvata, come fanno i fornitori di API — costo: 4 caratteri di
   entropia esposti a chi ha `Vault: Lettura`; mai nei log.
5. Ruling: niente cancellazione forzata di un segreto in uso — un passo con un riferimento
   rotto fallirebbe in chiamata — costo: un passaggio in più per chi vuole cancellare.
6. Ruling: password SMTP, SIP e segreti dei webhook restano dove sono — servono in chiaro ad
   Asterisk o sono già gestiti, e spostarli tocca pezzi chiusi — costo: due modi di custodire
   segreti fino alla Fase 11 (backlog).
7. Ruling: file della chiave con permessi sbagliati caricato lo stesso, con errore nel controllo
   18 — non fermare la telefonia per un `chmod` — costo: finestra in cui la chiave è leggibile
   da altri utenti locali finché l'amministratore non legge il controllo.
8. Ruling: nessuna CLI stampa la chiave del portafoglio — il recupero passa dal backup, già
   protetto dalla sua chiave di recupero — costo: chi non fa backup perde i segreti con il disco.
9. Ruling: chiave del portafoglio dentro l'archivio di backup, con ricifratura al ripristino se
   la macchina ha una chiave diversa — un ripristino su macchina nuova deve funzionare — costo:
   chi ha archivio e chiave di recupero ha i segreti (scritto nel README).
10. Ruling: gruppo di navigazione «Automazioni» — ospita i tre elementi della Fase 5 — costo:
    rinominare un gruppo è un cambio di testo.

## 18. Lasciato a chi costruisce

- Nomi interni dei tipi e dei moduli, posizione dello stato `Vault` nel server.
- Forma esatta del riepilogo del ripristino.
- Posizione della voce «Credenziali» nella TUI.
