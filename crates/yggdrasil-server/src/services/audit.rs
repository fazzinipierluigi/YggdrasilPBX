//! Registro di audit del tenant: chi ha fatto un'azione su dati personali e
//! su quale oggetto (per ora l'ascolto e il download dei messaggi vocali,
//! spec `2026-11-25-phase2-voicemail-conferences-design.md`, §6). Una voce
//! porta l'utente, l'azione e l'oggetto (il numero della casella), mai il
//! contenuto: niente chiamante né numeri esterni.

use super::ServiceError;
use mongodb::Database;
use mongodb::bson::{DateTime, doc};
use serde::{Deserialize, Serialize};

/// Collezione del database del tenant.
pub const AUDIT_COLLECTION: &str = "audit_log";

/// Ascolto di un messaggio vocale; l'oggetto è la casella.
pub const VOICEMAIL_LISTEN: &str = "voicemail.listen";
/// Download di un messaggio vocale; l'oggetto è la casella.
pub const VOICEMAIL_DOWNLOAD: &str = "voicemail.download";

/// Esportazione CSV del registro chiamate; l'oggetto riporta le righe e i
/// filtri.
pub const CDR_EXPORT: &str = "cdr.export";

/// Ascolto di una registrazione di chiamata; l'oggetto è l'id della
/// registrazione.
pub const RECORDING_LISTEN: &str = "recording.listen";
/// Download di una registrazione di chiamata; l'oggetto è l'id.
pub const RECORDING_DOWNLOAD: &str = "recording.download";
/// Cancellazione manuale di una registrazione; l'oggetto è l'id.
pub const RECORDING_DELETE: &str = "recording.delete";

/// Telefono aggiunto all'inventario; l'oggetto è il MAC (`80:5e:c0:aa:16:01`).
pub const PHONE_CREATE: &str = "phone.create";
/// Telefono modificato; l'oggetto è il MAC.
pub const PHONE_UPDATE: &str = "phone.update";
/// Telefono tolto dall'inventario; l'oggetto è il MAC.
pub const PHONE_DELETE: &str = "phone.delete";
/// Impostazioni del provisioning del tenant salvate; l'oggetto è
/// `impostazioni`, senza valori.
pub const PROVISIONING_SETTINGS: &str = "provisioning.settings";
/// Token del provisioning ruotato; l'oggetto è `grazia 7 giorni` o
/// `immediata`, mai il token.
pub const PROVISIONING_TOKEN_ROTATE: &str = "provisioning.token.rotate";
/// Impostazioni della directory per i telefoni salvate (pezzo 8); l'oggetto
/// è `attiva` o `spenta` e i nomi dei campi cambiati, mai valori personali.
pub const PROVISIONING_DIRECTORY_SET: &str = "provisioning.directory.set";
/// Telefono sconosciuto tolto dall'elenco; l'oggetto è il MAC.
pub const PROVISIONING_UNKNOWN_DELETE: &str = "provisioning.unknown.delete";
/// Tasti del telefono salvati; l'oggetto è il MAC più `modello` (torna al
/// modello del tenant) o `propri`.
pub const PHONE_KEYS: &str = "phone.keys";
/// Modello dei tasti del tenant salvato; l'oggetto è `<produttore>/<modello>`.
pub const PHONE_TEMPLATE_SET: &str = "phone_template.set";
/// Modello dei tasti del tenant cancellato; l'oggetto è `<produttore>/<modello>`.
pub const PHONE_TEMPLATE_DELETE: &str = "phone_template.delete";
/// File personalizzato salvato; l'oggetto è `<produttore>/<modello> <modo>`
/// (`yealink/T54W extra`), mai la sorgente.
pub const PHONE_FILE_SET: &str = "phone_file.set";
/// File personalizzato cancellato; l'oggetto è `<produttore>/<modello>`.
pub const PHONE_FILE_DELETE: &str = "phone_file.delete";
/// Scelta del firmware di un modello; l'oggetto è `<produttore>/<modello> →
/// <versione>`, `→ piattaforma` o `→ nessuno`.
pub const FIRMWARE_CHOICE: &str = "firmware.choice";

/// Rubrica (oggetti senza dati personali: id o conteggi).
pub const CONTACT_CREATE: &str = "contact.create";
pub const CONTACT_UPDATE: &str = "contact.update";
pub const CONTACT_DELETE: &str = "contact.delete";
pub const CONTACTS_DELETE: &str = "contacts.delete";
pub const CONTACTS_IMPORT: &str = "contacts.import";
pub const CONTACTS_EXPORT: &str = "contacts.export";
pub const CONTACTS_SETTINGS: &str = "contacts.settings";

/// Legame utente-interno (oggetto: `<interno> → <id utente>` o l'interno).
pub const EXTENSION_USER_LINK: &str = "extension.user_link";
pub const EXTENSION_USER_UNLINK: &str = "extension.user_unlink";

/// Contatti personali (oggetti senza dati personali: id o conteggi).
pub const PERSONAL_CONTACT_CREATE: &str = "personal_contact.create";
pub const PERSONAL_CONTACT_UPDATE: &str = "personal_contact.update";
pub const PERSONAL_CONTACT_DELETE: &str = "personal_contact.delete";
pub const PERSONAL_CONTACTS_DELETE: &str = "personal_contacts.delete";
pub const PERSONAL_CONTACTS_DELETE_ALL: &str = "personal_contacts.delete_all";
pub const PERSONAL_CONTACTS_IMPORT: &str = "personal_contacts.import";
pub const PERSONAL_CONTACTS_EXPORT: &str = "personal_contacts.export";
/// Scelte personali salvate; l'oggetto è il nome del chiamante (`true` o
/// `false`) e `phone_directory: sì|no` quando la richiesta la porta.
pub const PERSONAL_SETTINGS_UPDATE: &str = "personal_settings.update";
/// Pulizia di sistema (attore [`SYSTEM_ACTOR`]): id dell'utente e numero
/// di contatti cancellati.
pub const PERSONAL_CONTACTS_PURGE: &str = "personal_contacts.purge";
/// Attore delle voci scritte dal sistema.
pub const SYSTEM_ACTOR: &str = "sistema";

/// Utenti del tenant (Fase 4): l'oggetto è lo `username`, per
/// [`USER_ROLES`] anche i ruoli di prima e di dopo; mai password né hash.
pub const USER_CREATE: &str = "user.create";
pub const USER_UPDATE: &str = "user.update";
pub const USER_DISABLE: &str = "user.disable";
pub const USER_ENABLE: &str = "user.enable";
pub const USER_DELETE: &str = "user.delete";
pub const USER_ROLES: &str = "user.roles";
pub const USER_PASSWORD_RESET: &str = "user.password_reset";
/// Cambio della propria password; l'attore è l'utente stesso.
pub const USER_PASSWORD_CHANGE: &str = "user.password_change";
/// Ruoli del tenant (Fase 4): l'oggetto è lo slug, per [`ROLE_UPDATE`]
/// anche livelli e priorità di prima e di dopo.
pub const ROLE_CREATE: &str = "role.create";
pub const ROLE_UPDATE: &str = "role.update";
pub const ROLE_DELETE: &str = "role.delete";

/// Applicazioni del tenant (Fase 4, pezzo 2): l'oggetto è il nome
/// dell'applicazione, per [`APPLICATION_UPDATE`] anche i livelli di prima e
/// di dopo quando cambiano; per i token `<nome>: <id del token>` con
/// l'etichetta. Mai il valore del token, il segreto né l'hash.
pub const APPLICATION_CREATE: &str = "application.create";
pub const APPLICATION_UPDATE: &str = "application.update";
pub const APPLICATION_DISABLE: &str = "application.disable";
pub const APPLICATION_ENABLE: &str = "application.enable";
pub const APPLICATION_DELETE: &str = "application.delete";
pub const APPLICATION_TOKEN_CREATE: &str = "application.token_create";
pub const APPLICATION_TOKEN_REVOKE: &str = "application.token_revoke";

/// Portafoglio credenziali (Fase 5, pezzo 1, spec §12): il soggetto è
/// `<nome> (<tipo>)` alla creazione e il solo nome altrove; per
/// [`VAULT_SECRET_UPDATE`] anche i nomi dei campi cambiati. Mai il valore,
/// né il suo indizio.
pub const VAULT_SECRET_CREATE: &str = "vault.secret.create";
pub const VAULT_SECRET_UPDATE: &str = "vault.secret.update";
pub const VAULT_SECRET_VALUE: &str = "vault.secret.value";
pub const VAULT_SECRET_DELETE: &str = "vault.secret.delete";

/// Attuatori (Fase 5, pezzo 2, spec §21): il soggetto è `<numero> <nome>`;
/// per [`ACTUATOR_UPDATE`] anche i campi cambiati, con `steps` scritto come
/// «passi». Mai i passi, gli URL o i valori delle variabili.
pub const ACTUATOR_CREATE: &str = "actuator.create";
pub const ACTUATOR_UPDATE: &str = "actuator.update";
pub const ACTUATOR_DELETE: &str = "actuator.delete";

/// Instradamenti dinamici (Fase 5, pezzo 3, spec §16): il soggetto è
/// `<nome>`; per [`DYNAMIC_ROUTE_UPDATE`] anche i campi cambiati, con
/// `steps` scritto come «passi». Mai i passi, gli URL o i valori delle
/// variabili.
pub const DYNAMIC_ROUTE_CREATE: &str = "dynamic_route.create";
pub const DYNAMIC_ROUTE_UPDATE: &str = "dynamic_route.update";
pub const DYNAMIC_ROUTE_DELETE: &str = "dynamic_route.delete";

/// Script (Fase 5, pezzo 4a, spec degli script §27): il soggetto è
/// `<nome>`; per [`SCRIPT_UPDATE`] anche i campi cambiati, con `code` scritto
/// come «codice, revisione N». Mai il codice, i valori né gli URL.
pub const SCRIPT_CREATE: &str = "script.create";
pub const SCRIPT_UPDATE: &str = "script.update";
pub const SCRIPT_DELETE: &str = "script.delete";
/// Richiesta `exec` creata o riportata a `pending` (pezzo 4b, §16.1): il
/// soggetto è `<script> <nome>`, mai percorsi, argomenti né motivo.
pub const SCRIPT_EXEC_REQUEST: &str = "script.exec_request";

/// Webhook delle applicazioni (Fase 4, pezzo 9, spec §16): il soggetto è
/// `<nome app>: <id webhook> (<origine dell'URL>)`; per [`WEBHOOK_UPDATE`]
/// anche i campi cambiati. Mai l'URL intero, il segreto né il corpo di una
/// consegna. [`WEBHOOK_SUSPEND`] lo scrive il motore (attore `sistema`).
pub const WEBHOOK_CREATE: &str = "webhook.create";
pub const WEBHOOK_UPDATE: &str = "webhook.update";
pub const WEBHOOK_ENABLE: &str = "webhook.enable";
pub const WEBHOOK_DISABLE: &str = "webhook.disable";
pub const WEBHOOK_DELETE: &str = "webhook.delete";
pub const WEBHOOK_SECRET_ROTATE: &str = "webhook.secret_rotate";
pub const WEBHOOK_PING: &str = "webhook.ping";
pub const WEBHOOK_DELIVERY_RETRY: &str = "webhook.delivery_retry";
pub const WEBHOOK_SUSPEND: &str = "webhook.suspend";

/// Token personali (Fase 4, pezzo 10, spec §15): il soggetto è
/// `<username>: <id del token> (<etichetta>)`; per [`PERSONAL_TOKEN_REVOKE_ALL`]
/// `<username>: <n> token`. Mai il valore del token, il segreto né l'hash.
pub const PERSONAL_TOKEN_CREATE: &str = "personal_token.create";
pub const PERSONAL_TOKEN_REVOKE: &str = "personal_token.revoke";
pub const PERSONAL_TOKEN_REVOKE_ALL: &str = "personal_token.revoke_all";

/// Comandi sulle chiamate (Fase 4, pezzo 5, spec §9.6): l'oggetto è
/// `<id della chiamata> interno <interno>` (`-` senza interno), per
/// [`CALLS_TRANSFER`] anche `modo blind|attended`. Mai il numero di
/// destinazione.
pub const CALLS_CLICK_TO_CALL: &str = "calls.click_to_call";
pub const CALLS_HANGUP: &str = "calls.hangup";
pub const CALLS_HOLD: &str = "calls.hold";
pub const CALLS_RESUME: &str = "calls.resume";
pub const CALLS_TRANSFER: &str = "calls.transfer";
pub const CALLS_TRANSFER_COMPLETE: &str = "calls.transfer_complete";
pub const CALLS_TRANSFER_CANCEL: &str = "calls.transfer_cancel";

/// Presenza (Fase 4, pezzo 6, spec §9.6): solo i cambi veri chiesti da v1,
/// pannello e TUI, mai dal telefono. L'oggetto è `extension <interno> dnd
/// true|false` o `extension <interno> status <stato>`.
pub const PRESENCE_DND: &str = "presence.dnd";
pub const PRESENCE_STATUS: &str = "presence.status";

/// Telefono nel browser (Fase 4, pezzo 12a, spec §19): apertura riuscita del
/// proxy SIP, oggetto `extension <interno> ip <ip> replaced true|false`.
/// Mai la password del dispositivo né i messaggi SIP.
pub const WEBRTC_CONNECT: &str = "webrtc.connect";
/// Telefono nel browser: violazione delle regole del proxy, oggetto
/// `extension <interno> ip <ip> reason <motivo>` (`method`, `identity`,
/// `target`, `auth`, `rate`, `malformed`).
pub const WEBRTC_REFUSED: &str = "webrtc.refused";

/// Nome d'attore di una richiesta fatta con un token: `applicazione:<id>`.
pub fn application_actor(app_id: &str) -> String {
    format!("applicazione:{app_id}")
}

/// Nome d'attore di una richiesta fatta con un token personale:
/// `personale:<user_id>:<token_id>`.
pub fn personal_token_actor(user_id: &str, token_id: &str) -> String {
    format!("personale:{user_id}:{token_id}")
}

/// Una voce del registro.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuditEntry {
    pub at: DateTime,
    /// Chi agisce: l'id dell'utente della sessione oppure, per una
    /// richiesta con il token di un'applicazione,
    /// `applicazione:<id dell'applicazione>` ([`application_actor`]).
    pub user: String,
    pub action: String,
    pub subject: String,
}

/// Scrive la voce. Se non riesce l'azione non va fatta: chi chiama
/// restituisce l'errore invece del dato.
pub async fn record(
    db: &Database,
    user: &str,
    action: &str,
    subject: &str,
) -> Result<(), ServiceError> {
    let entry = AuditEntry {
        at: DateTime::now(),
        user: user.to_string(),
        action: action.to_string(),
        subject: subject.to_string(),
    };
    db.collection::<AuditEntry>(AUDIT_COLLECTION)
        .insert_one(entry)
        .await
        .map_err(ServiceError::internal)?;
    Ok(())
}

/// Voce d'audit del tenant dopo una modifica già applicata: un errore è
/// solo un avviso nel log.
pub(crate) async fn record_or_warn(
    tenant: &crate::tenant::TenantContext,
    user: &str,
    action: &str,
    subject: &str,
) {
    if let Err(error) = record(&tenant.db, user, action, subject).await {
        tracing::warn!("audit del tenant non scritto ({action}, utente {user}): {error:?}");
    }
}

/// Le voci, dalla più vecchia.
pub async fn list(db: &Database) -> Result<Vec<AuditEntry>, ServiceError> {
    let mut cursor = db
        .collection::<AuditEntry>(AUDIT_COLLECTION)
        .find(doc! {})
        .sort(doc! { "at": 1, "_id": 1 })
        .await
        .map_err(ServiceError::internal)?;
    let mut entries = Vec::new();
    while cursor.advance().await.map_err(ServiceError::internal)? {
        entries.push(
            cursor
                .deserialize_current()
                .map_err(ServiceError::internal)?,
        );
    }
    Ok(entries)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn personal_token_actor_shape() {
        assert_eq!(
            personal_token_actor("u-1", "0123456789abcdef"),
            "personale:u-1:0123456789abcdef"
        );
        assert_eq!(application_actor("app-1"), "applicazione:app-1");
        assert_eq!(PERSONAL_TOKEN_CREATE, "personal_token.create");
        assert_eq!(PERSONAL_TOKEN_REVOKE, "personal_token.revoke");
        assert_eq!(PERSONAL_TOKEN_REVOKE_ALL, "personal_token.revoke_all");
    }

    #[test]
    fn audit_actions_scripts() {
        assert_eq!(SCRIPT_CREATE, "script.create");
        assert_eq!(SCRIPT_UPDATE, "script.update");
        assert_eq!(SCRIPT_DELETE, "script.delete");
        assert_eq!(SCRIPT_EXEC_REQUEST, "script.exec_request");
    }

    #[test]
    fn audit_actions_webrtc() {
        assert_eq!(WEBRTC_CONNECT, "webrtc.connect");
        assert_eq!(WEBRTC_REFUSED, "webrtc.refused");
    }
}
