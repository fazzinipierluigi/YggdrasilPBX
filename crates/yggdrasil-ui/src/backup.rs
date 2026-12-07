//! Testi, etichette e validazioni dei backup (Fase 2, pezzo 8), condivisi
//! fra il pannello di piattaforma e la TUI: titoli, pulsanti, conferme,
//! avvisi, esiti e messaggi d'errore, più la validazione delle impostazioni
//! (§6.1 della spec: `ora` `HH:MM`, `conserva` da 1 a 90) e la conferma del
//! ripristino con lo slug digitato. Nessuna dipendenza dal server: si
//! compila anche per il browser.
//!
//! Gli errori del servizio dei backup (`ServiceError` di `yggdrasil-server`)
//! diventano testi di questo modulo con [`invalid_message`] (campo di
//! `Invalid`/`Malformed`) e [`failure_message`] (testo di `Failed`): mai il
//! testo del dominio, che può contenere dettagli di MongoDB o del disco.

/// Titolo della pagina e della sezione della TUI.
pub const PAGE_TITLE: &str = "Backup";
/// Sottotitolo della pagina.
pub const PAGE_DESCRIPTION: &str =
    "Backup cifrati della piattaforma e dei tenant, pianificazione e ripristino di un tenant.";

// --- Schede ----------------------------------------------------------------

pub const TAB_STATUS: &str = "Stato";
pub const TAB_SCHEDULE: &str = "Pianificazione";
/// Titolo della tabella dei file.
pub const TABLE_TITLE: &str = "Backup";
/// Descrizione della tabella dei backup.
pub const TABLE_DESCRIPTION: &str = "I file della cartella dei backup, dal più recente. Solo i pianificati si cancellano da soli, oltre il numero da conservare.";

// --- Scheda «Stato» --------------------------------------------------------

pub const LAST_OUTCOME_LABEL: &str = "Ultimo backup";
pub const NEXT_LABEL: &str = "Prossimo backup pianificato";
/// Nessun esito registrato.
pub const NO_OUTCOME: &str = "Nessun backup eseguito finora";
/// Backup pianificati spenti: nessun prossimo backup.
pub const NO_NEXT: &str = "Backup pianificati spenti";
pub const OUTCOME_OK: &str = "Riuscito";
pub const OUTCOME_FAILED: &str = "Non riuscito";
pub const DURATION_LABEL: &str = "Durata";
pub const ERROR_LABEL: &str = "Errore";

/// Al posto dell'avviso sulla chiave quando i backup interni sono disattivati.
pub const DISABLED_NOTICE: &str = "Backup interni disattivati. Se usi un sistema di backup esterno puoi lasciarli spenti; per attivarli abilita il backup pianificato nelle impostazioni dei backup.";
/// Avviso finché nessun amministratore ha confermato di aver salvato la
/// chiave di recupero.
pub const KEY_NOT_SAVED: &str = "Chiave di recupero non salvata: senza questa chiave i backup non si leggono su un'altra macchina. Leggila, conservala fuori da questa macchina e conferma di averla salvata dal pannello web.";
/// Nella TUI la chiave non si mostra: come leggerla.
pub const KEY_NOT_SAVED_TUI_HINT: &str = "La chiave si legge dal pannello web («Mostra chiave di recupero») o con il comando «yggdrasil backup chiave».";

// --- Etichette brevi e stati (pannello e TUI) -----------------------------

pub const YES: &str = "Sì";
pub const NO: &str = "No";
pub const SCHEDULED_SHORT: &str = "Pianificato";
pub const KEPT: &str = "conservati";
pub const VOICEMAIL_SHORT: &str = "segreterie";
pub const VERSION: &str = "versione";
/// Stato di un pulsante mentre l'operazione gira.
pub const LOADING: &str = "In corso…";
pub const SAVING: &str = "Salvataggio…";
/// Lettura dello stato nella TUI.
pub const READING: &str = "Lettura in corso…";
/// Intestazione (solo per gli screen reader) della colonna dei pulsanti.
pub const ACTIONS: &str = "Azioni";
pub const RECOVERY_KEY_LABEL: &str = "Chiave di recupero";
/// Suggerimenti dei tasti della TUI.
pub const KEY_HINT_CHOOSE: &str = "scegli";
pub const KEY_HINT_RUN: &str = "esegui ora";
pub const KEY_HINT_SETTINGS: &str = "impostazioni";
pub const KEY_HINT_RESTORE: &str = "ripristina un tenant";
pub const KEY_HINT_DELETE: &str = "cancella";
pub const KEY_HINT_REFRESH: &str = "aggiorna";

// --- Pulsanti ----------------------------------------------------------------

pub const RUN_NOW: &str = "Esegui ora";
pub const SHOW_KEY: &str = "Mostra chiave di recupero";
pub const KEY_SAVED_BUTTON: &str = "Ho salvato la chiave";
pub const DOWNLOAD: &str = "Scarica";
pub const RESTORE_TENANT: &str = "Ripristina un tenant";
pub const DELETE: &str = "Cancella";
pub const SAVE_SETTINGS: &str = "Salva";
pub const CANCEL: &str = "Annulla";
pub const COPY_KEY: &str = "Copia";

// --- Chiave di recupero (solo pannello) --------------------------------------

/// Conferma prima di mostrare la chiave.
pub const CONFIRM_SHOW_KEY: &str = "La chiave di recupero decifra tutti i backup, anche fuori da questa macchina. Mostrarla? La lettura resta nell'audit di piattaforma.";
/// Accanto alla chiave mostrata.
pub const KEY_SHOWN_HINT: &str = "Conserva questa chiave fuori da questa macchina (gestore di password, carta in cassaforte): senza, un backup non si ripristina su una macchina nuova.";

// --- Pianificazione (§6.1) ---------------------------------------------------

pub const SCHEDULED_LABEL: &str = "Backup pianificato ogni giorno";
pub const TIME_LABEL: &str = "Ora (HH:MM, ora locale del server)";
pub const KEEP_LABEL: &str = "Backup pianificati da conservare";
pub const VOICEMAIL_LABEL: &str = "Includi i messaggi delle segreterie";
/// Nota sotto «conserva»: solo i pianificati ruotano.
pub const KEEP_HINT: &str = "Solo i backup pianificati si cancellano da soli; i manuali e quelli fatti prima di un ripristino restano finché non li cancelli.";

/// Valori predefiniti e limiti delle impostazioni (come
/// `yggdrasil_server::backup::settings`).
pub const DEFAULT_TIME: &str = "02:30";
pub const DEFAULT_KEEP: u32 = 7;
pub const KEEP_MIN: u32 = 1;
pub const KEEP_MAX: u32 = 90;

// --- Tabella «Backup» --------------------------------------------------------

pub const COLUMN_DATE: &str = "Data";
pub const COLUMN_KIND: &str = "Tipo";
pub const COLUMN_SIZE: &str = "Dimensione";
pub const COLUMN_TENANTS: &str = "Tenant";
pub const COLUMN_VERSION: &str = "Versione";
pub const COLUMN_VOICEMAIL: &str = "Segreterie";
pub const COLUMN_NAME: &str = "File";
/// Nessun file nella cartella.
pub const NO_BACKUPS: &str = "Nessun backup nella cartella";
/// Tipo di un file senza riepilogo che non si decifra.
pub const UNREADABLE_FILE: &str = "Illeggibile";

/// Tipi di backup: valore e etichetta.
pub const KINDS: [(&str, &str); 3] = [
    ("pianificato", "Pianificato"),
    ("manuale", "Manuale"),
    ("prima_del_ripristino", "Prima del ripristino"),
];

/// Etichetta del tipo di un file; [`UNREADABLE_FILE`] se sconosciuto (file
/// illeggibile).
pub fn kind_label(kind: Option<&str>) -> String {
    kind.and_then(|kind| KINDS.iter().find(|(value, _)| *value == kind))
        .map_or(UNREADABLE_FILE, |(_, label)| label)
        .to_string()
}

/// Segreterie incluse: «Sì», «No» o «—» se non si sa.
pub fn voicemail_label(included: Option<bool>) -> &'static str {
    match included {
        Some(true) => YES,
        Some(false) => NO,
        None => "—",
    }
}

/// Tenant di un backup, separati da virgola; «—» se nessuno.
pub fn tenants_label(tenants: &[String]) -> String {
    if tenants.is_empty() {
        "—".to_string()
    } else {
        tenants.join(", ")
    }
}

/// Dimensione di un backup, come `12,3 MB`.
pub fn size_label(bytes: u64) -> String {
    crate::recordings::size_label(bytes)
}

/// Durata di un backup in parole: `850 ms`, `12 s`, `3 min 5 s`.
pub fn duration_label(millis: u64) -> String {
    if millis < 1000 {
        return format!("{millis} ms");
    }
    let seconds = millis / 1000;
    if seconds < 60 {
        return format!("{seconds} s");
    }
    match seconds % 60 {
        0 => format!("{} min", seconds / 60),
        rest => format!("{} min {rest} s", seconds / 60),
    }
}

// --- Conferme ----------------------------------------------------------------

/// Conferma di «Esegui ora».
pub const CONFIRM_RUN: &str = "Eseguire un backup manuale adesso? Il backup gira in background; l'esito compare in «Ultimo backup».";
/// Conferma della cancellazione (`{}`: il nome del file).
pub const CONFIRM_DELETE_TEMPLATE: &str = "Cancellare il backup {}? Il file non si può recuperare.";
/// Conferma del ripristino (`{}`: lo slug del tenant). Dice che le chiamate
/// possono cadere (§7.2 della spec).
pub const CONFIRM_RESTORE_TEMPLATE: &str = "Ripristinare il tenant {} da questo backup? Prima si fa un backup di sicurezza dell'intero sistema, poi i dati del tenant tornano quelli del backup e le sue sessioni web si chiudono. Le chiamate in corso del tenant possono cadere al ricaricamento di Asterisk.";
/// Campo della scelta del tenant.
pub const RESTORE_TENANT_LABEL: &str = "Tenant da ripristinare";
/// Campo dello slug da digitare per confermare.
pub const RESTORE_SLUG_LABEL: &str = "Scrivi lo slug del tenant per confermare";
/// Il backup non contiene tenant (o non si legge): niente da ripristinare.
pub const RESTORE_NO_TENANTS: &str = "Questo backup non contiene tenant da ripristinare";

/// Testo della conferma di cancellazione per `name`.
pub fn confirm_delete(name: &str) -> String {
    CONFIRM_DELETE_TEMPLATE.replacen("{}", name, 1)
}

/// Testo della conferma di ripristino per `slug`.
pub fn confirm_restore(slug: &str) -> String {
    CONFIRM_RESTORE_TEMPLATE.replacen("{}", slug, 1)
}

/// Il ripristino si conferma solo se lo slug digitato è quello scelto
/// (spazi ai lati ignorati, maiuscole no: gli slug sono minuscoli).
pub fn restore_confirmed(chosen: &str, typed: &str) -> bool {
    !chosen.is_empty() && typed.trim() == chosen
}

// --- Esiti (toast) -----------------------------------------------------------

/// Backup manuale avviato (`{}`: il nome del file).
pub const RUN_STARTED_TEMPLATE: &str = "Backup avviato: {}";
pub const SETTINGS_SAVED: &str = "Impostazioni dei backup salvate";
pub const DELETED: &str = "Backup cancellato";
pub const KEY_MARKED_SAVED: &str = "Chiave di recupero segnata come salvata";
/// Ripristino riuscito (`{}`: lo slug).
/// Avviso del ripristino di un tenant che usa il SIP cifrato su una
/// piattaforma che lo ha spento (la stessa riga dello strato di servizio).
pub const RESTORE_TLS_OFF_WARNING: &str =
    "Il tenant usa il SIP cifrato ma la piattaforma lo ha spento";
/// Esito dell'URL del ripristino riuscito con l'avviso del SIP cifrato.
pub const RESTORE_WARNING_OUTCOME: &str = "tenant_ripristinato_con_avviso";
/// Ripristino riuscito (`{}`: lo slug).
pub const RESTORED_TEMPLATE: &str = "Tenant {} ripristinato";
/// Accanto all'esito del ripristino: il backup di sicurezza (`{}`: il nome).
pub const SAFETY_BACKUP_TEMPLATE: &str = "Backup di sicurezza: {}";

/// Toast di «Esegui ora».
pub fn run_started(name: &str) -> String {
    RUN_STARTED_TEMPLATE.replacen("{}", name, 1)
}

/// Toast del ripristino riuscito.
pub fn restored(slug: &str) -> String {
    RESTORED_TEMPLATE.replacen("{}", slug, 1)
}

/// Descrizione del toast del ripristino riuscito.
pub fn safety_backup(name: &str) -> String {
    SAFETY_BACKUP_TEMPLATE.replacen("{}", name, 1)
}

// --- Errori ------------------------------------------------------------------

/// Ora fuori forma (campo `ora`).
pub const INVALID_TIME: &str = "Ora non valida: usa HH:MM, da 00:00 a 23:59";
/// `conserva` fuori dai limiti (campo `conserva`).
pub const INVALID_KEEP: &str = "Backup da conservare non validi: da 1 a 90";
/// `ServiceError::Busy`: lucchetto dei backup preso.
pub const BUSY: &str = "Un backup o un ripristino è già in corso: riprova fra poco";
/// Il tenant scelto non è nel backup (o lo slug non è valido).
pub const TENANT_NOT_IN_BACKUP: &str = "Il tenant non è in questo backup";
/// Il backup ha migrazioni che questa versione non conosce.
pub const NEWER_VERSION: &str =
    "Il backup è di una versione più nuova di Yggdrasil: aggiorna prima di ripristinarlo";
/// Nome non valido o archivio che non si decifra o non si verifica.
pub const UNREADABLE_BACKUP: &str =
    "Backup illeggibile: il file è danneggiato o cifrato con un'altra chiave";
/// Lo slug digitato non è quello del tenant scelto (solo nella UI).
pub const SLUG_MISMATCH: &str = "Lo slug scritto non è quello del tenant scelto";
/// Contesto dei backup non disponibile (chiavi o cartella).
pub const UNAVAILABLE: &str = "I backup non sono disponibili: controlla la cartella dei backup e il file delle chiavi (dettagli nel log del servizio)";
/// Spazio libero insufficiente (backup o backup di sicurezza).
pub const NO_SPACE: &str =
    "Spazio insufficiente nella cartella dei backup: libera spazio o cancella i backup vecchi";
/// Il backup di sicurezza prima del ripristino non è riuscito.
pub const SAFETY_BACKUP_FAILED: &str =
    "Backup di sicurezza non riuscito: il tenant non è stato toccato";
/// Ripristino fallito prima dello scambio.
pub const RESTORE_NOTHING_TOUCHED: &str = "Ripristino non riuscito: il tenant non è stato toccato";
/// Ripristino fallito e tornato indietro (`{}`: il backup di sicurezza).
pub const RESTORE_ROLLED_BACK: &str =
    "Ripristino non riuscito: il tenant è tornato com'era con il backup {}";
/// Ripristino e ritorno indietro falliti (`{}`: il backup da usare a mano).
pub const RESTORE_STUCK: &str = "Ripristino non riuscito e ritorno indietro non riuscito: il tenant resta sospeso; ripristinalo a mano dal backup {}";
/// Ogni altro `ServiceError::Failed`.
pub const FAILED: &str = "Operazione sui backup non riuscita: i dettagli sono nel log del servizio";

/// Manca la conferma del dialogo (chiave di recupero).
pub const CONFIRM_REQUIRED: &str = "Conferma l'operazione nel dialogo";

/// Tutti i messaggi d'errore dei backup che la UI può mostrare (elenco
/// chiuso: confluiscono in `MANAGE_MESSAGES`).
pub const MESSAGES: [&str; 15] = [
    INVALID_TIME,
    INVALID_KEEP,
    BUSY,
    TENANT_NOT_IN_BACKUP,
    NEWER_VERSION,
    UNREADABLE_BACKUP,
    SLUG_MISMATCH,
    UNAVAILABLE,
    NO_SPACE,
    SAFETY_BACKUP_FAILED,
    RESTORE_NOTHING_TOUCHED,
    RESTORE_ROLLED_BACK,
    RESTORE_STUCK,
    FAILED,
    CONFIRM_REQUIRED,
];

/// Campi dei moduli dei backup (gli stessi di `ServiceError` del servizio).
pub const FIELDS: [&str; 5] = ["ora", "conserva", "tenant", "nome", "conferma"];

/// Testo di un `ServiceError::Invalid` o `Malformed` del servizio dei
/// backup, dal campo.
pub fn invalid_message(field: &str) -> &'static str {
    match field {
        "ora" => INVALID_TIME,
        "conserva" => INVALID_KEEP,
        "tenant" => TENANT_NOT_IN_BACKUP,
        "migrazioni" => NEWER_VERSION,
        "nome" => UNREADABLE_BACKUP,
        _ => FAILED,
    }
}

/// Testo di un `ServiceError::Failed` del servizio dei backup, dal suo
/// messaggio del dominio (che non si mostra mai): un modello di
/// [`MESSAGES`] e, per i ripristini tornati indietro o bloccati, il nome
/// del backup di sicurezza da mettere al posto di `{}`. I prefissi sono
/// quelli degli errori di `yggdrasil_server::backup::ops` e di
/// `services::backup` (un test del server li confronta).
pub fn failure_message(domain: &str) -> (&'static str, Option<String>) {
    if domain.starts_with("backup non disponibili") {
        return (UNAVAILABLE, None);
    }
    if domain.starts_with("spazio insufficiente") {
        return (NO_SPACE, None);
    }
    if domain.starts_with("backup di sicurezza non riuscito") {
        return (SAFETY_BACKUP_FAILED, None);
    }
    if domain.starts_with("ripristino non riuscito, nulla è stato toccato") {
        return (RESTORE_NOTHING_TOUCHED, None);
    }
    if domain.starts_with("ripristino non riuscito") {
        let (template, marker) = if domain.contains("ritorno indietro non riuscito") {
            (RESTORE_STUCK, "a mano dal backup ")
        } else {
            (RESTORE_ROLLED_BACK, "com'era con il backup ")
        };
        let file = domain
            .rsplit_once(marker)
            .map(|(_, file)| file.trim())
            .filter(|file| is_backup_name(file));
        return match file {
            Some(file) => (template, Some(file.to_string())),
            None => (FAILED, None),
        };
    }
    (FAILED, None)
}

/// `name` ha la forma di un file di backup
/// (`yggdrasil-AAAAMMGG-HHMMSS-<tipo>.yggbak`): solo così entra in un
/// messaggio.
pub fn is_backup_name(name: &str) -> bool {
    let Some(stem) = name
        .strip_prefix("yggdrasil-")
        .and_then(|rest| rest.strip_suffix(".yggbak"))
    else {
        return false;
    };
    let mut parts = stem.splitn(3, '-');
    let (Some(date), Some(time), Some(kind)) = (parts.next(), parts.next(), parts.next()) else {
        return false;
    };
    let digits =
        |text: &str, len: usize| text.len() == len && text.bytes().all(|b| b.is_ascii_digit());
    digits(date, 8) && digits(time, 6) && KINDS.iter().any(|(value, _)| *value == kind)
}

// --- Validazione delle impostazioni ------------------------------------------

/// Ora `HH:MM` (due cifre ciascuno, da 00:00 a 23:59), spazi ai lati
/// ignorati.
pub fn parse_time(text: &str) -> Result<String, &'static str> {
    let text = text.trim();
    let bytes = text.as_bytes();
    if bytes.len() != 5 || bytes[2] != b':' {
        return Err(INVALID_TIME);
    }
    let pair = |a: u8, b: u8| -> Option<u8> {
        (a.is_ascii_digit() && b.is_ascii_digit()).then(|| (a - b'0') * 10 + (b - b'0'))
    };
    match (pair(bytes[0], bytes[1]), pair(bytes[3], bytes[4])) {
        (Some(hour), Some(minute)) if hour < 24 && minute < 60 => Ok(text.to_string()),
        _ => Err(INVALID_TIME),
    }
}

/// Backup pianificati da conservare: intero da [`KEEP_MIN`] a [`KEEP_MAX`].
pub fn parse_keep(text: &str) -> Result<u32, &'static str> {
    text.trim()
        .parse::<u32>()
        .ok()
        .filter(|keep| (KEEP_MIN..=KEEP_MAX).contains(keep))
        .ok_or(INVALID_KEEP)
}

/// Valore del campo nascosto di uno `Switch` (`true` se acceso).
pub fn parse_switch(text: &str) -> bool {
    matches!(text.trim(), "true" | "on" | "1")
}

/// Errori dei campi delle impostazioni, come (campo, messaggio): vuoto se
/// valide.
pub fn settings_form_errors(time: &str, keep: &str) -> Vec<(&'static str, &'static str)> {
    let mut errors = Vec::new();
    if let Err(message) = parse_time(time) {
        errors.push(("ora", message));
    }
    if let Err(message) = parse_keep(keep) {
        errors.push(("conserva", message));
    }
    errors
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn time_accepts_only_hh_mm() {
        assert_eq!(parse_time("02:30"), Ok("02:30".to_string()));
        assert_eq!(parse_time(" 00:00 "), Ok("00:00".to_string()));
        assert_eq!(parse_time("23:59"), Ok("23:59".to_string()));
        for bad in [
            "24:00", "12:60", "2:30", "02:3", "0230", "aa:bb", "", "02-30", "+2:30",
        ] {
            assert_eq!(parse_time(bad), Err(INVALID_TIME), "{bad}");
        }
    }

    #[test]
    fn keep_goes_from_1_to_90() {
        assert_eq!(parse_keep("1"), Ok(1));
        assert_eq!(parse_keep(" 90 "), Ok(90));
        assert_eq!(parse_keep("7"), Ok(DEFAULT_KEEP));
        for bad in ["0", "91", "-1", "", "sette", "7.5"] {
            assert_eq!(parse_keep(bad), Err(INVALID_KEEP), "{bad}");
        }
    }

    #[test]
    fn defaults_are_valid() {
        assert!(settings_form_errors(DEFAULT_TIME, &DEFAULT_KEEP.to_string()).is_empty());
        assert_eq!(
            settings_form_errors("25:00", "0"),
            vec![("ora", INVALID_TIME), ("conserva", INVALID_KEEP)]
        );
        assert!(parse_switch("true"));
        assert!(parse_switch("on"));
        assert!(!parse_switch("false"));
        assert!(!parse_switch(""));
    }

    #[test]
    fn restore_needs_the_exact_slug() {
        assert!(restore_confirmed("acme", "acme"));
        assert!(restore_confirmed("acme", "  acme "));
        assert!(!restore_confirmed("acme", "Acme"));
        assert!(!restore_confirmed("acme", "acm"));
        assert!(!restore_confirmed("", ""));
    }

    #[test]
    fn confirmations_name_the_target() {
        assert_eq!(
            confirm_delete("yggdrasil-20261202-023000-pianificato.yggbak"),
            "Cancellare il backup yggdrasil-20261202-023000-pianificato.yggbak? Il file non si può recuperare."
        );
        let restore = confirm_restore("acme");
        assert!(restore.starts_with("Ripristinare il tenant acme "));
        assert!(restore.contains("chiamate in corso"));
        assert_eq!(run_started("x.yggbak"), "Backup avviato: x.yggbak");
        assert_eq!(restored("acme"), "Tenant acme ripristinato");
        assert_eq!(safety_backup("y"), "Backup di sicurezza: y");
    }

    #[test]
    fn labels() {
        assert_eq!(kind_label(Some("pianificato")), "Pianificato");
        assert_eq!(
            kind_label(Some("prima_del_ripristino")),
            "Prima del ripristino"
        );
        assert_eq!(kind_label(Some("altro")), UNREADABLE_FILE);
        assert_eq!(kind_label(None), UNREADABLE_FILE);
        assert_eq!(voicemail_label(Some(true)), "Sì");
        assert_eq!(voicemail_label(None), "—");
        assert_eq!(tenants_label(&[]), "—");
        assert_eq!(
            tenants_label(&["acme".to_string(), "beta".to_string()]),
            "acme, beta"
        );
        assert_eq!(duration_label(850), "850 ms");
        assert_eq!(duration_label(12_400), "12 s");
        assert_eq!(duration_label(120_000), "2 min");
        assert_eq!(duration_label(185_000), "3 min 5 s");
        assert_eq!(size_label(999), "999 B");
    }

    #[test]
    fn backup_names() {
        assert!(is_backup_name(
            "yggdrasil-20261202-023000-pianificato.yggbak"
        ));
        assert!(is_backup_name(
            "yggdrasil-20261202-023000-prima_del_ripristino.yggbak"
        ));
        for bad in [
            "yggdrasil-20261202-023000-altro.yggbak",
            "yggdrasil-2026120-023000-manuale.yggbak",
            "yggdrasil-20261202-023000-manuale.yggbak.json",
            "../yggdrasil-20261202-023000-manuale.yggbak",
            "",
        ] {
            assert!(!is_backup_name(bad), "{bad}");
        }
    }

    #[test]
    fn invalid_fields_have_their_text() {
        assert_eq!(invalid_message("ora"), INVALID_TIME);
        assert_eq!(invalid_message("conserva"), INVALID_KEEP);
        assert_eq!(invalid_message("tenant"), TENANT_NOT_IN_BACKUP);
        assert_eq!(invalid_message("migrazioni"), NEWER_VERSION);
        assert_eq!(invalid_message("nome"), UNREADABLE_BACKUP);
        assert_eq!(invalid_message("altro"), FAILED);
    }

    /// Testi del dominio presi da `backup::ops` e `services::backup`.
    #[test]
    fn failures_never_leak_the_domain_text() {
        let safety = "yggdrasil-20261203-101500-prima_del_ripristino.yggbak";
        assert_eq!(
            failure_message("backup non disponibili: chiavi illeggibili"),
            (UNAVAILABLE, None)
        );
        assert_eq!(
            failure_message(
                "spazio insufficiente nella cartella dei backup: servono 10 byte liberi, ce ne sono 5"
            ),
            (NO_SPACE, None)
        );
        assert_eq!(
            failure_message(
                "spazio insufficiente per il backup di sicurezza: servono 10 byte liberi, ce ne sono 5"
            ),
            (NO_SPACE, None)
        );
        assert_eq!(
            failure_message("backup di sicurezza non riuscito, nulla è stato toccato: disco"),
            (SAFETY_BACKUP_FAILED, None)
        );
        assert_eq!(
            failure_message("ripristino non riuscito, nulla è stato toccato: indice"),
            (RESTORE_NOTHING_TOUCHED, None)
        );
        assert_eq!(
            failure_message(&format!(
                "ripristino non riuscito (rinomina fallita); il tenant è tornato com'era con il backup {safety}"
            )),
            (RESTORE_ROLLED_BACK, Some(safety.to_string()))
        );
        assert_eq!(
            failure_message(&format!(
                "ripristino non riuscito (rinomina fallita) e ritorno indietro non riuscito: il tenant resta sospeso; ripristinarlo a mano dal backup {safety}"
            )),
            (RESTORE_STUCK, Some(safety.to_string()))
        );
        // Un nome che non è di un backup non entra nel messaggio.
        assert_eq!(
            failure_message(
                "ripristino non riuscito (x); il tenant è tornato com'era con il backup mongodb://segreto"
            ),
            (FAILED, None)
        );
        assert_eq!(
            failure_message("errore di MongoDB: autenticazione fallita"),
            (FAILED, None)
        );
    }

    #[test]
    fn messages_have_at_most_one_placeholder() {
        for message in MESSAGES {
            assert!(message.matches("{}").count() <= 1, "{message}");
        }
        assert_eq!(RESTORE_ROLLED_BACK.matches("{}").count(), 1);
        assert_eq!(RESTORE_STUCK.matches("{}").count(), 1);
    }

    /// I testi passano dalla pulizia di `ManageError` (pannello e TUI).
    #[test]
    fn messages_and_fields_reach_the_ui() {
        use crate::server::{MANAGE_FIELDS, MANAGE_MESSAGES, ManageError};
        for message in MESSAGES {
            assert!(MANAGE_MESSAGES.contains(&message), "{message}");
        }
        for field in FIELDS {
            assert!(MANAGE_FIELDS.contains(&field), "{field}");
        }
        let safety = "yggdrasil-20261203-101500-prima_del_ripristino.yggbak";
        let error = ManageError::with_params(None, RESTORE_STUCK, &[safety]);
        assert!(error.message.ends_with(safety), "{}", error.message);
        assert_eq!(error.sanitized(), error);
        let error = ManageError::at("ora", invalid_message("ora"));
        assert_eq!(error.sanitized(), error);
    }
}
