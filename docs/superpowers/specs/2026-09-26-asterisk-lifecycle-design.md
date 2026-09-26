# yggdrasil-updater / yggdrasil-ari / yggdrasil-asterisk-supervisor — ciclo di vita Asterisk

Stato: approvato dall'utente (brainstorming 2026-09-26), pronto per writing-plans.

## Contesto

Il kickoff (§1) descrive la logica di avvio di `yggdrasil`: verifica se `asterisk` è
installato; se sì lo avvia come sottoprocesso e lo monitora (health check ARI, restart
con backoff); se no lo scarica dalla release GitHub corrispondente, verifica
checksum/firma, lo configura (PJSIP/ARI generati da `yggdrasil` stesso), poi lo avvia.
Comportamento idempotente a ogni riavvio del servizio.

Vincolo di fattibilità reale emerso nel brainstorming: `asterisk-build/` (ADR-0001) non
esiste ancora come pipeline funzionante — nessuna release GitHub con un binario Asterisk
reale è mai stata pubblicata. Questo NON blocca il lavoro: sia il download/verify sia
l'avvio/supervisione sono costruibili e testabili ora con dei test double (un server
HTTP locale che serve un tarball firmato al volo nei test, un binario fittizio che
simula Asterisk rispondendo su ARI). Resta bloccato solo il **valore reale** di URL di
release e chiave pubblica di verifica per la produzione, che restano configurabili.

Durante il brainstorming lo scope è cresciuto da un solo crate a tre, con dipendenze
reali, decisi con l'utente:

- **`yggdrasil-updater`** (oggi stub): primitiva riusabile di download + verifica firma
  + installazione versionata. Deciso di costruirla qui, condivisa, invece che duplicarla
  dentro `yggdrasil-asterisk-supervisor`, perché la stessa logica di sicurezza (verifica
  firma ed25519 via `zipsign`, già decisa in ADR-0004) servirà anche al futuro
  self-update di `yggdrasil` stesso.
- **`yggdrasil-ari`** (oggi stub): client REST minimo verso Asterisk ARI — solo
  `GET /ari/asterisk/info` per l'health check. Niente WebSocket/eventi (un client ARI
  completo con streaming eventi è un progetto a sé, fuori scope qui).
- **`yggdrasil-asterisk-supervisor`** (oggi stub): orchestra i due crate sopra —
  assicura l'installazione, genera una configurazione Asterisk minima fissa (nessun
  interno/trunk reale, dato che `yggdrasil-telephony` non esiste ancora come dominio),
  avvia il processo, lo supervisiona con health check periodico e restart con backoff.

Un'unica spec/piano copre tutti e tre, per scelta esplicita dell'utente (invece di tre
cicli separati), organizzando i task per dipendenza interna:
`yggdrasil-updater` e `yggdrasil-ari` sono indipendenti tra loro (nessuno dei due dipende
dall'altro), `yggdrasil-asterisk-supervisor` dipende da entrambi.

## Decisioni di design

### `yggdrasil-updater`

```rust
pub struct VersionedInstall {
    pub component: String,   // es. "asterisk", in futuro "yggdrasil" per il self-update
    pub version: String,     // es. "22.0.1"
    pub root: PathBuf,       // es. /var/lib/yggdrasil
}

pub struct InstalledVersion {
    pub path: PathBuf,             // <root>/versions/<component>/<version>/
    pub current_symlink: PathBuf,  // <root>/versions/<component>/current
}

pub async fn install_from_url(
    client: &reqwest::Client,
    download_url: &str,
    public_keys: &[zipsign_api::VerifyingKey],  // >=1 chiave accettata, supporta rotazione
    target: VersionedInstall,
) -> Result<InstalledVersion, UpdaterError>;

pub fn current_version(root: &Path, component: &str) -> Result<Option<PathBuf>, UpdaterError>;
```

Flusso di `install_from_url`:
1. Se `<root>/versions/<component>/<version>/` esiste già, salta download/verify/estrazione
   (idempotenza) e passa al punto 4.
2. Scarica l'artifact in un file temporaneo **sullo stesso filesystem** della destinazione
   finale (requisito per il `rename()` atomico, come da ADR-0004) — il download va
   completato su file prima della verifica, perché `zipsign_api::verify::tar::verify_tar`
   richiede un reader `Read + Seek` (non verifica in streaming durante il download).
3. Verifica la firma con `zipsign-api` (feature `verify-tar` — firma ed25519 embedded nel
   `.tar.gz`, tipo `VerifyingKey` re-esportato da `ed25519-dalek`, libreria già verificata
   disponibile su crates.io come dipendenza diretta, non serve shellare un CLI).
   Firma non valida ⇒ errore, nessuna installazione, file temporaneo rimosso.
4. Riavvolge il file e lo decomprime/estrae (`flate2` + `tar`) in una directory temporanea
   sullo stesso filesystem, poi `rename()` atomico nella posizione finale
   `<root>/versions/<component>/<version>/`.
5. Ripunta il symlink `<root>/versions/<component>/current` con un secondo `rename()`
   atomico (crea un nuovo symlink con nome temporaneo, poi rename sopra quello esistente).

`UpdaterError` (thiserror): `Http(#[from] reqwest::Error)`, `Io(#[from] std::io::Error)`,
`SignatureInvalid`, `Archive(#[from] ...)` (errore di estrazione tar/gzip).

Test: un server HTTP locale minimale avviato nel test stesso (es. con `axum` o `tiny_http`,
già disponibile come dipendenza di sviluppo del workspace tramite `axum`) serve un tarball
firmato al volo — la keypair di test e la firma vengono generate dal test stesso con
`zipsign-api` (feature `sign-tar`), nessun fixture binario committato nel repository.
Copertura minima: installazione pulita, installazione idempotente (secondo `install_from_url`
con stessa versione non ri-scarica), firma non valida rifiutata (nessuna installazione
parziale visibile), symlink `current` punta sempre all'ultima versione installata con
successo.

### `yggdrasil-ari`

```rust
pub struct AriClient { /* base_url, username, password, reqwest::Client */ }

impl AriClient {
    pub fn new(base_url: impl Into<String>, username: impl Into<String>, password: impl Into<String>) -> Self;
    pub async fn ping(&self) -> Result<AsteriskInfo, AriError>; // GET /ari/asterisk/info, HTTP Basic Auth
}

pub struct AsteriskInfo { /* campi minimi utili all'health check, es. build.version */ }

pub enum AriError { Http(#[from] reqwest::Error), Unauthorized, UnexpectedStatus(u16) }
```

Scope esplicitamente limitato a questo unico endpoint: è quanto basta per un health check
("Asterisk è vivo e risponde correttamente su ARI"). Un client ARI completo (WebSocket
eventi, channels, bridges, ecc.) resta un progetto futuro separato, quando servirà per
l'instradamento dinamico/attuatori (Fase 5).

Test: un piccolo server Axum locale nel test che risponde su `/ari/asterisk/info` con
200/401/corpo malformato, a dimostrare che `ping()` distingue correttamente i tre casi.

### `yggdrasil-asterisk-supervisor`

```rust
pub struct SupervisorConfig {
    pub data_dir: PathBuf,       // /var/lib/yggdrasil
    pub config_dir: PathBuf,     // /etc/yggdrasil/asterisk
    pub download_url: String,    // configurabile, valore reale da impostare quando
                                  // asterisk-build pubblicherà una release vera
    pub public_keys: Vec<zipsign_api::VerifyingKey>,  // idem
    pub version: String,
    pub ari_username: String,
    pub ari_password: String,
    pub health_check_interval: Duration,
    pub restart_backoff: BackoffConfig,  // ritardo iniziale, massimo, moltiplicatore
}

pub async fn ensure_installed(config: &SupervisorConfig) -> Result<PathBuf, SupervisorError>;
pub fn generate_minimal_config(config: &SupervisorConfig) -> Result<(), SupervisorError>;
pub async fn run(config: SupervisorConfig, shutdown: impl Future<Output = ()>) -> Result<(), SupervisorError>;
```

`ensure_installed` chiama `yggdrasil_updater::install_from_url` se la versione richiesta
non è già installata, ritorna il path dell'eseguibile `asterisk` da lanciare.

`generate_minimal_config` scrive una configurazione Asterisk **fissa e minima** in
`config_dir`: ARI abilitato con `ari_username`/`ari_password`, un endpoint PJSIP di test
hardcoded, quanto basta per dimostrare che Asterisk parte e risponde — non legge
interni/trunk da MongoDB (`yggdrasil-telephony` non esiste ancora come dominio). Scrittura
idempotente (contenuto deterministico, sovrascrivibile senza effetti collaterali).

**Rischio noto, dichiarato esplicitamente**: l'insieme esatto di file e il loro contenuto
minimo necessario per far partire Asterisk 22 realmente (`asterisk.conf`, `modules.conf`,
`http.conf` per il server HTTP di ARI, `pjsip.conf`, `ari.conf`, ecc.) non può essere
verificato contro un Asterisk reale in questa fase, perché nessun binario reale esiste
ancora (vedi Contesto). Il piano di implementazione dovrà basarsi sulla documentazione
ufficiale Asterisk per la forma dei file, ma la verifica end-to-end contro un vero
processo Asterisk resta un lavoro successivo, quando `asterisk-build/` produrrà un
binario testabile. I test di questo crate usano un "fake asterisk" (sotto), non Asterisk
vero.

`run` è il loop principale:
1. `ensure_installed` + `generate_minimal_config`.
2. Avvia il processo (`tokio::process::Command`, path dell'eseguibile da `ensure_installed`,
   puntato al `config_dir` generato).
3. Ciclo: ad ogni intervallo, `AriClient::ping()`; se il processo è terminato o l'health
   check fallisce ripetutamente (soglia configurabile), termina il processo (se ancora vivo)
   e lo riavvia con backoff esponenziale (`restart_backoff`).
4. Alla ricezione dello shutdown esterno (`shutdown: impl Future<Output = ()>`), invia
   arresto immediato via SIGKILL al processo e termina il loop.

**Semplificazione dichiarata**: l'arresto usa arresto immediato via SIGKILL (nessun
drenaggio delle chiamate attive), non `core stop gracefully` via AMI (che richiederebbe
drenaggio delle chiamate attive). Il drenaggio vero è necessario solo per l'hot-swap del
binario Asterisk durante un self-update (ADR-0004) — fuori scope per il ciclo di vita
base di questo crate, verrà aggiunto quando si costruirà il self-update reale di Asterisk.

`SupervisorError` (thiserror): `Updater(#[from] yggdrasil_updater::UpdaterError)`,
`Io(#[from] std::io::Error)`, `Ari(#[from] yggdrasil_ari::AriError)`,
`ProcessExitedUnexpectedly`.

Test: un piccolo binario di test ("fake asterisk", un `[[bin]]` in `dev-dependencies`/
`tests/fixtures/` di questo crate) che risponde su `/ari/asterisk/info` e resta vivo finché
non viene ucciso — usato per simulare avvio riuscito, crash (killato dal test), e restart
con backoff, senza bisogno di un Asterisk vero.

## Fuori scope (rimandato, non bloccante per questo spec)

- Configurazione Asterisk da dati reali (interni/trunk/code) — Fase 2, quando esisterà
  `yggdrasil-telephony`.
- Client ARI completo con WebSocket/eventi — quando servirà per instradamento
  dinamico/attuatori (Fase 5).
- Stop "gracefully" via AMI con drenaggio chiamate — quando si costruirà il self-update
  reale del binario Asterisk (hot-swap).
- Self-update di `yggdrasil` stesso tramite `yggdrasil-updater` — questo spec costruisce
  solo la primitiva riusabile, non il consumer per l'auto-aggiornamento di `yggdrasil`.
- Verifica end-to-end contro un Asterisk reale — bloccata su `asterisk-build/`
  (ADR-0001), dichiarata esplicitamente come rischio noto sopra.
