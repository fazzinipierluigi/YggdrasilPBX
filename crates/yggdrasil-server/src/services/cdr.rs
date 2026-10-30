//! Registro chiamate: ricerca con la censura dei dati personali e
//! impostazioni del tenant. Vedi
//! `docs/superpowers/specs/2026-10-30-phase1-cdr-design.md`.
//!
//! La censura sta qui, prima che i record escano dallo strato di servizio:
//! senza `PersonalData: Lettura` (`numbers_visible == false`) nessun numero
//! esterno completo, nessun E.164 e nessun numero di ricerca arriva al
//! chiamante, e la ricerca per numero guarda solo gli interni (niente
//! oracolo). Il nome esterno è censurato se l'impostazione del tenant è
//! accesa e l'utente non vede i numeri.

use super::ServiceError;
use crate::tenant::{AppState, TenantContext};
use yggdrasil_telephony::TelephonyError;
use yggdrasil_telephony::cdr::country::is_known_country;
use yggdrasil_telephony::cdr::number::{MASKED_NAME, display_number, mask_number, normalize};
use yggdrasil_telephony::cdr::record::{CdrRecord, Party, PartyKind, Step};
use yggdrasil_telephony::cdr::store::{self, CdrFilter};
use yggdrasil_telephony::settings::{self, RETENTION_RANGE, TenantSettings};

/// Una pagina di record già censurati, con le impostazioni del tenant
/// usate per censurarli.
#[derive(Debug, Clone, PartialEq)]
pub struct CdrResult {
    pub records: Vec<CdrRecord>,
    pub has_more: bool,
    pub settings: TenantSettings,
}

/// Pagina `page` (da 0) dei record del tenant, dal più recente.
/// `numbers_visible`: l'utente ha `PersonalData: Lettura`. Il Paese
/// predefinito e il permesso di cercare i numeri esterni del filtro sono
/// sostituiti da quelli del tenant e dell'utente.
pub async fn search(
    _state: &AppState,
    tenant: &TenantContext,
    mut filter: CdrFilter,
    page: u32,
    numbers_visible: bool,
) -> Result<CdrResult, ServiceError> {
    let settings = settings::get_settings(&tenant.db)
        .await
        .map_err(ServiceError::internal)?;
    filter.default_country = settings.default_country.clone();
    filter.numbers_allowed = numbers_visible;
    let (records, has_more) = store::search(&tenant.db, &filter, page)
        .await
        .map_err(ServiceError::internal)?;
    let records = records
        .into_iter()
        .map(|record| censor(record, &settings, numbers_visible))
        .collect();
    Ok(CdrResult {
        records,
        has_more,
        settings,
    })
}

/// Il record nella forma che l'utente può vedere: numeri esterni completi
/// (`+cc nsn`) o censurati, nomi esterni censurati se richiesto, campi di
/// ricerca ed E.164 tolti a chi non vede i numeri.
pub fn censor(
    mut record: CdrRecord,
    settings: &TenantSettings,
    numbers_visible: bool,
) -> CdrRecord {
    let country = settings.default_country.as_str();
    let mask_names = settings.mask_external_names && !numbers_visible;
    for party in [&mut record.caller, &mut record.callee] {
        censor_party(party, country, numbers_visible, mask_names);
    }
    let extensions = record.search_extensions.clone();
    for step in &mut record.steps {
        censor_step(step, country, numbers_visible, &extensions);
    }
    if !numbers_visible {
        record.search_numbers.clear();
    }
    record
}

/// Numero esterno nella forma per l'utente.
fn shown_number(raw: &str, country: &str, numbers_visible: bool) -> String {
    let number = normalize(raw, country);
    if numbers_visible {
        display_number(&number)
    } else {
        mask_number(&number)
    }
}

fn censor_party(party: &mut Party, country: &str, numbers_visible: bool, mask_names: bool) {
    if party.kind != PartyKind::External {
        return;
    }
    party.number = shown_number(&party.number, country, numbers_visible);
    if !numbers_visible {
        party.e164 = None;
    }
    if mask_names && party.name.is_some() {
        party.name = Some(MASKED_NAME.to_string());
    }
}

fn censor_step(step: &mut Step, country: &str, numbers_visible: bool, extensions: &[String]) {
    if step.subject_kind == PartyKind::External {
        step.subject = shown_number(&step.subject, country, numbers_visible);
    }
    // Chi trasferisce è un interno; per prudenza un valore che non è fra gli
    // interni della chiamata si tratta come un numero esterno.
    if !numbers_visible
        && let Some(from) = step.from.as_mut()
        && !extensions.iter().any(|extension| extension == from)
    {
        *from = mask_number(&normalize(from, country));
    }
}

/// Impostazioni del tenant (i valori predefiniti se mai salvate).
pub async fn settings_get(
    _state: &AppState,
    tenant: &TenantContext,
) -> Result<TenantSettings, ServiceError> {
    settings::get_settings(&tenant.db)
        .await
        .map_err(ServiceError::internal)
}

/// Valida e salva le impostazioni, poi aggiorna la conservazione dei
/// record. Il Paese si accetta anche minuscolo. Errori di validazione:
/// `Invalid` sul campo `retention_months` o `default_country`.
pub async fn settings_update(
    _state: &AppState,
    tenant: &TenantContext,
    mut new: TenantSettings,
) -> Result<(), ServiceError> {
    if !RETENTION_RANGE.contains(&new.cdr_retention_months) {
        return Err(ServiceError::Invalid {
            field: "retention_months",
            message: format!(
                "conservazione fuori intervallo ({}-{} mesi)",
                RETENTION_RANGE.start(),
                RETENTION_RANGE.end()
            ),
        });
    }
    new.default_country = new.default_country.trim().to_ascii_uppercase();
    if !is_known_country(&new.default_country) {
        return Err(ServiceError::Invalid {
            field: "default_country",
            message: "Paese predefinito sconosciuto".to_string(),
        });
    }
    settings::update_settings(&tenant.db, &new)
        .await
        .map_err(|error| match error {
            TelephonyError::InvalidValue(message) => ServiceError::Invalid {
                field: "retention_months",
                message,
            },
            error => ServiceError::internal(error),
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use mongodb::bson::DateTime;
    use yggdrasil_telephony::cdr::record::{Direction, OutcomeKind};

    fn party(kind: PartyKind, number: &str, name: &str) -> Party {
        Party {
            kind,
            number: number.to_string(),
            name: Some(name.to_string()),
            e164: Some(number.to_string()),
            country: None,
        }
    }

    fn record() -> CdrRecord {
        CdrRecord {
            id: "1.1".to_string(),
            started_at: DateTime::from_millis(0),
            answered_at: None,
            ended_at: DateTime::from_millis(0),
            total_ms: 0,
            talk_ms: 0,
            direction: Direction::Inbound,
            caller: party(PartyKind::External, "+393331234567", "Rossi"),
            callee: party(PartyKind::Extension, "201", "Anna"),
            outcome: OutcomeKind::Answered,
            answered_by: Some("201".to_string()),
            incomplete: false,
            steps: vec![Step {
                offset_ms: 0,
                kind: "transfer".to_string(),
                subject: "+393331234567".to_string(),
                subject_kind: PartyKind::External,
                outcome: None,
                duration_ms: None,
                detail: None,
                from: Some("+393339999888".to_string()),
            }],
            search_numbers: vec!["+393331234567".to_string()],
            search_extensions: vec!["201".to_string()],
        }
    }

    #[test]
    fn without_personal_data_nothing_raw_is_left() {
        let censored = censor(record(), &TenantSettings::default(), false);
        let text = format!("{censored:?}");
        assert!(!text.contains("3331234567"), "{text}");
        assert!(!text.contains("3339999888"), "{text}");
        assert!(!text.contains("Rossi"), "{text}");
        assert_eq!(censored.caller.number, "+39 333 ••• •567");
        assert_eq!(censored.caller.e164, None);
        assert_eq!(censored.callee.number, "201");
        assert_eq!(censored.callee.name.as_deref(), Some("Anna"));
        assert!(censored.search_numbers.is_empty());
    }

    #[test]
    fn with_personal_data_numbers_are_complete() {
        let censored = censor(record(), &TenantSettings::default(), true);
        assert_eq!(censored.caller.number, "+39 3331234567");
        assert_eq!(censored.caller.name.as_deref(), Some("Rossi"));
        assert_eq!(censored.steps[0].subject, "+39 3331234567");
        assert_eq!(censored.steps[0].from.as_deref(), Some("+393339999888"));
    }

    #[test]
    fn the_name_setting_is_independent_from_the_number() {
        let settings = TenantSettings {
            mask_external_names: false,
            ..TenantSettings::default()
        };
        let censored = censor(record(), &settings, false);
        assert_eq!(censored.caller.name.as_deref(), Some("Rossi"));
        assert_eq!(censored.caller.number, "+39 333 ••• •567");
    }
}
