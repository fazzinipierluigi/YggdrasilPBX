//! Testi delle applicazioni del tenant e dei loro token (Fase 4, pezzo 2),
//! condivisi fra il pannello web, la TUI e il server. Nessuna dipendenza dal
//! server, quindi si compila anche per il browser.
//!
//! I nomi e le descrizioni dei moduli dei permessi non stanno qui: li manda
//! il server (come per i ruoli, [`crate::server::ModuleView`]), già senza
//! `Users` e `Applications`, che non si concedono a un'applicazione.

use crate::server::TokenState;

// ------------------------------------------------------------ titoli ----

/// Voce della barra del tenant (gruppo «Utenti e ruoli») e del menu della
/// TUI.
pub const TITLE: &str = "Applicazioni";
pub const DESCRIPTION: &str = "Programmi esterni che usano l'API del centralino con un token. Ogni applicazione ha i suoi permessi per modulo, mai sopra i tuoi; Utenti e ruoli e Applicazioni non si concedono.";
pub const DETAIL_DESCRIPTION: &str = "Nome, permessi e stato dell'applicazione, e i suoi token. Un token si vede intero solo quando lo crei.";
/// Scheda con nome, descrizione, stato e permessi.
pub const SETTINGS_TITLE: &str = "Dati e permessi";
pub const TOKENS_TITLE: &str = "Token";
/// Collegamento alla pagina della documentazione dell'API v1 (Fase 4,
/// pezzo 8b, spec §16), nell'intestazione dell'elenco: apre una scheda nuova.
pub const API_DOCS: &str = "Documentazione dell'API";
pub const API_DOCS_HREF: &str = "/api/v1/docs";
pub const TOKENS_DESCRIPTION: &str = "Al massimo 5 token attivi per applicazione: per ruotare, crea il nuovo, aggiorna il programma e revoca il vecchio.";

// ----------------------------------------------------------- colonne ----

pub const COL_NAME: &str = "Nome";
pub const COL_STATUS: &str = "Stato";
pub const COL_GRANTS: &str = "Permessi";
pub const COL_ACTIVE_TOKENS: &str = "Token attivi";
pub const COL_LAST_USED: &str = "Ultimo uso";
pub const COL_LABEL: &str = "Etichetta";
pub const COL_PREFIX: &str = "Prefisso";
pub const COL_CREATED: &str = "Creato";
pub const COL_EXPIRES: &str = "Scade";

pub const STATUS_ACTIVE: &str = "Attiva";
pub const STATUS_DISABLED: &str = "Sospesa";
pub const TOKEN_ACTIVE: &str = "Attivo";
pub const TOKEN_EXPIRED: &str = "Scaduto";
pub const TOKEN_REVOKED: &str = "Revocato";
pub const NEVER: &str = "Mai";
/// Scadenza assente.
pub const NO_EXPIRY: &str = "Mai";
/// Token senza etichetta.
pub const NO_LABEL: &str = "—";
/// Elenco vuoto.
pub const NO_APPLICATIONS: &str = "Nessuna applicazione.";
pub const NO_TOKENS: &str = "Nessun token: creane uno per collegare il programma.";

// ------------------------------------------------------------- campi ----

pub const FIELD_NAME: &str = "Nome";
pub const FIELD_NAME_HINT: &str = "Da 1 a 60 caratteri, unico nel tenant.";
pub const FIELD_DESCRIPTION: &str = "Descrizione (facoltativa)";
pub const FIELD_GRANTS: &str = "Permessi per modulo";
pub const FIELD_GRANTS_HINT: &str = "Puoi concedere al massimo i tuoi livelli. I permessi valgono dalla richiesta successiva del programma.";
pub const FIELD_ACTIVE: &str = "Attiva";
pub const FIELD_ACTIVE_HINT: &str =
    "Spenta, nessun token dell'applicazione funziona; i token non si revocano.";
pub const FIELD_LABEL: &str = "Etichetta (facoltativa)";
pub const FIELD_LABEL_HINT: &str =
    "Al massimo 60 caratteri, per riconoscere il token (per esempio dove è installato).";
pub const FIELD_EXPIRES: &str = "Scadenza (facoltativa)";
pub const FIELD_EXPIRES_HINT: &str =
    "Il token vale fino alla fine del giorno scelto. Vuota: nessuna scadenza.";
pub const SEARCH: &str = "Cerca per nome o descrizione";

// ------------------------------------------------------------ azioni ----

pub const NEW_APPLICATION: &str = "Nuova applicazione";
pub const CREATE_APPLICATION: &str = "Crea applicazione";
pub const OPEN: &str = "Apri";
pub const SAVE: &str = "Salva";
pub const DISABLE: &str = "Sospendi";
pub const ENABLE: &str = "Riattiva";
pub const DELETE: &str = "Elimina";
pub const NEW_TOKEN: &str = "Nuovo token";
pub const CREATE_TOKEN: &str = "Crea token";
pub const REVOKE: &str = "Revoca";
pub const BACK: &str = "Torna alle applicazioni";
pub const NEXT_PAGE: &str = "Pagina successiva";
pub const CANCEL: &str = "Annulla";
pub const CLOSE: &str = "Chiudi";

// ------------------------------------------------------------ esiti ----

pub const CREATED: &str = "Applicazione creata: crea un token per collegare il programma";
pub const SAVED: &str = "Applicazione salvata";
pub const DISABLED: &str =
    "Applicazione sospesa: i suoi token non funzionano finché non la riattivi";
pub const ENABLED: &str = "Applicazione riattivata";
pub const DELETED: &str = "Applicazione eliminata con tutti i suoi token";
pub const TOKEN_REVOKED_DONE: &str = "Token revocato";

// ---------------------------------------------------------- dialoghi ----

/// Titolo del dialogo del token appena creato.
pub const TOKEN_SHOWN_TITLE: &str = "Token creato";
/// Avviso del token mostrato una volta.
pub const TOKEN_COPY_NOW: &str = "Copia il token adesso: non sarà più visibile";
pub const TOKEN_VALUE_LABEL: &str = "Token";
pub const TOKEN_USAGE: &str =
    "Il programma lo manda nell'intestazione «Authorization: Bearer» di ogni richiesta all'API.";
pub const DELETE_DESCRIPTION: &str = "L'applicazione e tutti i suoi token, anche quelli revocati, spariscono: i programmi che li usano smettono di funzionare. Le voci del registro restano.";
pub const DISABLE_DESCRIPTION: &str = "Nessun token dell'applicazione funzionerà dalla prossima richiesta, finché non la riattivi. I token non si revocano.";
pub const REVOKE_DESCRIPTION: &str =
    "Il token smette di funzionare dalla prossima richiesta e resta nell'elenco come revocato.";
/// Scheda di un'applicazione con permessi sopra i propri.
pub const ABOVE_OWN: &str =
    "Questa applicazione ha permessi più alti dei tuoi: puoi vederla ma non modificarla.";
/// Scheda vista da chi non ha `Applications: Scrittura` dai propri ruoli.
pub const READ_ONLY: &str =
    "Per modificare le applicazioni serve il livello Scrittura su Applicazioni dai tuoi ruoli.";

// ------------------------------------------------------------ errori ----
//
// Un messaggio per ogni rifiuto dei servizi delle applicazioni: tutti in
// `MANAGE_MESSAGES`, mai il testo del dominio.

/// `forbidden`: permessi dell'applicazione sopra i propri, o manca
/// `Applications: Scrittura` dai propri ruoli.
pub const FORBIDDEN: &str = "Operazione non permessa: l'applicazione ha permessi più alti dei tuoi, oppure ti manca il livello Scrittura su Applicazioni dai tuoi ruoli";
/// `limit_reached` alla creazione di un'applicazione.
pub const LIMIT_APPLICATIONS: &str = "Limite raggiunto: al massimo 100 applicazioni per tenant. Eliminane una prima di crearne un'altra";
/// `limit_reached` alla creazione di un token.
pub const LIMIT_TOKENS: &str = "Limite raggiunto: al massimo 5 token attivi per applicazione. Revocane uno prima di crearne un altro";
/// `limit_reached` senza contesto (pagine che non distinguono).
pub const LIMIT_REACHED: &str = "Limite raggiunto: liberare spazio prima di riprovare";
/// `duplicate` del nome.
pub const DUPLICATE_NAME: &str = "Esiste già un'applicazione con questo nome";
/// `validation` dei campi.
pub const INVALID_NAME: &str = crate::users::INVALID_ROLE_NAME;
pub const INVALID_DESCRIPTION: &str = crate::users::INVALID_ROLE_DESCRIPTION;
/// `validation` su `grants` (anche `Users` o `Applications` richiesti).
pub const INVALID_GRANTS: &str =
    "Permessi non validi: un livello per modulo, senza Utenti e ruoli né Applicazioni";
pub const INVALID_LABEL: &str = "Etichetta al massimo 60 caratteri";
pub const INVALID_EXPIRES: &str = "Scadenza non valida: una data futura";
/// `not_found`.
pub const APPLICATION_NOT_FOUND: &str =
    "L'applicazione non esiste: potrebbe essere stata eliminata. Ricaricare la pagina";
pub const TOKEN_NOT_FOUND: &str = "Il token non esiste più: ricaricare la pagina";

/// Messaggi d'errore delle applicazioni, per l'elenco chiuso
/// (`crate::server::MANAGE_MESSAGES`).
pub const MESSAGES: &[&str] = &[
    FORBIDDEN,
    LIMIT_APPLICATIONS,
    LIMIT_TOKENS,
    LIMIT_REACHED,
    DUPLICATE_NAME,
    INVALID_NAME,
    INVALID_DESCRIPTION,
    INVALID_GRANTS,
    INVALID_LABEL,
    INVALID_EXPIRES,
    APPLICATION_NOT_FOUND,
    TOKEN_NOT_FOUND,
];

// ----------------------------------------------------------- etichette ----

/// Stato di un'applicazione.
pub fn status_label(active: bool) -> &'static str {
    if active {
        STATUS_ACTIVE
    } else {
        STATUS_DISABLED
    }
}

/// Stato di un token.
pub fn token_state_label(state: TokenState) -> &'static str {
    match state {
        TokenState::Active => TOKEN_ACTIVE,
        TokenState::Expired => TOKEN_EXPIRED,
        TokenState::Revoked => TOKEN_REVOKED,
    }
}

/// Riassunto dei permessi: quanti moduli hanno un livello diverso da
/// `Nessuno`.
pub fn grants_summary(granted: usize) -> String {
    match granted {
        0 => "Nessun modulo".to_string(),
        1 => "1 modulo".to_string(),
        n => format!("{n} moduli"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn labels_of_states_and_summary() {
        assert_eq!(status_label(true), "Attiva");
        assert_eq!(status_label(false), "Sospesa");
        assert_eq!(token_state_label(TokenState::Expired), "Scaduto");
        assert_eq!(token_state_label(TokenState::Revoked), "Revocato");
        assert_eq!(grants_summary(0), "Nessun modulo");
        assert_eq!(grants_summary(1), "1 modulo");
        assert_eq!(grants_summary(3), "3 moduli");
    }
}
