//! Audit delle scritture di configurazione fatte dalla v1 (Fase 4, pezzo 7a,
//! spec §17.2): il handler chiama [`record`] dopo il servizio riuscito, con
//! l'attore della credenziale (`V1Caller::audit_name()`: `user_id` o
//! `applicazione:<id>`). Le scritture del pannello e della TUI non passano
//! da qui (spec §27, Ruling 7).
//!
//! Il soggetto non porta mai un segreto: password SIP, PIN, password del
//! trunk o dell'SMTP, utente dell'SMTP.

use crate::tenant::TenantContext;

/// Azione d'audit di una scrittura di configurazione della v1: una variante
/// per ogni azione della tabella del §17.2 della spec. Il soggetto atteso è
/// scritto su ogni variante.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ConfigAction {
    /// `extension.create`; soggetto: il numero.
    ExtensionCreate,
    /// `extension.update`; soggetto: il numero.
    ExtensionUpdate,
    /// `extension.delete`; soggetto: il numero.
    ExtensionDelete,
    /// `extension.pin_set`; soggetto: il numero (mai il PIN).
    ExtensionPinSet,
    /// `extension.pin_clear`; soggetto: il numero.
    ExtensionPinClear,
    /// `extension.sip_password`; soggetto: il numero (mai la password).
    ExtensionSipPassword,
    /// `extension.follow_me`; soggetto: il numero.
    ExtensionFollowMe,
    /// `extension.follow_me_delete`; soggetto: il numero.
    ExtensionFollowMeDelete,
    /// `extension.follow_me_active`; soggetto: `<numero>: on` o
    /// `<numero>: off`.
    ExtensionFollowMeActive,
    /// `extension.secretary_filter`; soggetto: il numero.
    ExtensionSecretaryFilter,
    /// `extension.secretary_filter_delete`; soggetto: il numero.
    ExtensionSecretaryFilterDelete,
    /// `extension.secretary_filter_active`; soggetto: `<numero>: on` o
    /// `<numero>: off`.
    ExtensionSecretaryFilterActive,
    /// `extension.user_link`: la scrive già
    /// `services::extensions::set_user_link` (come oggi); il handler non la
    /// ripete. Nell'enum per completezza del §17.2.
    ExtensionUserLink,
    /// `extension.user_unlink`: come [`ConfigAction::ExtensionUserLink`].
    ExtensionUserUnlink,
    /// `hot_desk.login`; soggetto: `<postazione> ← <interno>`.
    HotDeskLogin,
    /// `hot_desk.logout`; soggetto: la postazione.
    HotDeskLogout,
    /// `trunk.create`; soggetto: il nome (mai la password).
    TrunkCreate,
    /// `trunk.update`; soggetto: il nome (mai la password).
    TrunkUpdate,
    /// `trunk.delete`; soggetto: il nome.
    TrunkDelete,
    /// `trunk.tariff`; soggetto: il nome.
    TrunkTariff,
    /// `outbound_route.create`; soggetto: il nome.
    OutboundRouteCreate,
    /// `outbound_route.update`; soggetto: il nome.
    OutboundRouteUpdate,
    /// `outbound_route.delete`; soggetto: il nome.
    OutboundRouteDelete,
    /// `outbound_route.rules`; soggetto: il nome.
    OutboundRouteRules,
    /// `outbound_route.rules_order`; soggetto: il nome.
    OutboundRouteRulesOrder,
    /// `outbound_route.fallback`; soggetto: il nome.
    OutboundRouteFallback,
    /// `outbound_route.record`; soggetto: il nome.
    OutboundRouteRecord,
    /// `inbound_route.create`; soggetto: il nome.
    InboundRouteCreate,
    /// `inbound_route.update`; soggetto: il nome.
    InboundRouteUpdate,
    /// `inbound_route.delete`; soggetto: il nome.
    InboundRouteDelete,
    /// `inbound_route.rules`; soggetto: il nome.
    InboundRouteRules,
    /// `inbound_route.rules_order`; soggetto: il nome.
    InboundRouteRulesOrder,
    /// `inbound_route.record`; soggetto: il nome.
    InboundRouteRecord,
    /// `class_of_service.create`; soggetto: il nome.
    ClassOfServiceCreate,
    /// `class_of_service.update`; soggetto: il nome.
    ClassOfServiceUpdate,
    /// `class_of_service.delete`; soggetto: il nome.
    ClassOfServiceDelete,
    /// `schedule.create` (anche le festività italiane); soggetto: il nome.
    ScheduleCreate,
    /// `schedule.update`; soggetto: il nome.
    ScheduleUpdate,
    /// `schedule.delete`; soggetto: il nome.
    ScheduleDelete,
    /// `settings.update`; soggetto: i nomi dei campi cambiati.
    SettingsUpdate,
    /// `settings.smtp`; soggetto: l'host (mai utente né password).
    SettingsSmtp,
    /// `settings.smtp_delete`; soggetto: l'host.
    SettingsSmtpDelete,
    /// `settings.smtp_test`; soggetto: l'host.
    SettingsSmtpTest,
    /// `settings.email_template`; soggetto: `-`.
    SettingsEmailTemplate,
}

impl ConfigAction {
    /// Tutte le varianti, nell'ordine della tabella del §17.2.
    pub const ALL: [ConfigAction; 44] = [
        ConfigAction::ExtensionCreate,
        ConfigAction::ExtensionUpdate,
        ConfigAction::ExtensionDelete,
        ConfigAction::ExtensionPinSet,
        ConfigAction::ExtensionPinClear,
        ConfigAction::ExtensionSipPassword,
        ConfigAction::ExtensionFollowMe,
        ConfigAction::ExtensionFollowMeDelete,
        ConfigAction::ExtensionFollowMeActive,
        ConfigAction::ExtensionSecretaryFilter,
        ConfigAction::ExtensionSecretaryFilterDelete,
        ConfigAction::ExtensionSecretaryFilterActive,
        ConfigAction::ExtensionUserLink,
        ConfigAction::ExtensionUserUnlink,
        ConfigAction::HotDeskLogin,
        ConfigAction::HotDeskLogout,
        ConfigAction::TrunkCreate,
        ConfigAction::TrunkUpdate,
        ConfigAction::TrunkDelete,
        ConfigAction::TrunkTariff,
        ConfigAction::OutboundRouteCreate,
        ConfigAction::OutboundRouteUpdate,
        ConfigAction::OutboundRouteDelete,
        ConfigAction::OutboundRouteRules,
        ConfigAction::OutboundRouteRulesOrder,
        ConfigAction::OutboundRouteFallback,
        ConfigAction::OutboundRouteRecord,
        ConfigAction::InboundRouteCreate,
        ConfigAction::InboundRouteUpdate,
        ConfigAction::InboundRouteDelete,
        ConfigAction::InboundRouteRules,
        ConfigAction::InboundRouteRulesOrder,
        ConfigAction::InboundRouteRecord,
        ConfigAction::ClassOfServiceCreate,
        ConfigAction::ClassOfServiceUpdate,
        ConfigAction::ClassOfServiceDelete,
        ConfigAction::ScheduleCreate,
        ConfigAction::ScheduleUpdate,
        ConfigAction::ScheduleDelete,
        ConfigAction::SettingsUpdate,
        ConfigAction::SettingsSmtp,
        ConfigAction::SettingsSmtpDelete,
        ConfigAction::SettingsSmtpTest,
        ConfigAction::SettingsEmailTemplate,
    ];

    /// Nome dell'azione nel registro.
    pub fn as_str(self) -> &'static str {
        match self {
            ConfigAction::ExtensionCreate => "extension.create",
            ConfigAction::ExtensionUpdate => "extension.update",
            ConfigAction::ExtensionDelete => "extension.delete",
            ConfigAction::ExtensionPinSet => "extension.pin_set",
            ConfigAction::ExtensionPinClear => "extension.pin_clear",
            ConfigAction::ExtensionSipPassword => "extension.sip_password",
            ConfigAction::ExtensionFollowMe => "extension.follow_me",
            ConfigAction::ExtensionFollowMeDelete => "extension.follow_me_delete",
            ConfigAction::ExtensionFollowMeActive => "extension.follow_me_active",
            ConfigAction::ExtensionSecretaryFilter => "extension.secretary_filter",
            ConfigAction::ExtensionSecretaryFilterDelete => "extension.secretary_filter_delete",
            ConfigAction::ExtensionSecretaryFilterActive => "extension.secretary_filter_active",
            ConfigAction::ExtensionUserLink => super::audit::EXTENSION_USER_LINK,
            ConfigAction::ExtensionUserUnlink => super::audit::EXTENSION_USER_UNLINK,
            ConfigAction::HotDeskLogin => "hot_desk.login",
            ConfigAction::HotDeskLogout => "hot_desk.logout",
            ConfigAction::TrunkCreate => "trunk.create",
            ConfigAction::TrunkUpdate => "trunk.update",
            ConfigAction::TrunkDelete => "trunk.delete",
            ConfigAction::TrunkTariff => "trunk.tariff",
            ConfigAction::OutboundRouteCreate => "outbound_route.create",
            ConfigAction::OutboundRouteUpdate => "outbound_route.update",
            ConfigAction::OutboundRouteDelete => "outbound_route.delete",
            ConfigAction::OutboundRouteRules => "outbound_route.rules",
            ConfigAction::OutboundRouteRulesOrder => "outbound_route.rules_order",
            ConfigAction::OutboundRouteFallback => "outbound_route.fallback",
            ConfigAction::OutboundRouteRecord => "outbound_route.record",
            ConfigAction::InboundRouteCreate => "inbound_route.create",
            ConfigAction::InboundRouteUpdate => "inbound_route.update",
            ConfigAction::InboundRouteDelete => "inbound_route.delete",
            ConfigAction::InboundRouteRules => "inbound_route.rules",
            ConfigAction::InboundRouteRulesOrder => "inbound_route.rules_order",
            ConfigAction::InboundRouteRecord => "inbound_route.record",
            ConfigAction::ClassOfServiceCreate => "class_of_service.create",
            ConfigAction::ClassOfServiceUpdate => "class_of_service.update",
            ConfigAction::ClassOfServiceDelete => "class_of_service.delete",
            ConfigAction::ScheduleCreate => "schedule.create",
            ConfigAction::ScheduleUpdate => "schedule.update",
            ConfigAction::ScheduleDelete => "schedule.delete",
            ConfigAction::SettingsUpdate => "settings.update",
            ConfigAction::SettingsSmtp => "settings.smtp",
            ConfigAction::SettingsSmtpDelete => "settings.smtp_delete",
            ConfigAction::SettingsSmtpTest => "settings.smtp_test",
            ConfigAction::SettingsEmailTemplate => "settings.email_template",
        }
    }
}

/// Scrive la voce `action` con `actor` e `subject` nel registro del tenant.
/// Un errore va nel log e non arriva al chiamante: la scrittura di
/// configurazione è già fatta e la risposta non cambia (spec §17.2, come
/// `set_user_link`).
pub async fn record(ctx: &TenantContext, actor: &str, action: ConfigAction, subject: &str) {
    if let Err(error) = super::audit::record(&ctx.db, actor, action.as_str(), subject).await {
        tracing::error!(
            "audit {} non scritto (tenant {}): {error:?}",
            action.as_str(),
            ctx.slug.as_str()
        );
    }
}

#[cfg(test)]
mod tests {
    use super::ConfigAction;
    use std::collections::BTreeSet;

    /// Nomi scritti a mano dalla tabella del §17.2 della spec, non riletti da
    /// `as_str`.
    const EXPECTED: [(ConfigAction, &str); 44] = [
        (ConfigAction::ExtensionCreate, "extension.create"),
        (ConfigAction::ExtensionUpdate, "extension.update"),
        (ConfigAction::ExtensionDelete, "extension.delete"),
        (ConfigAction::ExtensionPinSet, "extension.pin_set"),
        (ConfigAction::ExtensionPinClear, "extension.pin_clear"),
        (ConfigAction::ExtensionSipPassword, "extension.sip_password"),
        (ConfigAction::ExtensionFollowMe, "extension.follow_me"),
        (
            ConfigAction::ExtensionFollowMeDelete,
            "extension.follow_me_delete",
        ),
        (
            ConfigAction::ExtensionFollowMeActive,
            "extension.follow_me_active",
        ),
        (
            ConfigAction::ExtensionSecretaryFilter,
            "extension.secretary_filter",
        ),
        (
            ConfigAction::ExtensionSecretaryFilterDelete,
            "extension.secretary_filter_delete",
        ),
        (
            ConfigAction::ExtensionSecretaryFilterActive,
            "extension.secretary_filter_active",
        ),
        (ConfigAction::ExtensionUserLink, "extension.user_link"),
        (ConfigAction::ExtensionUserUnlink, "extension.user_unlink"),
        (ConfigAction::HotDeskLogin, "hot_desk.login"),
        (ConfigAction::HotDeskLogout, "hot_desk.logout"),
        (ConfigAction::TrunkCreate, "trunk.create"),
        (ConfigAction::TrunkUpdate, "trunk.update"),
        (ConfigAction::TrunkDelete, "trunk.delete"),
        (ConfigAction::TrunkTariff, "trunk.tariff"),
        (ConfigAction::OutboundRouteCreate, "outbound_route.create"),
        (ConfigAction::OutboundRouteUpdate, "outbound_route.update"),
        (ConfigAction::OutboundRouteDelete, "outbound_route.delete"),
        (ConfigAction::OutboundRouteRules, "outbound_route.rules"),
        (
            ConfigAction::OutboundRouteRulesOrder,
            "outbound_route.rules_order",
        ),
        (
            ConfigAction::OutboundRouteFallback,
            "outbound_route.fallback",
        ),
        (ConfigAction::OutboundRouteRecord, "outbound_route.record"),
        (ConfigAction::InboundRouteCreate, "inbound_route.create"),
        (ConfigAction::InboundRouteUpdate, "inbound_route.update"),
        (ConfigAction::InboundRouteDelete, "inbound_route.delete"),
        (ConfigAction::InboundRouteRules, "inbound_route.rules"),
        (
            ConfigAction::InboundRouteRulesOrder,
            "inbound_route.rules_order",
        ),
        (ConfigAction::InboundRouteRecord, "inbound_route.record"),
        (
            ConfigAction::ClassOfServiceCreate,
            "class_of_service.create",
        ),
        (
            ConfigAction::ClassOfServiceUpdate,
            "class_of_service.update",
        ),
        (
            ConfigAction::ClassOfServiceDelete,
            "class_of_service.delete",
        ),
        (ConfigAction::ScheduleCreate, "schedule.create"),
        (ConfigAction::ScheduleUpdate, "schedule.update"),
        (ConfigAction::ScheduleDelete, "schedule.delete"),
        (ConfigAction::SettingsUpdate, "settings.update"),
        (ConfigAction::SettingsSmtp, "settings.smtp"),
        (ConfigAction::SettingsSmtpDelete, "settings.smtp_delete"),
        (ConfigAction::SettingsSmtpTest, "settings.smtp_test"),
        (
            ConfigAction::SettingsEmailTemplate,
            "settings.email_template",
        ),
    ];

    #[test]
    fn action_names() {
        for (action, name) in EXPECTED {
            assert_eq!(action.as_str(), name, "{action:?}");
        }
        // Ogni variante ha la sua riga attesa, e `ALL` le elenca tutte.
        let expected: BTreeSet<ConfigAction> = EXPECTED.iter().map(|(action, _)| *action).collect();
        let all: BTreeSet<ConfigAction> = ConfigAction::ALL.into_iter().collect();
        assert_eq!(
            expected.len(),
            EXPECTED.len(),
            "variante ripetuta in EXPECTED"
        );
        assert_eq!(all, expected);
        // Nessun nome doppio.
        let names: BTreeSet<&str> = ConfigAction::ALL
            .iter()
            .map(|action| action.as_str())
            .collect();
        assert_eq!(names.len(), ConfigAction::ALL.len());
    }
}
