//! Testi e conversioni pure dei webhook (Fase 4, pezzo 9, spec §20),
//! condivisi fra il pannello web, la TUI e il server. Nessuna dipendenza dal
//! server, quindi si compila anche per il browser.
//!
//! Il segreto, l'URL intero e il corpo di una consegna non passano mai da
//! qui: [`url_display`] mostra solo origine e percorso accorciato.

use crate::server::{ManageError, WebhookNetworkRow};
use yggdrasil_wire::security::ScriptDbNetworkRow;

// ------------------------------------------------------------ titoli ----

pub const SECTION_TITLE: &str = "Webhook";
pub const SECTION_DESCRIPTION: &str = "Indirizzi che il centralino chiama con una richiesta POST firmata quando succede un evento dei tipi scelti. Al massimo 5 per applicazione e 50 per tenant.";
pub const TITLE: &str = "Webhook";
pub const DETAIL_DESCRIPTION: &str =
    "Indirizzo, tipi di evento e stato del webhook, il suo segreto e il registro delle consegne.";
pub const SETTINGS_TITLE: &str = "Impostazioni";
pub const SECRET_TITLE: &str = "Segreto";
pub const SECRET_DESCRIPTION: &str = "Il destinatario verifica la firma di ogni richiesta con il segreto (Standard Webhooks). Il segreto si vede una sola volta, quando lo crei o lo ruoti.";
pub const DELIVERIES_TITLE: &str = "Consegne";
pub const DELIVERIES_DESCRIPTION: &str =
    "Dalla più recente. Il registro conserva le consegne per 7 giorni.";
pub const ATTEMPTS_TITLE: &str = "Tentativi";
pub const PAYLOAD_TITLE: &str = "Corpo";
pub const DELIVERY_TITLE: &str = "Consegna";

// ----------------------------------------------------------- colonne ----

pub const COL_URL: &str = "Indirizzo";
pub const COL_EVENTS: &str = "Eventi";
pub const COL_STATUS: &str = "Stato";
pub const COL_LAST_DELIVERY: &str = "Ultima consegna";
pub const COL_DATE: &str = "Data";
pub const COL_EVENT: &str = "Evento";
pub const COL_ATTEMPTS: &str = "Tentativi";
pub const COL_OUTCOME: &str = "Ultimo esito";
pub const COL_AT: &str = "Quando";
pub const COL_DURATION: &str = "Durata";
pub const COL_RESULT: &str = "Esito";
pub const COL_NETWORK: &str = "Rete";
pub const COL_TENANTS: &str = "Tenant";

pub const NEVER: &str = "Mai";
pub const NO_DESCRIPTION: &str = "—";
/// Elenco vuoto della scheda dell'applicazione.
pub const NO_WEBHOOKS: &str = "Nessun webhook";
pub const NO_WEBHOOKS_HINT: &str =
    "Creane uno per ricevere gli eventi di questa applicazione sul tuo indirizzo.";
pub const NO_DELIVERIES: &str = "Nessuna consegna";
pub const NO_DELIVERIES_HINT: &str =
    "Le consegne compaiono qui appena succede un evento dei tipi scelti, o con «Prova».";
pub const NO_ATTEMPTS: &str = "Nessun tentativo ancora.";

// ------------------------------------------------------------- campi ----

pub const FIELD_URL: &str = "Indirizzo (URL)";
pub const FIELD_URL_HINT: &str = "Fino a 2048 caratteri, senza utente, password né frammento. https; http solo verso una rete interna aperta dalla piattaforma.";
pub const FIELD_DESCRIPTION: &str = "Descrizione (facoltativa)";
pub const FIELD_DESCRIPTION_HINT: &str = "Al massimo 200 caratteri.";
pub const FIELD_EVENTS: &str = "Eventi";
pub const FIELD_EVENTS_HINT: &str = "I tipi che l'applicazione ha il permesso di vedere. Un tipo nuovo del catalogo entra da solo in «Tutti gli eventi permessi».";
pub const ALL_EVENTS: &str = "Tutti gli eventi permessi";
pub const ALL_EVENTS_HINT: &str = "Oggi e in futuro, secondo i permessi dell'applicazione.";
pub const FIELD_ENABLED: &str = "Acceso";
pub const FIELD_ENABLED_HINT: &str = "Spento, non parte nessuna consegna nuova e quelle in coda si annullano. La prova resta possibile.";
pub const FIELD_NETWORK: &str = "Rete (CIDR)";
pub const FIELD_NETWORK_HINT: &str =
    "Per esempio 192.168.10.0/24: deve stare tutta nelle reti interne.";
pub const FIELD_NETWORK_TENANTS: &str = "Tenant ammessi";
pub const ALL_TENANTS: &str = "Tutti i tenant";
pub const ALL_TENANTS_CELL: &str = "Tutti";
pub const FILTER_STATUS: &str = "Stato";
pub const FILTER_ALL: &str = "Tutti";

// ------------------------------------------------------------ azioni ----

pub const NEW_WEBHOOK: &str = "Nuovo webhook";
pub const CREATE_WEBHOOK: &str = "Crea webhook";
pub const OPEN: &str = "Dettaglio";
pub const SAVE: &str = "Salva";
pub const CANCEL: &str = "Annulla";
pub const CLOSE: &str = "Chiudi";
pub const BACK: &str = "Torna all'applicazione";
pub const PING: &str = "Prova";
pub const DELETE: &str = "Elimina";
pub const REACTIVATE: &str = "Riattiva";
pub const ROTATE: &str = "Ruota il segreto";
pub const KEEP_PREVIOUS: &str = "Mantieni il segreto precedente per 24 ore";
pub const KEEP_PREVIOUS_HINT: &str = "Per 24 ore le richieste portano due firme: il destinatario cambia segreto senza perdere eventi.";
pub const LOAD_MORE: &str = "Carica altre";
pub const RETRY: &str = "Ritenta";
pub const SHOW_DELIVERY: &str = "Dettagli";
pub const ADD_NETWORK: &str = "Aggiungi";
pub const REMOVE_NETWORK: &str = "Togli";

// ------------------------------------------------------------ esiti ----

pub const CREATED: &str = "Webhook creato";
pub const SAVED: &str = "Webhook salvato";
pub const REACTIVATED: &str = "Webhook riattivato";
pub const DELETED: &str = "Webhook eliminato con le sue consegne";
pub const RETRY_QUEUED: &str = "Consegna rimessa in coda: il prossimo tentativo parte subito";
pub const SECRET_ROTATED: &str = "Segreto ruotato: il destinatario deve usare quello nuovo";
pub const NETWORKS_SAVED: &str = "Reti dei webhook salvate: valgono dalla connessione successiva";

// ---------------------------------------------------------- dialoghi ----

pub const SECRET_SHOWN_TITLE: &str = "Segreto del webhook";
pub const SECRET_COPY_NOW: &str = "Copia il segreto adesso: non sarà più visibile";
pub const SECRET_VALUE_LABEL: &str = "Segreto";
pub const SECRET_VALUE_HIDDEN: &str =
    "Il segreto attuale non si può rileggere: per averne uno nuovo, ruotalo.";
pub const SECRET_USAGE: &str = "Il destinatario lo usa per verificare l'intestazione «webhook-signature» di ogni richiesta (Standard Webhooks).";
pub const DELETE_DESCRIPTION: &str = "Il webhook e le sue consegne spariscono; quelle in coda non partono più. Il destinatario non riceve più nulla.";
pub const ROTATE_DESCRIPTION: &str =
    "Il segreto attuale non si vede più: il nuovo compare una volta sola.";
pub const SUSPENDED_TITLE: &str = "Webhook sospeso";
pub const SUSPENDED_DESCRIPTION: &str = "Dopo 10 consegne fallite di fila il centralino ha smesso di inviare. Sistema il destinatario e riattivalo: le consegne già in coda ripartono.";
pub const PAYLOAD_HIDDEN: &str = "corpo nascosto: serve Dati personali";
pub const REMOVE_NETWORK_DESCRIPTION: &str = "I webhook verso questa rete falliranno dalla connessione successiva con «indirizzo non ammesso».";
pub const NETWORKS_TITLE: &str = "Reti interne raggiungibili dai webhook";
pub const NETWORKS_DESCRIPTION: &str = "Di norma un webhook raggiunge solo indirizzi pubblici, in https. Qui si aprono reti interne per tutti i tenant o per alcuni; mai loopback, link-local o indirizzi riservati.";
pub const NO_NETWORKS: &str = "Nessuna rete aperta";
pub const NO_NETWORKS_HINT: &str = "Solo gli indirizzi pubblici sono raggiungibili dai webhook.";
pub const NO_TENANTS_CHOSEN: &str = "Scegli almeno un tenant, o «Tutti i tenant».";

// Database degli script (Fase 5, pezzo 6, spec dei database §14, §26, P12):
// la scheda della sicurezza della piattaforma accanto alle reti dei webhook.
pub const DB_NETWORKS_TAB: &str = "Database degli script";
pub const DB_NETWORKS_TITLE: &str = "Indirizzi non pubblici dei database degli script";
pub const DB_NETWORKS_DESCRIPTION: &str = "Di norma uno script raggiunge un database solo su un indirizzo pubblico, con TLS. Qui si ammettono reti interne, il loopback o il link-local, solo sulle porte indicate, per tutti i tenant o per alcuni. Le reti aperte ai webhook valgono già anche per i database; il MongoDB del centralino non si ammette mai.";
pub const COL_PORTS: &str = "Porte";
pub const FIELD_DB_NETWORK: &str = "Rete";
pub const FIELD_DB_NETWORK_HINT: &str = "Una rete in notazione CIDR tutta interna, tutta nel loopback o tutta nel link-local, per esempio 10.20.0.0/24 o 127.0.0.1/32.";
pub const FIELD_DB_PORTS: &str = "Porte";
pub const FIELD_DB_PORTS_HINT: &str = "Da 1 a 10 porte separate da virgola, per esempio 5432, 1433. Sono obbligatorie: una rete locale senza porta aprirebbe anche i servizi del centralino.";
pub const ADD_DB_NETWORK: &str = "Ammetti";
pub const NO_DB_NETWORKS: &str = "Nessun indirizzo non pubblico ammesso";
pub const NO_DB_NETWORKS_HINT: &str =
    "Gli script raggiungono i database pubblici e quelli nelle reti aperte ai webhook.";
pub const DB_NETWORKS_SAVED: &str =
    "Indirizzi dei database salvati: valgono dalla connessione successiva";
pub const DB_NETWORK_CONFIRM_DESCRIPTION: &str = "Gli script dei tenant scelti potranno collegarsi a un database a questi indirizzi e porte, anche in chiaro, dalla connessione successiva.";
pub const REMOVE_DB_NETWORK_DESCRIPTION: &str = "Gli script che usano un database a questi indirizzi falliranno dalla connessione successiva con «blocked».";

/// Le porte di una voce, separate da virgola.
pub fn ports_label(ports: &[u16]) -> String {
    ports
        .iter()
        .map(u16::to_string)
        .collect::<Vec<_>>()
        .join(", ")
}

/// La domanda della conferma prima di ammettere una voce: rete e porte.
pub fn db_network_confirm_title(network: &str, ports: &[u16]) -> String {
    format!("Ammettere {network} sulle porte {}?", ports_label(ports))
}

/// La domanda della conferma prima di togliere una voce: rete e porte.
pub fn db_network_remove_title(network: &str, ports: &[u16]) -> String {
    format!("Togliere {network} sulle porte {}?", ports_label(ports))
}

// ------------------------------------------------------------ errori ----
//
// Un messaggio per ogni rifiuto dei servizi dei webhook: tutti in
// `MANAGE_MESSAGES`, mai il testo del dominio né di reqwest.

pub const WEBHOOK_NOT_FOUND: &str = "Il webhook o l'applicazione non esistono: potrebbero essere stati eliminati. Ricaricare la pagina";
pub const DELIVERY_NOT_FOUND: &str = "La consegna non esiste più (il registro le conserva per 7 giorni) o il webhook è stato eliminato. Ricaricare la pagina";
pub const LIMIT_WEBHOOKS: &str = "Limite raggiunto: al massimo 5 webhook per applicazione e 50 per tenant. Eliminane uno prima di crearne un altro";
pub const LIMIT_PENDING: &str =
    "Limite raggiunto: il webhook ha già 1000 consegne in coda. Attendi che si svuotino";
pub const INVALID_URL: &str = "Indirizzo non valido: un URL assoluto fino a 2048 caratteri, https (http solo verso una rete interna aperta), senza utente, password né frammento, verso un indirizzo raggiungibile";
pub const INVALID_EVENTS: &str = "Eventi non validi: da 1 a 20 tipi del catalogo, senza doppioni, e solo tipi che l'applicazione ha il permesso di vedere";
pub const INVALID_NETWORKS: &str = "Reti non valide: ogni rete deve stare tutta fra le reti interne (non pubbliche né vietate), senza doppioni, con tenant esistenti, al più 50";
/// Modelli con la rete (`{}`) per gli errori delle reti della piattaforma.
pub const NETWORK_NEVER_TEMPLATE: &str =
    "La rete {} non si apre mai: è riservata (loopback, link-local o simili)";
pub const NETWORK_PUBLIC_TEMPLATE: &str =
    "La rete {} è pubblica o la tocca: una rete pubblica è già raggiungibile";
pub const NETWORK_DUPLICATE_TEMPLATE: &str = "La rete {} è ripetuta nell'elenco";
pub const NETWORK_TENANT_TEMPLATE: &str = "La rete {} nomina un tenant che non esiste";
pub const NETWORKS_LIMIT: &str = "Al più 50 reti aperte ai webhook";
// Lista della piattaforma per i database degli script (Fase 5, pezzo 6,
// spec dei database §14): accanto alle reti dei webhook, con le porte.
pub const DB_NETWORKS_INVALID: &str = "Indirizzi dei database non validi: ogni voce è una rete tutta interna, tutta nel loopback o tutta nel link-local, con da 1 a 10 porte, tenant esistenti, senza doppioni, al più 50 voci";
/// Modelli con la rete (`{}`) per gli errori della lista dei database.
pub const DB_NETWORK_CLASS_TEMPLATE: &str = "La rete {} non si ammette per i database: deve stare tutta fra le reti interne, tutta nel loopback o tutta nel link-local";
pub const DB_NETWORK_PORTS_TEMPLATE: &str =
    "La rete {} vuole da 1 a 10 porte, ognuna fra 1 e 65535";
pub const DB_NETWORK_OWN_MONGO_TEMPLATE: &str =
    "La rete {} comprende il MongoDB del centralino: scegli un'altra porta o un'altra rete";
pub const DB_NETWORK_DUPLICATE_TEMPLATE: &str =
    "La rete {} è ripetuta con le stesse porte e gli stessi tenant";
pub const DB_NETWORKS_LIMIT: &str = "Al più 50 voci per i database degli script";
pub const DB_NETWORKS_OWN_MONGO_UNKNOWN: &str = "Il MongoDB del centralino non è ancora noto: per ora nessuna voce si accetta. Riprova fra poco";
pub const INVALID_FILTER: &str = "Filtro non valido: scegli uno stato dell'elenco";
pub const PING_RUNNING: &str = "Una prova di questo webhook è già in corso: attendi il risultato";
pub const RETRY_NOT_ALLOWED: &str =
    "Si ritentano solo le consegne fallite, scartate o annullate: questa non lo è";
pub const RETRY_WEBHOOK_OFF: &str = "Il webhook è spento: accendilo prima di ritentare";
pub const RETRY_WEBHOOK_SUSPENDED: &str = "Il webhook è sospeso: riattivalo prima di ritentare";
pub const RETRY_APPLICATION_OFF: &str = "L'applicazione è sospesa: riattivala prima di ritentare";
pub const CONFLICT: &str = "L'operazione non è possibile nello stato attuale: ricaricare la pagina";

/// Messaggi d'errore dei webhook, per l'elenco chiuso
/// (`crate::server::MANAGE_MESSAGES`).
pub const MESSAGES: &[&str] = &[
    WEBHOOK_NOT_FOUND,
    DELIVERY_NOT_FOUND,
    LIMIT_WEBHOOKS,
    LIMIT_PENDING,
    INVALID_URL,
    INVALID_EVENTS,
    INVALID_NETWORKS,
    NETWORK_NEVER_TEMPLATE,
    NETWORK_PUBLIC_TEMPLATE,
    NETWORK_DUPLICATE_TEMPLATE,
    NETWORK_TENANT_TEMPLATE,
    NETWORKS_LIMIT,
    DB_NETWORKS_INVALID,
    DB_NETWORK_CLASS_TEMPLATE,
    DB_NETWORK_PORTS_TEMPLATE,
    DB_NETWORK_OWN_MONGO_TEMPLATE,
    DB_NETWORK_DUPLICATE_TEMPLATE,
    DB_NETWORKS_LIMIT,
    DB_NETWORKS_OWN_MONGO_UNKNOWN,
    INVALID_FILTER,
    PING_RUNNING,
    RETRY_NOT_ALLOWED,
    RETRY_WEBHOOK_OFF,
    RETRY_WEBHOOK_SUSPENDED,
    RETRY_APPLICATION_OFF,
    CONFLICT,
];

// ----------------------------------------------------------- etichette ----

/// Percorso massimo mostrato (caratteri), poi «…».
const PATH_MAX: usize = 30;

/// L'URL come si mostra in un elenco: schema, host, porta e percorso
/// accorciato. Mai la query, il frammento né le credenziali (`utente:password@`):
/// potrebbero portare un token.
pub fn url_display(url: &str) -> String {
    let url = url.trim();
    let (scheme, rest) = match url.split_once("://") {
        Some((scheme, rest)) => (Some(scheme), rest),
        None => (None, url),
    };
    let rest = rest.split(['?', '#']).next().unwrap_or_default();
    let (authority, path) = match rest.find('/') {
        Some(at) => rest.split_at(at),
        None => (rest, ""),
    };
    let host = authority.rsplit('@').next().unwrap_or_default();
    let path = if path == "/" { "" } else { path };
    let path = if path.chars().count() > PATH_MAX {
        let head: String = path.chars().take(PATH_MAX).collect();
        format!("{head}…")
    } else {
        path.to_string()
    };
    match scheme {
        Some(scheme) => format!("{scheme}://{host}{path}"),
        None => format!("{host}{path}"),
    }
}

/// Stato del webhook (`active`, `disabled`, `suspended`) in italiano.
pub fn status_label(status: &str) -> &'static str {
    match status {
        "active" => "Attivo",
        "disabled" => "Spento",
        "suspended" => "Sospeso",
        _ => "—",
    }
}

/// Stato di una consegna (`pending`, `delivered`, `failed`, `dropped`,
/// `cancelled`) in italiano.
pub fn delivery_status_label(status: &str) -> &'static str {
    match status {
        "pending" => "In coda",
        "delivered" => "Consegnata",
        "failed" => "Fallita",
        "dropped" => "Scartata",
        "cancelled" => "Annullata",
        _ => "—",
    }
}

/// Le consegne che si possono rimettere in coda.
pub fn is_retryable(status: &str) -> bool {
    matches!(status, "failed" | "dropped" | "cancelled")
}

/// Esito di un tentativo in una riga: il codice HTTP, o il motivo del
/// fallimento con il nostro testo (mai quello di `reqwest`).
pub fn attempt_outcome(status_code: Option<u16>, error: Option<&str>) -> String {
    match (status_code, error) {
        (Some(code), Some("http_status")) => format!("Risposta HTTP {code}"),
        (_, Some(error)) => attempt_error_label(error).to_string(),
        (Some(code), None) => format!("HTTP {code}"),
        (None, None) => "—".to_string(),
    }
}

/// Codice di errore di un tentativo (spec §9.4) in italiano.
pub fn attempt_error_label(error: &str) -> &'static str {
    match error {
        "timeout" => "Tempo scaduto",
        "connect" => "Connessione non riuscita",
        "dns" => "Nome non risolto",
        "tls" => "Errore TLS",
        "redirect" => "Reindirizzamento non seguito",
        "http_status" => "Risposta non 2xx",
        "blocked_address" => "Indirizzo non ammesso",
        "insecure_url" => "URL in chiaro non ammesso",
        "internal" => "Errore interno",
        _ => "Errore",
    }
}

/// Motivo della chiusura di una consegna (spec §10.3) in italiano.
pub fn closure_label(error: &str) -> &'static str {
    match error {
        "webhook_missing" => "Webhook cancellato",
        "webhook_disabled" => "Webhook spento",
        "webhook_suspended" => "Webhook sospeso",
        "application_disabled" => "Applicazione sospesa",
        "forbidden" => "Tipo non più permesso all'applicazione",
        _ => attempt_error_label(error),
    }
}

/// Riga dei gruppi nel riassunto degli eventi: «3 eventi».
pub fn events_summary(count: u32) -> String {
    match count {
        0 => "Nessun evento".to_string(),
        1 => "1 evento".to_string(),
        n => format!("{n} eventi"),
    }
}

/// Esito di una prova per il toast.
pub fn ping_message(status: &str, outcome: &str) -> String {
    format!(
        "Prova: {} ({outcome})",
        delivery_status_label(status).to_lowercase()
    )
}

// -------------------------------------------------------- conversioni ----

/// Gruppo di un nome di tipo (`call.ringing` → `call`).
pub fn group_of(event_type: &str) -> &str {
    event_type.split('.').next().unwrap_or(event_type)
}

/// I nomi della sottoscrizione (`*`, `<gruppo>.*`, tipi esatti) come caselle:
/// `(tutti, tipi spuntati)` rispetto ai nomi del catalogo `types`. Un nome
/// che non indica alcun tipo del catalogo si ignora.
pub fn checked_events(events: &[String], types: &[String]) -> (bool, Vec<String>) {
    if events.iter().any(|name| name == "*") {
        return (true, types.to_vec());
    }
    let checked = types
        .iter()
        .filter(|name| {
            events.iter().any(|event| {
                event.as_str() == name.as_str()
                    || event
                        .strip_suffix('*')
                        .is_some_and(|prefix| prefix.ends_with('.') && name.starts_with(prefix))
            })
        })
        .cloned()
        .collect();
    (false, checked)
}

/// I nomi da mandare al server: `*` con «Tutti gli eventi permessi»; se le
/// caselle non sono cambiate rispetto a `original`, i nomi com'erano (una
/// famiglia `call.*` resta tale); altrimenti i tipi spuntati.
pub fn events_to_send(
    original: &[String],
    types: &[String],
    all: bool,
    checked: &[String],
) -> Vec<String> {
    if all {
        return vec!["*".to_string()];
    }
    let (was_all, was_checked) = checked_events(original, types);
    let same = !was_all
        && was_checked.len() == checked.len()
        && was_checked.iter().all(|name| checked.contains(name));
    if same {
        return original.to_vec();
    }
    types
        .iter()
        .filter(|name| checked.contains(name))
        .cloned()
        .collect()
}

/// Le reti come il campo della server function: voci separate da `;`, ogni
/// voce `rete` o `rete=tenant1,tenant2` (senza tenant: tutti).
pub fn networks_field(networks: &[WebhookNetworkRow]) -> String {
    networks
        .iter()
        .map(|row| match &row.tenants {
            None => row.network.clone(),
            Some(tenants) => format!("{}={}", row.network, tenants.join(",")),
        })
        .collect::<Vec<_>>()
        .join(";")
}

/// Inverso di [`networks_field`]. Un tenant vuoto dopo `=` è un errore sul
/// campo `networks`.
pub fn networks_of(text: &str) -> Result<Vec<WebhookNetworkRow>, ManageError> {
    let mut rows = Vec::new();
    for entry in text.split(';').map(str::trim).filter(|e| !e.is_empty()) {
        let (network, tenants) = match entry.split_once('=') {
            None => (entry, None),
            Some((network, tenants)) => {
                let tenants: Vec<String> = tenants
                    .split(',')
                    .map(str::trim)
                    .filter(|tenant| !tenant.is_empty())
                    .map(str::to_string)
                    .collect();
                if tenants.is_empty() {
                    return Err(ManageError::at("networks", INVALID_NETWORKS));
                }
                (network, Some(tenants))
            }
        };
        rows.push(WebhookNetworkRow {
            network: network.trim().to_string(),
            tenants,
        });
    }
    Ok(rows)
}

/// La lista dei database degli script in un solo campo di testo: voci
/// separate da `;`, ognuna `<rete> <porte>[=<tenant>,…]` con le porte
/// separate da virgola, per esempio `127.0.0.1/32 3306=acme;10.20.0.0/24
/// 5432,1433`. Senza `=` la voce vale per tutti i tenant.
pub fn db_networks_field(networks: &[ScriptDbNetworkRow]) -> String {
    networks
        .iter()
        .map(|row| {
            let ports = row
                .ports
                .iter()
                .map(u16::to_string)
                .collect::<Vec<_>>()
                .join(",");
            match &row.tenants {
                None => format!("{} {ports}", row.network),
                Some(tenants) => format!("{} {ports}={}", row.network, tenants.join(",")),
            }
        })
        .collect::<Vec<_>>()
        .join(";")
}

/// Inverso di [`db_networks_field`]. Una porta che non è un numero fra 0 e
/// 65535 o un tenant vuoto dopo `=` sono un errore sul campo `networks`; le
/// altre regole (porte da 1 a 10, classi delle reti) le controlla il server.
pub fn db_networks_of(text: &str) -> Result<Vec<ScriptDbNetworkRow>, ManageError> {
    let invalid = || ManageError::at("networks", DB_NETWORKS_INVALID);
    let mut rows = Vec::new();
    for entry in text.split(';').map(str::trim).filter(|e| !e.is_empty()) {
        let (head, tenants) = match entry.split_once('=') {
            None => (entry, None),
            Some((head, tenants)) => {
                let tenants: Vec<String> = tenants
                    .split(',')
                    .map(str::trim)
                    .filter(|tenant| !tenant.is_empty())
                    .map(str::to_string)
                    .collect();
                if tenants.is_empty() {
                    return Err(invalid());
                }
                (head, Some(tenants))
            }
        };
        let (network, ports) = head
            .trim()
            .split_once(char::is_whitespace)
            .unwrap_or((head, ""));
        let ports = ports
            .split(',')
            .map(str::trim)
            .filter(|port| !port.is_empty())
            .map(|port| port.parse::<u16>().map_err(|_| invalid()))
            .collect::<Result<Vec<u16>, ManageError>>()?;
        rows.push(ScriptDbNetworkRow {
            network: network.trim().to_string(),
            ports,
            tenants,
        });
    }
    Ok(rows)
}

/// Le reti di una voce in una cella: i tenant separati da virgola o «Tutti».
pub fn tenants_label(tenants: &Option<Vec<String>>) -> String {
    match tenants {
        None => ALL_TENANTS_CELL.to_string(),
        Some(tenants) => tenants.join(", "),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn db_networks_field_roundtrip() {
        let rows = vec![
            ScriptDbNetworkRow {
                network: "127.0.0.1/32".to_string(),
                ports: vec![3306],
                tenants: Some(vec!["acme".to_string(), "beta".to_string()]),
            },
            ScriptDbNetworkRow {
                network: "10.20.0.0/24".to_string(),
                ports: vec![5432, 1433],
                tenants: None,
            },
        ];
        let field = db_networks_field(&rows);
        assert_eq!(field, "127.0.0.1/32 3306=acme,beta;10.20.0.0/24 5432,1433");
        assert_eq!(db_networks_of(&field).unwrap(), rows);
        assert_eq!(
            db_networks_of(" 10.0.0.0/8  5432 , 3306 ; ").unwrap()[0].ports,
            vec![5432, 3306]
        );
        // Senza porte: la voce passa vuota e la rifiuta il server.
        assert!(db_networks_of("10.0.0.0/8").unwrap()[0].ports.is_empty());
        for bad in ["10.0.0.0/8 abc", "10.0.0.0/8 70000", "10.0.0.0/8 5432="] {
            assert!(db_networks_of(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn url_display_never_shows_query_or_credentials() {
        let shown = url_display("https://u:p@crm.example.com/a/molto/lungo/percorso?k=segreto");
        assert!(!shown.contains("segreto"), "{shown}");
        assert!(!shown.contains("u:p"), "{shown}");
        assert!(!shown.contains('@'), "{shown}");
        assert!(shown.starts_with("https://crm.example.com/"), "{shown}");
        let long = url_display(&format!("https://crm.example.com/{}", "x".repeat(100)));
        assert!(long.ends_with('…'), "{long}");
        assert!(long.chars().count() < 60, "{long}");
        assert_eq!(url_display("http://10.0.0.5:8080/"), "http://10.0.0.5:8080");
        assert_eq!(
            url_display("https://crm.example.com/hook#frammento"),
            "https://crm.example.com/hook"
        );
    }

    #[test]
    fn labels_cover_every_status() {
        for (status, label) in [
            ("active", "Attivo"),
            ("disabled", "Spento"),
            ("suspended", "Sospeso"),
        ] {
            assert_eq!(status_label(status), label);
        }
        for status in ["pending", "delivered", "failed", "dropped", "cancelled"] {
            assert_ne!(delivery_status_label(status), "—", "{status}");
        }
        assert_eq!(status_label("altro"), "—");
        assert!(is_retryable("failed") && is_retryable("dropped") && is_retryable("cancelled"));
        assert!(!is_retryable("pending") && !is_retryable("delivered"));
    }

    #[test]
    fn attempt_outcome_uses_our_text() {
        assert_eq!(attempt_outcome(Some(200), None), "HTTP 200");
        assert_eq!(
            attempt_outcome(Some(503), Some("http_status")),
            "Risposta HTTP 503"
        );
        assert_eq!(attempt_outcome(None, Some("timeout")), "Tempo scaduto");
        assert_eq!(attempt_outcome(None, Some("boh")), "Errore");
        assert_eq!(attempt_outcome(None, None), "—");
        for code in [
            "timeout",
            "connect",
            "dns",
            "tls",
            "redirect",
            "http_status",
            "blocked_address",
            "insecure_url",
            "internal",
        ] {
            assert_ne!(attempt_error_label(code), "Errore", "{code}");
        }
        for closure in [
            "webhook_missing",
            "webhook_disabled",
            "webhook_suspended",
            "application_disabled",
            "forbidden",
        ] {
            assert_ne!(closure_label(closure), "Errore", "{closure}");
        }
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

    fn types() -> Vec<String> {
        ["call.started", "call.ended", "extension.state"]
            .iter()
            .map(|name| name.to_string())
            .collect()
    }

    #[test]
    fn events_become_checkboxes_and_back() {
        let types = types();
        let names = |list: &[&str]| list.iter().map(|n| n.to_string()).collect::<Vec<_>>();
        assert_eq!(
            checked_events(&names(&["*"]), &types),
            (true, types.clone())
        );
        assert_eq!(
            checked_events(&names(&["call.*"]), &types),
            (false, names(&["call.started", "call.ended"]))
        );
        assert_eq!(
            checked_events(&names(&["extension.state", "boh"]), &types),
            (false, names(&["extension.state"]))
        );
        // Caselle invariate: la famiglia resta famiglia.
        assert_eq!(
            events_to_send(
                &names(&["call.*"]),
                &types,
                false,
                &names(&["call.ended", "call.started"])
            ),
            names(&["call.*"])
        );
        // Una casella in meno: i tipi esatti, nell'ordine del catalogo.
        assert_eq!(
            events_to_send(&names(&["call.*"]), &types, false, &names(&["call.ended"])),
            names(&["call.ended"])
        );
        assert_eq!(
            events_to_send(&names(&["call.*"]), &types, true, &[]),
            names(&["*"])
        );
        // Da «tutti» a nessuna casella cambiata: da `*` si passa ai tipi.
        assert_eq!(
            events_to_send(&names(&["*"]), &types, false, &names(&["call.started"])),
            names(&["call.started"])
        );
    }

    #[test]
    fn networks_field_round_trips() {
        let rows = vec![
            WebhookNetworkRow {
                network: "192.168.10.0/24".to_string(),
                tenants: Some(vec!["acme".to_string(), "beta".to_string()]),
            },
            WebhookNetworkRow {
                network: "10.0.0.0/8".to_string(),
                tenants: None,
            },
        ];
        let field = networks_field(&rows);
        assert_eq!(field, "192.168.10.0/24=acme,beta;10.0.0.0/8");
        assert_eq!(networks_of(&field).unwrap(), rows);
        assert_eq!(networks_of("").unwrap(), Vec::new());
        let error = networks_of("10.0.0.0/8=").unwrap_err();
        assert_eq!(error.field.as_deref(), Some("networks"));
        assert_eq!(tenants_label(&None), "Tutti");
        assert_eq!(tenants_label(&rows[0].tenants), "acme, beta");
    }

    #[test]
    fn summary_and_groups() {
        assert_eq!(events_summary(0), "Nessun evento");
        assert_eq!(events_summary(1), "1 evento");
        assert_eq!(events_summary(9), "9 eventi");
        assert_eq!(group_of("call.started"), "call");
        assert_eq!(group_of("webhook.ping"), "webhook");
    }
}
