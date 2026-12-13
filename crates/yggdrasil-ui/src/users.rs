//! Testi di utenti, ruoli e cambio della password (Fase 4, pezzo 1),
//! condivisi fra il pannello web, la TUI e il server. Nessuna dipendenza dal
//! server, quindi si compila anche per il browser.
//!
//! I nomi e le descrizioni dei moduli non stanno qui: li manda il server
//! (`Module::label_it` e `Module::description_it`, in
//! [`crate::server::ModuleView`]), così un modulo nuovo compare da solo.

use crate::server::AccessLevel;

// ------------------------------------------------------------ titoli ----

/// Gruppo della barra del tenant e voce del menu della TUI.
pub const NAV_GROUP: &str = "Utenti e ruoli";
pub const USERS_TITLE: &str = "Utenti";
pub const USERS_DESCRIPTION: &str = "Chi accede al pannello e alla console del centralino. I permessi di ognuno vengono dai suoi ruoli: puoi agire solo su chi non ha permessi più alti dei tuoi.";
pub const ROLES_TITLE: &str = "Ruoli";
pub const ROLES_DESCRIPTION: &str = "Un ruolo dà a chi lo ha un livello per ogni modulo. Puoi creare e concedere solo ruoli che non superano i tuoi permessi; i ruoli di sistema si assegnano ma non si modificano.";
pub const PASSWORD_TITLE: &str = "Cambia password";
pub const PASSWORD_DESCRIPTION: &str = "Scegli una password nuova di almeno 8 caratteri, diversa da quella attuale. Le tue altre sessioni verranno chiuse.";
/// Spiegazione della pagina quando il cambio è obbligatorio.
pub const PASSWORD_FORCED_DESCRIPTION: &str = "Stai usando una password temporanea: prima di continuare scegline una nuova, di almeno 8 caratteri.";
pub const PLATFORM_TENANTS_TITLE: &str = "Tenant";
pub const PLATFORM_TENANTS_DESCRIPTION: &str = "I tenant del centralino. Da qui puoi creare utenti in un tenant, assegnare i ruoli (anche quelli della privacy) e reimpostare una password dimenticata: non puoi modificare, disattivare o eliminare utenti, né cambiare i ruoli del tenant.";
pub const PLATFORM_TENANT_USERS_TITLE: &str = "Utenti";

// ----------------------------------------------------------- colonne ----

pub const COL_NAME: &str = "Nome";
pub const COL_USERNAME: &str = "Utente";
pub const COL_EMAIL: &str = "Email";
pub const COL_ROLES: &str = "Ruoli";
pub const COL_STATUS: &str = "Stato";
pub const COL_EXTENSION: &str = "Interno";
pub const COL_LAST_LOGIN: &str = "Ultimo accesso";
pub const COL_SYSTEM: &str = "Sistema";
pub const COL_ROLE_USERS: &str = "Utenti";
pub const COL_PRIORITY: &str = "Priorità";
pub const COL_TENANT: &str = "Tenant";
pub const COL_TENANT_NAME: &str = "Nome";

pub const STATUS_ACTIVE: &str = "Attivo";
pub const STATUS_DISABLED: &str = "Disattivato";
pub const STATUS_MUST_CHANGE: &str = "Password da cambiare";
pub const TENANT_ACTIVE: &str = "Attivo";
pub const TENANT_SUSPENDED: &str = "Sospeso";
pub const YES: &str = "Sì";
pub const NO: &str = "No";
pub const NEVER: &str = "Mai";
pub const NONE: &str = "Nessuno";

// ------------------------------------------------------------- campi ----

pub const FIELD_USERNAME: &str = "Nome utente";
pub const FIELD_USERNAME_HINT: &str =
    "Da 3 a 64 caratteri fra a-z, 0-9, punto, _ e -. Non si cambia più.";
pub const FIELD_DISPLAY_NAME: &str = "Nome";
pub const FIELD_EMAIL: &str = "Email (facoltativa)";
pub const FIELD_PASSWORD: &str = "Password temporanea (facoltativa)";
pub const FIELD_PASSWORD_HINT: &str = "Lasciala vuota e il centralino ne genera una di 20 caratteri. In ogni caso l'utente dovrà cambiarla al primo accesso.";
pub const FIELD_ROLES: &str = "Ruoli";
pub const FIELD_ROLES_HINT: &str =
    "Solo i ruoli che non superano i tuoi permessi si possono scegliere.";
pub const FIELD_ROLE_NOT_ASSIGNABLE: &str = "Supera i tuoi permessi";
pub const FIELD_ACTIVE: &str = "Attivo";
pub const FIELD_CURRENT_PASSWORD: &str = "Password attuale";
pub const FIELD_NEW_PASSWORD: &str = "Nuova password";
pub const FIELD_CONFIRM_PASSWORD: &str = "Ripeti la nuova password";
pub const FIELD_ROLE_SLUG: &str = "Identificativo";
pub const FIELD_ROLE_SLUG_HINT: &str = "Da 3 a 40 caratteri fra a-z, 0-9 e -. Non si cambia più.";
pub const FIELD_ROLE_NAME: &str = "Nome";
pub const FIELD_ROLE_DESCRIPTION: &str = "Descrizione (facoltativa)";
pub const FIELD_ROLE_PRIORITY: &str = "Priorità";
pub const FIELD_ROLE_PRIORITY_HINT: &str = "Da 0 a 99, al massimo la tua.";
pub const FIELD_GRANTS: &str = "Permessi per modulo";
pub const FIELD_RESET_PASSWORD: &str = "Nuova password temporanea (facoltativa)";
pub const SEARCH_USERS: &str = "Cerca per nome, utente o email";

// ------------------------------------------------------------ azioni ----

pub const NEW_USER: &str = "Nuovo utente";
pub const CREATE_USER: &str = "Crea utente";
pub const EDIT_USER: &str = "Modifica";
pub const SAVE_USER: &str = "Salva";
pub const DISABLE_USER: &str = "Disattiva";
pub const ENABLE_USER: &str = "Riattiva";
pub const DELETE_USER: &str = "Elimina";
pub const RESET_PASSWORD: &str = "Reimposta password";
pub const SET_ROLES: &str = "Ruoli";
pub const SAVE_ROLES: &str = "Salva ruoli";
pub const NEW_ROLE: &str = "Nuovo ruolo";
pub const CREATE_ROLE: &str = "Crea ruolo";
pub const EDIT_ROLE: &str = "Modifica";
pub const SAVE_ROLE: &str = "Salva ruolo";
pub const DELETE_ROLE: &str = "Elimina";
/// Elenco dei tenant vuoto (piattaforma).
pub const NO_TENANTS: &str = "Nessun tenant.";
/// Elenco dei ruoli vuoto.
pub const NO_ROLES: &str = "Nessun ruolo.";
/// Apre un ruolo in sola lettura.
pub const VIEW_ROLE: &str = "Dettagli";
/// Pagina successiva dell'elenco degli utenti.
pub const NEXT_PAGE: &str = "Pagina successiva";
pub const CHANGE_PASSWORD: &str = "Cambia password";
pub const CANCEL: &str = "Annulla";
pub const CLOSE: &str = "Chiudi";
pub const SHOW_USERS: &str = "Utenti";
pub const BACK_TO_PANEL: &str = "Torna al pannello";

// ------------------------------------------------------------ esiti ----

pub const USER_CREATED: &str = "Utente creato";
pub const USER_SAVED: &str = "Utente salvato";
pub const USER_DISABLED: &str = "Utente disattivato: le sue sessioni sono chiuse";
pub const USER_ENABLED: &str = "Utente riattivato";
pub const USER_DELETED: &str = "Utente eliminato";
pub const ROLES_SAVED: &str = "Ruoli salvati";
pub const PASSWORD_RESET_DONE: &str = "Password reimpostata: le sessioni dell'utente sono chiuse e al prossimo accesso dovrà cambiarla";
pub const ROLE_CREATED: &str = "Ruolo creato";
pub const ROLE_SAVED: &str = "Ruolo salvato";
pub const ROLE_DELETED: &str = "Ruolo eliminato";
pub const PASSWORD_CHANGED: &str = "Password cambiata";

// ---------------------------------------------------------- dialoghi ----

/// Titolo del dialogo della password temporanea, mostrata una volta.
pub const GENERATED_PASSWORD_TITLE: &str = "Password temporanea";
pub const GENERATED_PASSWORD_NOTE: &str = "La vedi solo adesso: copiala e consegnala all'utente per un canale sicuro. Al primo accesso dovrà sceglierne una nuova.";
pub const GENERATED_PASSWORD_LABEL: &str = "Password";
pub const CHOSEN_PASSWORD_NOTE: &str =
    "L'utente entra con la password che hai scelto e al primo accesso dovrà cambiarla.";
pub const DELETE_USER_DESCRIPTION: &str = "L'utente non potrà più accedere. Si tolgono i suoi ruoli, le sue sessioni, i suoi contatti personali e il legame con l'interno; le voci del registro restano.";
pub const DISABLE_USER_DESCRIPTION: &str = "L'utente non potrà più accedere e le sue sessioni si chiudono. Ruoli, dati e interno restano; i suoi token personali restano sospesi e tornano a funzionare quando lo riattivi.";
pub const RESET_PASSWORD_DESCRIPTION: &str = "Le sessioni dell'utente si chiudono, anche i suoi token personali vengono revocati, e al prossimo accesso dovrà scegliere una password nuova.";
pub const DELETE_ROLE_DESCRIPTION: &str =
    "Il ruolo sparisce. Si può eliminare solo se nessun utente lo ha.";
pub const PASSWORD_MISMATCH: &str = "Le due password nuove non coincidono";

// ------------------------------------------------------- ruoli e livelli ----

/// Spiegazione accanto a un livello sopra i propri, non selezionabile.
pub const LEVEL_ABOVE_OWN: &str = "Sopra i tuoi permessi: non puoi concederlo";
/// Spiegazione dell'editor di un ruolo di sistema.
pub const SYSTEM_ROLE_READ_ONLY: &str = "Ruolo di sistema: si assegna ma non si modifica.";
/// Spiegazione dell'editor di un ruolo con permessi più alti dei propri.
pub const ROLE_ABOVE_OWN: &str =
    "Questo ruolo ha permessi più alti dei tuoi: puoi vederlo ma non modificarlo.";

/// I quattro livelli con il loro nome, dal più basso.
pub const LEVELS: [(AccessLevel, &str); 4] = [
    (AccessLevel::Nessuno, "Nessuno"),
    (AccessLevel::Elenco, "Elenco"),
    (AccessLevel::Lettura, "Lettura"),
    (AccessLevel::Scrittura, "Scrittura"),
];

/// Nome del livello.
pub fn level_label(level: AccessLevel) -> &'static str {
    LEVELS
        .iter()
        .find(|(known, _)| *known == level)
        .map_or("Nessuno", |(_, label)| *label)
}

/// Livello dal suo nome (`"Scrittura"`); `None` se sconosciuto.
pub fn level_from_label(label: &str) -> Option<AccessLevel> {
    LEVELS
        .iter()
        .find(|(_, known)| *known == label)
        .map(|(level, _)| *level)
}

// ------------------------------------------------------------ errori ----
//
// Un messaggio per ogni codice dei Valori della spec (e per ogni rifiuto
// dei servizi di utenti e ruoli): tutti in `MANAGE_MESSAGES`, mai il testo
// del dominio.

/// `forbidden`: regole di §6 (permessi più alti dei propri, se stessi,
/// piattaforma su ciò che non può fare, ruoli di sistema).
pub const FORBIDDEN: &str =
    "Operazione non permessa: riguarda permessi più alti dei tuoi, te stesso o un ruolo di sistema";
/// `last_user_manager`.
pub const LAST_USER_MANAGER: &str = "Operazione rifiutata: il tenant resterebbe senza alcun utente attivo che gestisce utenti e ruoli. Nomina prima un altro gestore";
/// `password_change_required`.
pub const PASSWORD_CHANGE_REQUIRED: &str = "Devi prima cambiare la password";
/// `unsupported_auth_source`.
pub const UNSUPPORTED_AUTH_SOURCE: &str =
    "La password di questo utente non si gestisce dal centralino";
/// Il blocco amministrativo del tenant (utenti, ruoli, applicazioni) è
/// occupato da un'altra modifica.
pub const BUSY: &str = "Un'altra modifica amministrativa è in corso: riprovare";
/// `not_found` dell'utente o del ruolo.
pub const USER_NOT_FOUND: &str =
    "L'utente non esiste: potrebbe essere stato eliminato. Ricaricare la pagina";
pub const ROLE_NOT_FOUND: &str =
    "Il ruolo non esiste: potrebbe essere stato eliminato. Ricaricare la pagina";
pub const TENANT_NOT_FOUND: &str = "Il tenant non esiste";
/// `validation` dei campi dell'utente.
pub const INVALID_USERNAME: &str = "Nome utente non valido: da 3 a 64 caratteri fra a-z, 0-9, punto, _ e -, che inizia con una lettera o una cifra";
pub const INVALID_DISPLAY_NAME: &str = "Nome obbligatorio, al massimo 100 caratteri";
pub const INVALID_USER_EMAIL: &str =
    "Email non valida: nome@dominio, con un punto nel dominio, al massimo 254 caratteri";
pub const WEAK_PASSWORD: &str = "Password troppo corta: almeno 8 caratteri";
pub const SAME_PASSWORD: &str = "La nuova password deve essere diversa da quella attuale";
pub const WRONG_CURRENT_PASSWORD: &str = "La password attuale non è corretta";
pub const UNKNOWN_ROLE: &str = "Uno dei ruoli scelti non esiste più: ricaricare la pagina";
/// `duplicate` del nome utente.
pub const DUPLICATE_USERNAME: &str = "Nome utente già usato";
/// `validation` dei campi del ruolo.
pub const INVALID_ROLE_SLUG: &str = "Identificativo non valido: da 3 a 40 caratteri fra a-z, 0-9 e -, che inizia con una lettera o una cifra, diverso da tenant-admin e privacy-admin";
pub const INVALID_ROLE_NAME: &str = "Nome obbligatorio, al massimo 60 caratteri";
pub const INVALID_ROLE_DESCRIPTION: &str = "Descrizione al massimo 200 caratteri";
pub const INVALID_ROLE_PRIORITY: &str = "Priorità non valida: un numero intero da 0 a 99";
pub const INVALID_GRANTS: &str = "Permessi non validi: un livello dell'elenco per ogni modulo";
/// `duplicate` del ruolo.
pub const DUPLICATE_ROLE_SLUG: &str = "Esiste già un ruolo con questo identificativo";
pub const DUPLICATE_ROLE_NAME: &str = "Esiste già un ruolo con questo nome";
/// `in_use` del ruolo (`{}`: i nomi utente).
pub const ROLE_IN_USE: &str = "Il ruolo è assegnato agli utenti: {}";

/// Messaggi d'errore di utenti e ruoli, per l'elenco chiuso
/// (`crate::server::MANAGE_MESSAGES`).
pub const MESSAGES: &[&str] = &[
    FORBIDDEN,
    LAST_USER_MANAGER,
    PASSWORD_CHANGE_REQUIRED,
    UNSUPPORTED_AUTH_SOURCE,
    BUSY,
    USER_NOT_FOUND,
    ROLE_NOT_FOUND,
    TENANT_NOT_FOUND,
    INVALID_USERNAME,
    INVALID_DISPLAY_NAME,
    INVALID_USER_EMAIL,
    WEAK_PASSWORD,
    SAME_PASSWORD,
    WRONG_CURRENT_PASSWORD,
    UNKNOWN_ROLE,
    DUPLICATE_USERNAME,
    INVALID_ROLE_SLUG,
    INVALID_ROLE_NAME,
    INVALID_ROLE_DESCRIPTION,
    INVALID_ROLE_PRIORITY,
    INVALID_GRANTS,
    DUPLICATE_ROLE_SLUG,
    DUPLICATE_ROLE_NAME,
    ROLE_IN_USE,
    PASSWORD_MISMATCH,
];

// ---------------------------------------------- campi delle server function ----

/// Separatore degli slug dei ruoli e delle voci dei permessi nei campi delle
/// server function (slug e nomi dei moduli non contengono virgole).
pub const LIST_SEPARATOR: char = ',';

/// Slug dei ruoli da un campo (`"a,b"`): spazi tolti, vuoti scartati,
/// ripetizioni tolte (resta la prima).
pub fn parse_roles(value: &str) -> Vec<String> {
    let mut roles: Vec<String> = Vec::new();
    for slug in value.split(LIST_SEPARATOR).map(str::trim) {
        if !slug.is_empty() && !roles.iter().any(|known| known == slug) {
            roles.push(slug.to_string());
        }
    }
    roles
}

/// Campo dagli slug dei ruoli (inverso di [`parse_roles`]).
pub fn join_roles(roles: &[String]) -> String {
    roles.join(",")
}

/// Voci dei permessi da un campo `"Extensions:Scrittura,Users:Elenco"`
/// (modulo come nell'API, livello per nome). `None` se una voce non ha la
/// forma `modulo:livello` o il livello è sconosciuto; il modulo lo
/// controlla il server.
pub fn parse_grants(value: &str) -> Option<Vec<crate::server::GrantView>> {
    let mut grants = Vec::new();
    for entry in value.split(LIST_SEPARATOR).map(str::trim) {
        if entry.is_empty() {
            continue;
        }
        let (module, level) = entry.split_once(':')?;
        let module = module.trim();
        if module.is_empty() {
            return None;
        }
        grants.push(crate::server::GrantView {
            module: module.to_string(),
            level: level_from_label(level.trim())?,
        });
    }
    Some(grants)
}

/// Campo dalle voci dei permessi (inverso di [`parse_grants`]); le voci
/// `Nessuno` si omettono.
pub fn join_grants(grants: &[crate::server::GrantView]) -> String {
    grants
        .iter()
        .filter(|grant| grant.level != AccessLevel::Nessuno)
        .map(|grant| format!("{}:{}", grant.module, level_label(grant.level)))
        .collect::<Vec<_>>()
        .join(",")
}

/// «Nome (utente)» di un utente; solo l'utente se il nome è vuoto.
pub fn user_label(display_name: &str, username: &str) -> String {
    if display_name.trim().is_empty() {
        username.to_string()
    } else {
        format!("{display_name} ({username})")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server::GrantView;

    #[test]
    fn roles_field_round_trip() {
        assert_eq!(
            parse_roles(" a , b,,a "),
            vec!["a".to_string(), "b".to_string()]
        );
        assert_eq!(join_roles(&parse_roles("x,y")), "x,y");
        assert!(parse_roles("").is_empty());
    }

    #[test]
    fn grants_field_round_trip_and_rejects_bad_entries() {
        let grants = parse_grants("Extensions:Scrittura, Users:Elenco").expect("valide");
        assert_eq!(
            grants,
            vec![
                GrantView {
                    module: "Extensions".to_string(),
                    level: AccessLevel::Scrittura,
                },
                GrantView {
                    module: "Users".to_string(),
                    level: AccessLevel::Elenco,
                },
            ]
        );
        assert_eq!(join_grants(&grants), "Extensions:Scrittura,Users:Elenco");
        assert_eq!(parse_grants(""), Some(Vec::new()));
        assert_eq!(parse_grants("Users"), None);
        assert_eq!(parse_grants("Users:Tutto"), None);
        assert_eq!(parse_grants(":Elenco"), None);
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
    fn levels_have_labels_both_ways() {
        for (level, label) in LEVELS {
            assert_eq!(level_label(level), label);
            assert_eq!(level_from_label(label), Some(level));
        }
    }
}
