# Pulizia backlog — sicurezza

Stato: approvato dall'utente (brainstorming 2026-10-03), pronto per writing-plans.

## Contesto

Pezzo 2 di 5 della pulizia backlog (dopo il layer di logging strutturato, già
mergiato in `develop`). Triage completo rifatto da zero su
`docs/progress/JOURNAL.md` in questa sessione (non fidandosi di un conteggio a
memoria da una sessione precedente, compattata) — 4 voci, non 5, risultano
effettivamente taggate sicurezza nel backlog accumulato dai pezzi precedenti:

1. **`yggdrasil-acl`**: `platform-breakglass` non eleva nulla nella pipeline di
   risoluzione permessi — `is_elevated` esiste e funziona (verifica una
   collezione Mongo reale, scadenza validata a max 24h), ma nessuna funzione
   di autorizzazione lo consulta. Un grant attivo oggi non ha alcun effetto.
2. **`yggdrasil-acl`**: `import_permissions` cancella incondizionatamente ogni
   permesso non presente nell'inventario del binario corrente, senza una
   guardia contro un inventario vuoto — se il binario che esegue l'import non
   linka tutti i crate che dichiarano permessi, la cancellazione è silenziosa
   e totale.
3. **`yggdrasil-asterisk-supervisor`**: `SupervisorConfig.ari_password` (e la
   sua controparte interna `RawSupervisorConfig`) sono stampabili in chiaro
   con `{:?}` per un derive `Debug` — nessun leak reale oggi (nessun codice lo
   logga), ma un rischio latente ora che un vero layer di logging esiste nel
   progetto.
4. **`yggdrasil-telephony`**: `pjsip.conf` (contiene le password SIP generate
   per ogni extension e le credenziali dei trunk) è scritto con i permessi di
   default del filesystem, mentre `ari.conf` è esplicitamente a `0600`.

**Decisione di scope, presa con l'utente**: la voce 1 (breakglass) è la sola
con vera superficie di design — tocca l'API pubblica di `yggdrasil-acl` e il
suo consumer reale (`authenticate_tenant_user` in `yggdrasil-server`). Le
voci 2-4 sono fix piccoli, isolati, senza decisioni di design (pattern già
stabiliti altrove nel codice). Un solo piano per tutte e quattro — nessuna
scomposizione ulteriore.

**Fuori scope, deliberatamente rimandato**: nessuna rotta HTTP per attivare
un breakglass (oggi `activate_breakglass` è chiamata solo dai test — un
platform-admin reale dovrebbe inserire il documento a mano in Mongo). Nessuna
funzione per leggere l'audit log di `breakglass_grants` (solo scrittura,
voce di backlog distinta, non taggata sicurezza nel triage). Nessun wiring di
`import_permissions` nel flusso di provisioning tenant (già fuori scope in un
pezzo precedente, non cambia qui). Nessuna macro `declare_permission!`.

## Decisioni di design

### 1. Elevazione breakglass: nuovo tipo `Elevated`, consultato da `Authorized`

Nuovo tipo pubblico in `yggdrasil-acl` (`extractor.rs`, accanto a
`EffectiveRoles`):

```rust
#[derive(Debug, Clone, Copy)]
pub struct Elevated(pub bool);
```

Il middleware `authenticate_tenant_user` (in `yggdrasil-server/src/auth.rs`)
guadagna una seconda chiamata, dopo `resolve_effective_roles` e con lo stesso
identico pattern (stessi tre argomenti disponibili: `state.mongo`,
`tenant_ctx.slug`, `session.subject_id`):

```rust
let elevated = yggdrasil_acl::is_elevated(&state.mongo, &session.subject_id, &tenant_ctx.slug)
    .await
    .map_err(|error| {
        tracing::error!("errore interno: {error}");
        AuthRejection::Internal
    })?;
request.extensions_mut().insert(Elevated(elevated));
```

`Authorized` (l'estrattore in `extractor.rs`) guadagna un secondo passo:
estrae `Extension<Elevated>` con un fallback esplicito a `false` se assente
(mai elevare per un contesto mancante — a differenza di `EffectiveRoles`, la
cui assenza resta un hard error `MissingContext`, perché senza di essa non si
può determinare NESSUN permesso di base). Se elevato, il livello effettivo
diventa `Level::Scrittura` su QUALUNQUE modulo richiesto (coerente con lo
schema reale di `BreakglassGrant`, che non ha un campo `module` — l'elevazione
è per costruzione globale-ai-moduli, scoped solo per tenant o globale-ai-tenant);
altrimenti resta `effective_level(&roles, module)` come oggi:

```rust
let actual = if elevated {
    Level::Scrittura
} else {
    effective_level(&roles, required.module)
};
```

Una query Mongo aggiuntiva per ogni richiesta autenticata (stesso costo di
`resolve_effective_roles`, già presente) — accettabile alla scala attuale,
nessuna cache introdotta (coerente con la scelta YAGNI già fatta per
`resolve_tenant` in un pezzo precedente).

### 2. Guardia su `import_permissions`

Nuova variante in `AclError`:

```rust
#[error("inventario permessi vuoto: nessuna PermissionDeclaration linkata nel binario corrente")]
EmptyPermissionInventory,
```

In `import_permissions`, PRIMA di qualunque accesso a Mongo: se
`inventory::iter::<PermissionDeclaration>().count() == 0`, ritorna
immediatamente `Err(AclError::EmptyPermissionInventory)` — nessuna `insert_one`/
`delete_one` viene eseguita. Il controllo guarda solo l'inventario del
binario (non `additional`, che potrebbe essere non vuoto anche a inventario
vuoto) — è esattamente lo scenario che il backlog descrive: un binario che
non linka tutti i crate che dichiarano permessi.

### 3. Redazione di `ari_password` nel `Debug`

`SupervisorConfig` e `RawSupervisorConfig` (quest'ultima privata, interna a
`platform_config.rs`) perdono il derive `Debug` in favore di un'implementazione
scritta a mano che redige solo `ari_password`:

```rust
impl std::fmt::Debug for SupervisorConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SupervisorConfig")
            .field("data_dir", &self.data_dir)
            .field("config_dir", &self.config_dir)
            .field("download_url", &self.download_url)
            .field("public_keys", &self.public_keys)
            .field("version", &self.version)
            .field("ari_port", &self.ari_port)
            .field("ari_username", &self.ari_username)
            .field("ari_password", &"***REDATTO***")
            .field("health_check_interval", &self.health_check_interval)
            .field(
                "max_consecutive_health_check_failures",
                &self.max_consecutive_health_check_failures,
            )
            .field("restart_backoff", &self.restart_backoff)
            .finish()
    }
}
```

Stessa struttura per `RawSupervisorConfig` (stessi nomi di campo, già privati
nel modulo). Solo `ari_password` è redatta — `ari_username` resta visibile
(non è un segreto sfruttabile da solo, serve sempre insieme alla password).

### 4. Permessi restrittivi su `pjsip.conf` e `queues.conf`

In `config_gen.rs` (`yggdrasil-telephony`), dopo le due righe che scrivono
`pjsip.conf` e `queues.conf`:

```rust
use std::os::unix::fs::PermissionsExt;

std::fs::write(config_dir.join("pjsip.conf"), pjsip)?;
std::fs::set_permissions(config_dir.join("pjsip.conf"), std::fs::Permissions::from_mode(0o600))?;
std::fs::write(config_dir.join("extensions.conf"), dialplan)?;
std::fs::write(config_dir.join("queues.conf"), queues_conf)?;
std::fs::set_permissions(config_dir.join("queues.conf"), std::fs::Permissions::from_mode(0o600))?;
```

Stesso pattern già usato per `ari.conf`/`config_dir` in
`crates/yggdrasil-asterisk-supervisor/src/asterisk_config.rs` — nessuna
scelta di design nuova, solo applicazione dello stesso idioma. `extensions.conf`
resta senza restrizione (nessun segreto: solo numeri di interno/coda e il
dialplan che li collega).

### 5. Documentazione: `docs/breakglass.md`

Nuovo file, sibling di `docs/feature-catalog.md`. Sei sezioni:

1. **Cos'è**: il meccanismo breakglass, perché esiste (accesso di emergenza
   quando il sistema RBAC normale è bloccato/insufficiente), cosa garantisce
   (scadenza max 24h, validata server-side, mai scelta arbitrariamente lontana
   nel futuro).
2. **Come attivarlo oggi**: nessuna rotta HTTP esiste — l'unico modo è un
   inserimento manuale nella collezione `breakglass_grants` del database di
   controllo (`yggdrasil_control`), con lo schema esatto dei campi
   (`activated_by`, `elevated_user`, `tenant_scope` — stringa o `null` per
   globale —, `reason`, `activated_at`, `expires_at`).
3. **Cosa succede quando è attivo**: l'utente indicato da `elevated_user`
   ottiene `Level::Scrittura` su QUALUNQUE modulo richiesto, per tutta la
   durata del grant, in qualunque tenant che soddisfi `tenant_scope` (lo
   stesso tenant, o qualunque se `tenant_scope` è `null`).
4. **Come verificare che sia attivo**: query diretta sulla collezione
   (`elevated_user` + `expires_at` futuro + `tenant_scope` coerente) — stesso
   filtro usato internamente da `is_elevated`.
5. **Rischi e mitigazioni**: un inserimento manuale in Mongo bypassa
   COMPLETAMENTE `authorize_activation`/`validate_expiry` (quei controlli
   vivono solo dentro `activate_breakglass`, mai eseguita da un inserimento
   diretto) — chi ha accesso di scrittura al database di controllo potrebbe
   quindi creare un grant globale permanente o quasi, senza nessuna delle
   garanzie applicative. La protezione reale oggi è puramente operativa (nessuna
   rotta HTTP esposta, l'accesso diretto a Mongo richiede già un livello di
   fiducia equivalente a root sulla macchina), non programmatica. Nessun
   grant scaduto viene mai pulito automaticamente (nessun TTL index, nessun job
   di pulizia) — resta nella collezione per sempre, inerte dopo la scadenza
   (verificata a query-time da `is_elevated`, mai a scrittura).
6. **Fuori scope**: una rotta HTTP di attivazione, una funzione di lettura
   dell'audit log, un TTL index/job di pulizia — tutti rimandati, non
   implementati da questo pezzo.

## Interazione con il resto del sistema

Nessuna modifica a `resolve_effective_roles`, a `effective_level`/`Role::level_for`,
a `BreakglassGrant`/`activate_breakglass`/`authorize_activation`/`validate_expiry`
(tutti già corretti, solo mai consultati in fase di autorizzazione — questo
pezzo li collega, non li ritocca). Nessuna migrazione: `breakglass_grants`
esiste già, nessun nuovo campo. `platform_auth`/`authenticate_platform_admin`
non toccati (gli account di gestione piattaforma non hanno RBAC granulare per
design, il breakglass qui riguarda solo gli utenti tenant-scoped).
