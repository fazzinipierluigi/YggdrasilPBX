//! Testi e conversioni pure dei token personali (Fase 4, pezzo 10, spec
//! §19), condivisi fra il pannello web, la TUI e il server: «I miei token»
//! (l'utente gestisce i propri) e «Token personali» (l'amministratore li
//! vede e li revoca). Nessuna dipendenza dal server, quindi si compila anche
//! per il browser.
//!
//! I nomi dei moduli e i loro livelli massimi li manda il server
//! ([`crate::server::TokenGrantChoice`]): qui solo i testi.

// ------------------------------------------------------------ titoli ----

/// Voce del gruppo «Personale» e titolo della pagina dell'utente.
pub const PAGE_TITLE_MINE: &str = "I miei token";
/// Voce del gruppo «Utenti e ruoli» e titolo della pagina dell'amministratore.
pub const PAGE_TITLE_ADMIN: &str = "Token personali";
pub const MINE_DESCRIPTION: &str = "Token per usare l'API del centralino al tuo posto: ogni token vale al più i tuoi permessi di adesso. Un token si vede intero solo quando lo crei.";
pub const ADMIN_DESCRIPTION: &str =
    "I token personali degli utenti del tenant: puoi vederli e revocarli, mai leggerne il valore.";
/// Spiegazione sotto l'elenco dell'utente: il limite e la rotazione.
pub const MINE_LIMIT_HINT: &str = "Al massimo 10 token attivi: per ruotare, crea il nuovo, aggiorna il programma e revoca il vecchio.";
/// Chi non ha `PersonalTokens: Scrittura` dai propri ruoli.
pub const CREATE_NEEDS_PERMISSION: &str =
    "Per creare token personali serve il permesso Token personali.";
pub const DETAIL_TITLE: &str = "Dettaglio del token";
pub const DETAIL_PERMISSIONS: &str = "Permessi effettivi";
pub const DETAIL_NO_PERMISSIONS: &str = "Nessun permesso adesso.";
pub const DETAIL_USABLE: &str = "Funziona adesso";
pub const DETAIL_NOT_USABLE: &str = "Non funziona adesso";
pub const DETAIL_DESCRIPTION: &str =
    "Che cosa può fare il token adesso, con i permessi che l'utente ha oggi.";

// ----------------------------------------------------------- colonne ----

pub const COL_LABEL: &str = "Etichetta";
pub const COL_PREFIX: &str = "Prefisso";
pub const COL_GRANTS: &str = "Permessi";
pub const COL_ME_ACCESS: &str = "Miei dati";
pub const COL_EXPIRES: &str = "Scade";
pub const COL_LAST_USED: &str = "Ultimo uso";
pub const COL_STATUS: &str = "Stato";
pub const COL_USER: &str = "Utente";

pub const NEVER: &str = "Mai";
/// Token senza etichetta.
pub const NO_LABEL: &str = "—";
pub const YES: &str = "Sì";
pub const NO: &str = "No";
/// Titolo dello stato vuoto degli elenchi.
pub const NO_TOKENS: &str = "Nessun token personale";
/// Spiegazione dello stato vuoto de «I miei token».
pub const NO_TOKENS_MINE: &str = "I token che crei compaiono qui.";
/// Spiegazione dello stato vuoto dell'amministratore, senza filtri.
pub const NO_TOKENS_ADMIN: &str = "I token personali degli utenti compaiono qui.";
/// Spiegazione dello stato vuoto dell'amministratore, con filtri attivi.
pub const NO_TOKENS_FILTERED: &str = "Nessun token corrisponde ai filtri.";

// ------------------------------------------------------------- campi ----

pub const FIELD_LABEL: &str = "Etichetta (facoltativa)";
pub const FIELD_LABEL_HINT: &str =
    "Al massimo 60 caratteri, per riconoscere il token (per esempio dove è installato).";
pub const FIELD_EXPIRY: &str = "Scadenza";
pub const FIELD_EXPIRY_HINT: &str = "Il token smette di funzionare alla scadenza.";
pub const FIELD_ALL_PERMISSIONS: &str = "Tutti i miei permessi";
pub const FIELD_ALL_PERMISSIONS_HINT: &str = "Il token vale quanto te, anche quando i tuoi ruoli cambiano. Spento, scegli i moduli e i livelli.";
pub const FIELD_GRANTS: &str = "Permessi per modulo";
pub const FIELD_GRANTS_HINT: &str = "Al massimo i tuoi livelli di adesso: se i tuoi ruoli cambiano, il token non supera mai quelli nuovi.";
pub const FIELD_ME_ACCESS: &str = "Accesso ai miei dati (contatti e scelte personali)";
pub const FIELD_ME_ACCESS_HINT: &str =
    "Il token può leggere e scrivere i tuoi contatti personali e le tue scelte.";
pub const FILTER_USER: &str = "Utente";
pub const FILTER_STATUS: &str = "Stato";
pub const FILTER_ALL_USERS: &str = "Tutti gli utenti";
pub const FILTER_ALL_STATUSES: &str = "Tutti gli stati";

// ------------------------------------------------------------ azioni ----

pub const NEW_TOKEN: &str = "Nuovo token";
pub const CREATE_TOKEN: &str = "Crea token";
pub const REVOKE: &str = "Revoca";
pub const DETAILS: &str = "Dettagli";
pub const APPLY_FILTERS: &str = "Filtra";
pub const LOAD_MORE: &str = "Carica altri";
pub const CANCEL: &str = "Annulla";
pub const CLOSE: &str = "Chiudi";

// ------------------------------------------------------------ esiti ----

pub const TOKEN_REVOKED_DONE: &str = "Token revocato";

// ---------------------------------------------------------- dialoghi ----

/// Titolo del dialogo del token appena creato.
pub const TOKEN_SHOWN_TITLE: &str = "Token creato";
/// Avviso del token mostrato una volta.
pub const TOKEN_COPY_NOW: &str = "Copia il token adesso: non sarà più visibile";
pub const TOKEN_VALUE_LABEL: &str = "Token";
pub const TOKEN_USAGE: &str =
    "Il programma lo manda nell'intestazione «Authorization: Bearer» di ogni richiesta all'API.";
pub const REVOKE_DESCRIPTION: &str =
    "Il token smette di funzionare dalla prossima richiesta e resta nell'elenco come revocato.";
pub const REVOKE_ADMIN_DESCRIPTION: &str = "Il token dell'utente smette di funzionare dalla prossima richiesta e resta nell'elenco come revocato.";

// ----------------------------------------------------- scadenze e stati ----

/// Durate ammesse alla creazione, in giorni (spec §8.4, §19).
pub const EXPIRY_CHOICES: [u32; 5] = [7, 30, 90, 180, 365];
/// Durata proposta.
pub const DEFAULT_EXPIRY_DAYS: u32 = 90;

/// Testo di una durata ammessa («90 giorni», «1 anno»).
pub fn expiry_label(days: u32) -> String {
    match days {
        365 => "1 anno".to_string(),
        n => format!("{n} giorni"),
    }
}

/// Stato di un token (`active`, `expired`, `revoked`); vuoto se sconosciuto.
pub fn status_label(status: &str) -> &'static str {
    match status {
        "active" => "Attivo",
        "expired" => "Scaduto",
        "revoked" => "Revocato",
        _ => "",
    }
}

/// Perché un token non funzionerebbe adesso (codici di
/// `UnusableReason::as_str`); vuoto se sconosciuto.
pub fn unusable_label(reason: &str) -> &'static str {
    match reason {
        "expired" => "Il token è scaduto.",
        "revoked" => "Il token è stato revocato.",
        "user_disabled" => "L'utente è disattivato: il token resta sospeso.",
        "not_allowed" => "All'utente è stato tolto il permesso Token personali.",
        "password_change_required" => "L'utente deve prima cambiare la password.",
        _ => "",
    }
}

/// Riassunto dei permessi di un token: `None` sono tutti i permessi
/// dell'utente, `Some(n)` i moduli scelti.
pub fn grants_label(grants: Option<usize>) -> String {
    match grants {
        None => "Tutti i miei permessi".to_string(),
        Some(0) => "Nessun modulo".to_string(),
        Some(1) => "1 modulo".to_string(),
        Some(n) => format!("{n} moduli"),
    }
}

/// Sì o no.
pub fn yes_no(value: bool) -> &'static str {
    if value { YES } else { NO }
}

// ------------------------------------------------------------ errori ----
//
// Un messaggio per ogni rifiuto dei servizi dei token personali: tutti in
// `MANAGE_MESSAGES`, mai il testo del dominio (spec §8.4).

/// `forbidden`: manca `PersonalTokens: Scrittura` o `Users: Scrittura`
/// dai propri ruoli, o l'utente ha permessi più alti dei tuoi.
pub const FORBIDDEN: &str = "Operazione non permessa: ti manca il permesso necessario, oppure l'utente ha permessi più alti dei tuoi";
/// `limit_reached` per utente.
pub const LIMIT_USER: &str =
    "Limite raggiunto: al massimo 10 token personali attivi: revocarne uno";
/// `limit_reached` per tenant.
pub const LIMIT_TENANT: &str = "Limite raggiunto: al massimo 500 token personali attivi per tenant. Chiedi a un amministratore di revocarne";
/// `validation` su `label`.
pub const INVALID_LABEL: &str = "Etichetta da 1 a 60 caratteri";
/// `validation` su `expires_at`.
pub const INVALID_EXPIRES: &str = "Scadenza non valida: scegli una delle durate proposte";
/// `validation` su `grants` (livello sopra i propri, modulo non concedibile,
/// token che non aprirebbe niente).
pub const INVALID_GRANTS: &str = "Permessi non validi: scegli almeno un permesso o l'accesso ai tuoi dati, mai sopra i tuoi livelli";
/// `validation` su `status`.
pub const INVALID_STATUS: &str = "Stato non valido";
/// `not_found`.
pub const NOT_FOUND: &str = "Il token personale non esiste più: ricaricare la pagina";

/// Messaggi d'errore dei token personali, per l'elenco chiuso
/// (`crate::server::MANAGE_MESSAGES`).
pub const MESSAGES: &[&str] = &[
    FORBIDDEN,
    LIMIT_USER,
    LIMIT_TENANT,
    INVALID_LABEL,
    INVALID_EXPIRES,
    INVALID_GRANTS,
    INVALID_STATUS,
    NOT_FOUND,
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_cover_every_status_and_reason() {
        assert_eq!(status_label("active"), "Attivo");
        assert_eq!(status_label("expired"), "Scaduto");
        assert_eq!(status_label("revoked"), "Revocato");
        for reason in [
            "expired",
            "revoked",
            "user_disabled",
            "not_allowed",
            "password_change_required",
        ] {
            assert_ne!(unusable_label(reason), unusable_label("altro"), "{reason}");
        }
        assert!(status_label("altro").is_empty());
    }

    #[test]
    fn grants_label_forms() {
        assert_eq!(grants_label(None), "Tutti i miei permessi");
        assert_eq!(grants_label(Some(0)), "Nessun modulo");
        assert_eq!(grants_label(Some(1)), "1 modulo");
        assert_eq!(grants_label(Some(3)), "3 moduli");
    }

    #[test]
    fn expiry_choices_match_spec() {
        assert_eq!(EXPIRY_CHOICES, [7, 30, 90, 180, 365]);
        assert_eq!(DEFAULT_EXPIRY_DAYS, 90);
        assert!(EXPIRY_CHOICES.contains(&DEFAULT_EXPIRY_DAYS));
        assert_eq!(expiry_label(7), "7 giorni");
        assert_eq!(expiry_label(365), "1 anno");
    }

    #[test]
    fn every_message_is_in_the_closed_list() {
        for message in MESSAGES {
            assert!(
                crate::server::MANAGE_MESSAGES.contains(message),
                "{message}"
            );
        }
    }

    #[test]
    fn titles_are_the_spec_ones() {
        assert_eq!(PAGE_TITLE_MINE, "I miei token");
        assert_eq!(PAGE_TITLE_ADMIN, "Token personali");
    }
}
