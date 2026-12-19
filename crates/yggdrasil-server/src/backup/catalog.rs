//! Catalogo delle collezioni dei database: quali entrano nel backup e quali no.
//!
//! Gli elenchi coprono le collezioni create dalle migrazioni; quelle create a
//! runtime dai servizi, se non classificate, finiscono nel backup con un avviso.

/// Tipo di database salvato.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DbKind {
    /// Il database di controllo (`yggdrasil_control`).
    Control,
    /// Il database di un tenant.
    Tenant,
}

/// Esito della classificazione di una collezione.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Classification {
    Included,
    Excluded,
    /// Collezione non nota al catalogo: si salva comunque, con un avviso.
    Unknown,
}

/// Collezioni del database di controllo che si salvano.
pub const CONTROL_INCLUDED: &[&str] = &[
    "tenants",
    "platform_admins",
    "platform_config",
    "script_exec_approvals",
    "_schema_migrations",
];

/// Collezioni del database di controllo che non si salvano (sessioni, audit e
/// blocchi: si ricreano da soli; libreria dei firmware: i file sono dei
/// produttori e si ricaricano, spec §7.6).
pub const CONTROL_EXCLUDED: &[&str] = &[
    "platform_sessions",
    "platform_audit",
    "security_bans",
    "firmware",
];

/// Collezioni di un database di tenant che si salvano.
pub const TENANT_INCLUDED: &[&str] = &[
    "extensions",
    "users",
    "roles",
    "permissions",
    "role_assignments",
    "queues",
    "queue_agents",
    "ring_groups",
    "ivrs",
    "inbound_routes",
    "outbound_routes",
    "trunks",
    "schedules",
    "classes_of_service",
    "sounds",
    "tenant_settings",
    "voicemail_boxes",
    "conference_rooms",
    "parking_lots",
    "page_groups",
    "secretary_filters",
    "phones",
    "provisioning",
    "phone_key_templates",
    "phone_file_templates",
    "contacts",
    "personal_contacts",
    "personal_settings",
    // Presenza (copia del non disturbare e stato manuale): stato, dopo un
    // ripristino il riallineamento semina AstDB dalla copia.
    yggdrasil_telephony::presence::PRESENCE_COLLECTION,
    // Applicazioni e token dell'API v1: dei token solo l'hash del segreto.
    yggdrasil_auth::app_token::APPLICATIONS_COLLECTION,
    yggdrasil_auth::app_token::APP_TOKENS_COLLECTION,
    // Token personali degli utenti: solo l'hash del segreto.
    yggdrasil_auth::personal_token::PERSONAL_TOKENS_COLLECTION,
    // Webhook, con i segreti: un ripristino li rimette in funzione con il
    // segreto che il destinatario conosce (come i token col loro hash).
    yggdrasil_auth::webhook::WEBHOOKS_COLLECTION,
    // Portafoglio credenziali: solo il valore cifrato; la chiave sta nel
    // file `vault/master.key` della cartella dati, non in MongoDB.
    yggdrasil_vault::VAULT_SECRETS_COLLECTION,
    // Attuatori (passi e impostazioni): configurazione, non dati di
    // esercizio.
    yggdrasil_telephony::actuator::ACTUATORS_COLLECTION,
    // Instradamenti dinamici (passi, ripiego e impostazioni): configurazione;
    // il ripristino rigenera il dialplan.
    yggdrasil_telephony::dynamic_route::DYNAMIC_ROUTES_COLLECTION,
    "_schema_migrations",
    // Script del tenant (Fase 5, pezzo 4a): codice e permessi; il registro
    // delle corse resta in `flow_runs`, escluso.
    yggdrasil_heimdall::scripts::SCRIPTS_COLLECTION,
];

/// Collezioni di un database di tenant che non si salvano (dati di esercizio:
/// sessioni, audit, CDR, registrazioni, stati transitori).
pub const TENANT_EXCLUDED: &[&str] = &[
    "sessions",
    "audit_log",
    "cdr",
    "recordings",
    "parked_calls",
    "conference_sessions",
    "breakglass_grants",
    "voicemail_notifications",
    "voicemail_written_pins",
    "provisioning_unknown",
    // Registro delle consegne dei webhook: dati di esercizio (scadono in 7
    // giorni), mai da ripristinare.
    yggdrasil_auth::webhook::WEBHOOK_DELIVERIES_COLLECTION,
    // Blocco di esercizio degli amministratori degli utenti: mai da ripristinare.
    crate::services::users::ADMIN_LOCK_COLLECTION,
    // Registro delle esecuzioni degli attuatori: dati di esercizio (scadono
    // in 7 giorni), mai da ripristinare.
    yggdrasil_heimdall::runs::FLOW_RUNS_COLLECTION,
];

/// Documenti di `platform_config` (per `_id`) che non si salvano mai: lo stato
/// di esecuzione della sicurezza si ricostruisce da sé.
pub const PLATFORM_CONFIG_NEVER: &[&str] = &["security_runtime"];

/// Classifica una collezione per il tipo di database.
pub fn classify(kind: DbKind, name: &str) -> Classification {
    let (included, excluded) = match kind {
        DbKind::Control => (CONTROL_INCLUDED, CONTROL_EXCLUDED),
        DbKind::Tenant => (TENANT_INCLUDED, TENANT_EXCLUDED),
    };
    if included.contains(&name) {
        Classification::Included
    } else if excluded.contains(&name) {
        Classification::Excluded
    } else {
        Classification::Unknown
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Applicazioni e token entrano nel backup del tenant (nei token c'è
    /// solo l'hash del segreto).
    #[test]
    fn applications_and_tokens_are_backed_up() {
        for name in [
            yggdrasil_auth::app_token::APPLICATIONS_COLLECTION,
            yggdrasil_auth::app_token::APP_TOKENS_COLLECTION,
            "applications",
            "app_tokens",
        ] {
            assert_eq!(
                classify(DbKind::Tenant, name),
                Classification::Included,
                "{name}"
            );
        }
    }

    /// I token personali entrano nel backup del tenant (c'è solo l'hash del
    /// segreto).
    #[test]
    fn personal_tokens_are_backed_up() {
        for name in [
            yggdrasil_auth::personal_token::PERSONAL_TOKENS_COLLECTION,
            "personal_tokens",
        ] {
            assert_eq!(
                classify(DbKind::Tenant, name),
                Classification::Included,
                "{name}"
            );
        }
    }

    /// I webhook (con i segreti) entrano nel backup del tenant, il registro
    /// delle consegne no.
    #[test]
    fn webhooks_are_backed_up_and_deliveries_are_not() {
        for name in [yggdrasil_auth::webhook::WEBHOOKS_COLLECTION, "webhooks"] {
            assert_eq!(
                classify(DbKind::Tenant, name),
                Classification::Included,
                "{name}"
            );
        }
        for name in [
            yggdrasil_auth::webhook::WEBHOOK_DELIVERIES_COLLECTION,
            "webhook_deliveries",
        ] {
            assert_eq!(
                classify(DbKind::Tenant, name),
                Classification::Excluded,
                "{name}"
            );
        }
    }

    /// I segreti del portafoglio (cifrati) entrano nel backup del tenant.
    #[test]
    fn vault_secrets_are_backed_up() {
        for name in [yggdrasil_vault::VAULT_SECRETS_COLLECTION, "vault_secrets"] {
            assert_eq!(
                classify(DbKind::Tenant, name),
                Classification::Included,
                "{name}"
            );
        }
    }

    /// Gli attuatori entrano nel backup del tenant, il registro delle
    /// esecuzioni no.
    #[test]
    fn actuators_backed_up_flow_runs_excluded() {
        for name in [
            yggdrasil_telephony::actuator::ACTUATORS_COLLECTION,
            "actuators",
        ] {
            assert_eq!(
                classify(DbKind::Tenant, name),
                Classification::Included,
                "{name}"
            );
        }
        for name in [yggdrasil_heimdall::runs::FLOW_RUNS_COLLECTION, "flow_runs"] {
            assert_eq!(
                classify(DbKind::Tenant, name),
                Classification::Excluded,
                "{name}"
            );
        }
    }

    #[test]
    fn admin_lock_is_excluded_from_tenant_backups() {
        assert_eq!(
            classify(
                DbKind::Tenant,
                crate::services::users::ADMIN_LOCK_COLLECTION
            ),
            Classification::Excluded
        );
        assert_eq!(
            classify(DbKind::Tenant, "user_admin_lock"),
            Classification::Excluded
        );
    }

    /// Le approvazioni exec stanno nel database di controllo e si salvano:
    /// dopo un ripristino un'approvazione resta valida (spec §21).
    #[test]
    fn approvals_backed_up() {
        assert_eq!(
            classify(
                DbKind::Control,
                yggdrasil_heimdall::exec_approvals::SCRIPT_EXEC_APPROVALS
            ),
            Classification::Included
        );
        assert_eq!(
            classify(DbKind::Control, "script_exec_approvals"),
            Classification::Included
        );
        assert_eq!(
            classify(DbKind::Tenant, "script_exec_approvals"),
            Classification::Unknown
        );
    }
}
