//! Registro di audit della piattaforma: chi ha fatto un'azione manuale sulla
//! sicurezza o sui backup, da quale IP e su quale oggetto. Stessa forma di `audit_log` dei
//! tenant (`{at, user, action, subject}`) più l'IP del client, nel database
//! di controllo. Il soggetto è la rete, l'IP o il nome del servizio, mai una
//! password né un AccountID SIP; i blocchi automatici non vanno qui, stanno
//! già in `security_bans`.

use super::ServiceError;
use mongodb::Database;
use mongodb::bson::{DateTime, doc};
use serde::{Deserialize, Serialize};
use std::net::IpAddr;

pub use yggdrasil_telephony::security::PLATFORM_AUDIT_COLLECTION;

/// Rete aggiunta all'elenco; il soggetto è la rete.
pub const NETWORK_ADD: &str = "security.network.add";
/// Rete tolta dall'elenco; il soggetto è la rete.
pub const NETWORK_REMOVE: &str = "security.network.remove";
/// Accesso di un servizio cambiato; il soggetto è il nome del servizio.
pub const ACCESS_SET: &str = "security.access.set";
/// Blocco manuale messo; il soggetto è l'IP.
pub const BAN_ADD: &str = "security.ban.add";
/// Blocco tolto a mano; il soggetto è l'IP.
pub const BAN_REMOVE: &str = "security.ban.remove";
/// Regole e durate cambiate; il soggetto è `regole`, senza valori.
pub const SETTINGS_SET: &str = "security.settings.set";
/// Ripristino completo da riga di comando (utente `cli`); il soggetto è il
/// nome del file di backup.
pub const BACKUP_RESTORE_FULL: &str = "backup.restore.full";
/// Backup avviato a mano o dal pianificatore (utente `pianificatore`, senza
/// IP); il soggetto è il nome del file.
pub const BACKUP_RUN: &str = "backup.run";
/// Impostazioni dei backup cambiate (soggetto `impostazioni`) o chiave di
/// recupero segnata come salvata o no (soggetto `chiave_salvata`).
pub const BACKUP_SETTINGS: &str = "backup.settings";
/// Backup scaricato; il soggetto è il nome del file.
pub const BACKUP_DOWNLOAD: &str = "backup.download";
/// Backup cancellato; il soggetto è il nome del file.
pub const BACKUP_DELETE: &str = "backup.delete";
/// Tenant ripristinato a caldo; il soggetto è `<slug> da <nome del file>`.
pub const BACKUP_RESTORE_TENANT: &str = "backup.restore.tenant";
/// Chiave di recupero mostrata nel pannello; il soggetto è `chiave di
/// recupero`, mai la chiave.
pub const BACKUP_KEY_VIEW: &str = "backup.key.view";

/// Impostazioni di piattaforma del provisioning cambiate; il soggetto sono
/// i nomi dei campi cambiati separati da virgola (`public_url, sip_host`),
/// senza valori.
pub const PROVISIONING_SETTINGS_SET: &str = "provisioning.settings.set";

/// TFTP acceso, spento o con la porta cambiata; il soggetto è `acceso,
/// porta <porta>` o `spento`, mai un token né un URL.
pub const TFTP_SETTINGS_SET: &str = "tftp.settings.set";

/// Firmware caricato nella libreria; il soggetto è `<produttore> <versione>
/// <modelli separati da virgola> sha256:<short_id> <byte> byte`.
pub const FIRMWARE_UPLOAD: &str = "firmware.upload";
/// Modelli o nota di un firmware cambiati; il soggetto è `<produttore>
/// <versione>`.
pub const FIRMWARE_UPDATE: &str = "firmware.update";
/// Firmware cancellato dalla libreria; il soggetto è `<produttore>
/// <versione>`.
pub const FIRMWARE_DELETE: &str = "firmware.delete";
/// Versione predefinita di un modello cambiata; il soggetto è
/// `<produttore>/<modello> → <versione>` o `→ nessuno`.
pub const FIRMWARE_DEFAULT: &str = "firmware.default";

/// SIP cifrato acceso; il soggetto è l'impronta corta del certificato.
pub const SIP_TLS_ENABLE: &str = "sip_tls.enable";
/// SIP cifrato spento (con il riavvio di Asterisk); il soggetto è
/// `riavvio di Asterisk`.
pub const SIP_TLS_DISABLE: &str = "sip_tls.disable";
/// «Ricarica ora» del certificato; il soggetto è `<short> installato` o
/// `<short> invariato`.
pub const SIP_TLS_RELOAD: &str = "sip_tls.reload";
/// Certificato nuovo installato; il soggetto è `<short> scade il <data>`,
/// utente `sistema` se il cambio è automatico. I rinnovi falliti non
/// vengono qui: stanno nel log e in `last_error`.
pub const SIP_TLS_CERT_CHANGED: &str = "sip_tls.cert_changed";

/// Reti interne dei webhook sostituite (Fase 4, pezzo 9, spec §13, §16); il
/// soggetto è l'elenco nuovo, ogni rete con i suoi tenant
/// (`10.0.0.0/8 [acme, beta]; 192.168.0.0/16 [tutti]`), o `nessuna`.
pub const WEBHOOKS_NETWORKS_SET: &str = "webhooks.networks.set";

/// Azioni dell'amministratore della piattaforma sugli utenti di un tenant
/// (Fase 4: creazione, ruoli, reimpostazione della password): le costanti del tenant con il prefisso `tenant_`, soggetto
/// `<slug>/<username>` (per i ruoli anche prima e dopo), mai password. La
/// stessa azione va anche nell'audit del tenant con attore
/// `piattaforma:<id>`.
pub const TENANT_USER_CREATE: &str = "tenant_user.create";
pub const TENANT_USER_ROLES: &str = "tenant_user.roles";
pub const TENANT_USER_PASSWORD_RESET: &str = "tenant_user.password_reset";

/// Decisioni della piattaforma sulle richieste `exec` degli script (Fase 5,
/// pezzo 4b, spec §16.3; senza il prefisso `platform.`, come ogni altra
/// azione di questo registro: P2): il soggetto è `<tenant> <script> <nome>`,
/// mai percorsi né argomenti.
pub const SCRIPT_EXEC_APPROVE: &str = "script_exec.approve";
pub const SCRIPT_EXEC_REFUSE: &str = "script_exec.refuse";
pub const SCRIPT_EXEC_REVOKE: &str = "script_exec.revoke";

/// Lista della piattaforma per i database degli script sostituita (Fase 5,
/// pezzo 6, spec dei database §14.2); il soggetto è l'elenco nuovo, ogni
/// voce con le porte e i tenant (`127.0.0.1/32 3306 [acme]; 10.20.0.0/24
/// 5432,1433 [tutti]`), o `nessuna`.
pub const SCRIPT_DB_NETWORKS_SET: &str = "script_db.networks.set";

/// Una voce del registro.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlatformAuditEntry {
    pub at: DateTime,
    /// Id dell'amministratore di piattaforma.
    pub user: String,
    pub action: String,
    pub subject: String,
    /// IP del client; `None` dalla TUI.
    #[serde(default)]
    pub ip: Option<String>,
}

/// Scrive la voce. Se non riesce, chi chiama restituisce l'errore.
pub async fn record(
    control: &Database,
    user: &str,
    action: &str,
    subject: &str,
    ip: Option<IpAddr>,
) -> Result<(), ServiceError> {
    let entry = PlatformAuditEntry {
        at: DateTime::now(),
        user: user.to_string(),
        action: action.to_string(),
        subject: subject.to_string(),
        ip: ip.map(|ip| yggdrasil_telephony::security::canonical_ip(ip).to_string()),
    };
    control
        .collection::<PlatformAuditEntry>(PLATFORM_AUDIT_COLLECTION)
        .insert_one(entry)
        .await
        .map_err(ServiceError::internal)?;
    Ok(())
}

/// Le voci, dalla più vecchia.
pub async fn list(control: &Database) -> Result<Vec<PlatformAuditEntry>, ServiceError> {
    let mut cursor = control
        .collection::<PlatformAuditEntry>(PLATFORM_AUDIT_COLLECTION)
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
    fn script_exec_actions() {
        assert_eq!(SCRIPT_EXEC_APPROVE, "script_exec.approve");
        assert_eq!(SCRIPT_EXEC_REFUSE, "script_exec.refuse");
        assert_eq!(SCRIPT_EXEC_REVOKE, "script_exec.revoke");
    }
}
