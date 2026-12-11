//! Registro chiamate: ricerca con la censura dei dati personali e
//! impostazioni del tenant. Vedi
//! `docs/superpowers/specs/2026-10-30-phase1-cdr-design.md`.
//!
//! La censura sta qui, prima che i record escano dallo strato di servizio:
//! senza `PersonalData: Lettura` (`numbers_visible == false`) nessun numero
//! esterno completo, nessun E.164 e nessun numero di ricerca arriva al
//! chiamante, e la ricerca per numero guarda solo gli interni (niente
//! oracolo). Il nome esterno è censurato se l'impostazione del tenant è
//! accesa e l'utente non vede i numeri, e comunque, per chi non vede i
//! numeri, se porta il numero (7 o più cifre, o le cifre del numero
//! nazionale della parte). Numeri mostrati e censurati partono dall'E.164
//! salvato alla scrittura.

use super::page::{Page, PageRequest, invalid_cursor, join_key, split_key};
use super::{ServiceError, audit};
use crate::tenant::{AppState, TenantContext};
use axum::body::Bytes;
use futures::stream::{self, Stream, StreamExt};
use yggdrasil_telephony::TelephonyError;
use yggdrasil_telephony::cdr::country::is_known_country;
use yggdrasil_telephony::cdr::export::{Masking, csv_header, csv_row};
use yggdrasil_telephony::cdr::number::{
    MASKED_NAME, NormalizedNumber, display_number, mask_number, national_digits, normalize,
};
use yggdrasil_telephony::cdr::record::{CdrRecord, Party, PartyKind, Step};
use yggdrasil_telephony::cdr::store::{self, CdrFilter};
use yggdrasil_telephony::settings::{self, DefaultPathView, RETENTION_RANGE, TenantSettings};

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

/// Chiave del cursore dello storico: `started_at` in millisecondi e `_id`.
fn record_key(record: &CdrRecord) -> String {
    join_key(
        &record.started_at.timestamp_millis().to_string(),
        &record.id,
    )
}

/// La chiave di [`record_key`]; un cursore illeggibile è `Invalid` su
/// `cursor`.
fn parse_record_key(key: &str) -> Result<(mongodb::bson::DateTime, &str), ServiceError> {
    let (millis, id) = split_key(key).ok_or_else(invalid_cursor)?;
    let millis: i64 = millis.parse().map_err(|_| invalid_cursor())?;
    Ok((mongodb::bson::DateTime::from_millis(millis), id))
}

/// Pagina a cursore dei record del tenant, dal più recente (`started_at` e
/// `_id` decrescenti, nessuno `skip`), censurati come in [`search`]: senza
/// `numbers_visible` la ricerca per numero guarda solo gli interni.
pub async fn search_page(
    _state: &AppState,
    tenant: &TenantContext,
    mut filter: CdrFilter,
    page: PageRequest,
    numbers_visible: bool,
) -> Result<Page<CdrRecord>, ServiceError> {
    let after = page.after.as_deref().map(parse_record_key).transpose()?;
    let settings = settings::get_settings(&tenant.db)
        .await
        .map_err(ServiceError::internal)?;
    filter.default_country = settings.default_country.clone();
    filter.numbers_allowed = numbers_visible;
    let (records, more) = store::search_after(&tenant.db, &filter, after, page.limit)
        .await
        .map_err(ServiceError::internal)?;
    // La chiave viene dal record salvato: la censura non tocca né
    // `started_at` né `_id`.
    let next_after = if more {
        records.last().map(record_key)
    } else {
        None
    };
    Ok(Page {
        items: records
            .into_iter()
            .map(|record| censor(record, &settings, numbers_visible))
            .collect(),
        next_after,
    })
}

/// Un record del tenant, censurato come in [`search`]; `NotFound` se manca.
pub async fn get_record(
    _state: &AppState,
    tenant: &TenantContext,
    id: &str,
    numbers_visible: bool,
) -> Result<CdrRecord, ServiceError> {
    let record = store::get(&tenant.db, id)
        .await
        .map_err(ServiceError::internal)?
        .ok_or(ServiceError::NotFound)?;
    let settings = settings::get_settings(&tenant.db)
        .await
        .map_err(ServiceError::internal)?;
    Ok(censor(record, &settings, numbers_visible))
}

/// Righe massime di un'esportazione; oltre, il filtro va ristretto.
pub const EXPORT_MAX_ROWS: u64 = 100_000;

/// Esporta in CSV (flusso di byte) i record che soddisfano `filter`, già
/// censurati come nel pannello (`numbers_visible`: `PersonalData: Lettura`).
/// Prima conta i record: sopra [`EXPORT_MAX_ROWS`] risponde `TooMany` senza
/// generare nulla. Poi scrive la voce di audit (utente `user`, filtri e
/// numero di righe; se non riesce non esce nessun dato) e restituisce il
/// flusso: intestazione, poi una riga per record, letti uno alla volta. Le
/// chiamate arrivate fra il conteggio e il flusso possono mancare, e il
/// flusso si ferma comunque a [`EXPORT_MAX_ROWS`] righe.
pub async fn export(
    _state: &AppState,
    tenant: &TenantContext,
    mut filter: CdrFilter,
    numbers_visible: bool,
    user: &str,
) -> Result<impl Stream<Item = Result<Bytes, std::io::Error>> + Send + use<>, ServiceError> {
    let settings = settings::get_settings(&tenant.db)
        .await
        .map_err(ServiceError::internal)?;
    filter.default_country = settings.default_country.clone();
    filter.numbers_allowed = numbers_visible;
    let rows = store::count(&tenant.db, &filter)
        .await
        .map_err(ServiceError::internal)?;
    if rows > EXPORT_MAX_ROWS {
        return Err(ServiceError::TooMany {
            message: format!(
                "troppe righe da esportare (massimo {EXPORT_MAX_ROWS}): restringere i filtri"
            ),
        });
    }
    audit::record(
        &tenant.db,
        user,
        audit::CDR_EXPORT,
        &export_subject(&filter, rows),
    )
    .await?;
    let cursor = store::cursor(&tenant.db, &filter, EXPORT_MAX_ROWS as u32)
        .await
        .map_err(ServiceError::internal)?;
    let timezone = jiff::tz::TimeZone::get(&settings.timezone).unwrap_or(jiff::tz::TimeZone::UTC);
    let masking = Masking {
        direction_label: yggdrasil_ui::server::direction_label,
        outcome_label: yggdrasil_ui::server::outcome_label,
    };
    Ok(csv_stream(
        cursor,
        settings,
        numbers_visible,
        masking,
        timezone,
    ))
}

/// Flusso CSV da un flusso di record: l'intestazione, poi una riga per
/// record censurato. Se la sorgente dà un errore emette un solo `Err` e si
/// ferma: chi serve il corpo interrompe la connessione e il client non
/// riceve un file troncato che sembra completo.
fn csv_stream<S, E>(
    records: S,
    settings: TenantSettings,
    numbers_visible: bool,
    masking: Masking,
    timezone: jiff::tz::TimeZone,
) -> impl Stream<Item = Result<Bytes, std::io::Error>> + Send
where
    S: Stream<Item = Result<CdrRecord, E>> + Unpin + Send,
    E: std::fmt::Display,
{
    let header = stream::once(std::future::ready(Ok(Bytes::from(csv_header()))));
    let body = stream::unfold(Some(records), move |state: Option<S>| {
        let settings = settings.clone();
        let timezone = timezone.clone();
        async move {
            let mut records = state?;
            match records.next().await {
                Some(Ok(record)) => {
                    let record = censor(record, &settings, numbers_visible);
                    let line = csv_row(&record, &masking, &timezone);
                    Some((Ok(Bytes::from(line)), Some(records)))
                }
                Some(Err(_)) => {
                    // Solo un testo fisso: il messaggio di MongoDB può
                    // contenere il valore di un campo, cioè un numero.
                    tracing::error!("esportazione del registro interrotta: lettura non riuscita");
                    Some((
                        Err(std::io::Error::other("lettura del registro interrotta")),
                        None,
                    ))
                }
                None => None,
            }
        }
    });
    header.chain(body)
}

/// Oggetto della voce di audit: righe e filtri. Del numero cercato dice solo
/// se c'era (`numero=sì`), mai il valore: nessun numero di telefono
/// nell'audit.
fn export_subject(filter: &CdrFilter, rows: u64) -> String {
    let date = |at: Option<mongodb::bson::DateTime>| {
        at.and_then(|at| at.try_to_rfc3339_string().ok())
            .unwrap_or_default()
    };
    format!(
        "righe={rows};numero={};da={};a={};direzione={};esito={}",
        if filter
            .number
            .as_deref()
            .is_some_and(|number| !number.trim().is_empty())
        {
            "sì"
        } else {
            "no"
        },
        date(filter.from),
        date(filter.to),
        filter.direction.map_or("", |value| value.as_storage_str()),
        filter.outcome.map_or("", |value| value.as_storage_str()),
    )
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
pub(crate) fn shown_number(number: &NormalizedNumber, numbers_visible: bool) -> String {
    if numbers_visible {
        display_number(number)
    } else {
        mask_number(number)
    }
}

/// Numero di una parte salvata: l'E.164 e il Paese calcolati alla
/// scrittura; si normalizza con il Paese predefinito di oggi solo se l'E.164
/// manca (record senza forma normalizzata).
fn stored_number(party: &Party, country: &str) -> NormalizedNumber {
    match &party.e164 {
        Some(e164) => NormalizedNumber {
            raw: party.number.clone(),
            e164: Some(e164.clone()),
            country: party.country.clone(),
        },
        None => normalize(&party.number, country),
    }
}

/// Soglia di cifre oltre la quale un nome esterno può essere un numero.
const NAME_DIGITS_AS_NUMBER: usize = 7;

/// Il nome porta il numero: almeno [`NAME_DIGITS_AS_NUMBER`] cifre in
/// tutto, oppure le cifre del numero nazionale della parte (o, senza E.164,
/// quelle del numero grezzo).
fn name_carries_number(name: &str, number: &NormalizedNumber) -> bool {
    let digits: String = name.chars().filter(char::is_ascii_digit).collect();
    if digits.len() >= NAME_DIGITS_AS_NUMBER {
        return true;
    }
    let own = national_digits(number)
        .unwrap_or_else(|| number.raw.chars().filter(char::is_ascii_digit).collect());
    !own.is_empty() && digits.contains(&own)
}

fn censor_party(party: &mut Party, country: &str, numbers_visible: bool, mask_names: bool) {
    if party.kind != PartyKind::External {
        return;
    }
    let number = stored_number(party, country);
    party.number = shown_number(&number, numbers_visible);
    if !numbers_visible {
        party.e164 = None;
    }
    // Anche con la censura del nome spenta, un nome che porta il numero
    // (molti provider lo mettono nel display name) non arriva a chi non
    // vede i numeri.
    let carries_number = !numbers_visible
        && party
            .name
            .as_deref()
            .is_some_and(|name| name_carries_number(name, &number));
    if party.name.is_some() && (mask_names || carries_number) {
        party.name = Some(MASKED_NAME.to_string());
    }
    // Il contatto della rubrica segue il nome (spec §11): si toglie quando
    // il nome è censurato o il numero è nascosto.
    if mask_names || carries_number || !numbers_visible {
        party.contact = None;
    }
}

fn censor_step(step: &mut Step, country: &str, numbers_visible: bool, extensions: &[String]) {
    if step.subject_kind == PartyKind::External {
        step.subject = shown_number(&normalize(&step.subject, country), numbers_visible);
    }
    // Destinazione esterna di un'applicazione o di un orario.
    if matches!(
        step.kind.as_str(),
        "ivr" | "ring_group" | "queue_leave" | "follow_me" | "schedule"
    ) && let Some(detail) = step.detail.as_mut()
        && let Some(number) = detail.strip_prefix("numero ")
    {
        *detail = format!(
            "numero {}",
            shown_number(&normalize(number, country), numbers_visible)
        );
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

/// Cambia solo la vista del percorso predefinita del tenant; le altre
/// impostazioni restano quelle salvate.
pub async fn set_default_path_view(
    state: &AppState,
    tenant: &TenantContext,
    view: DefaultPathView,
) -> Result<(), ServiceError> {
    let current = settings_get(state, tenant).await?;
    settings_update(
        state,
        tenant,
        TenantSettings {
            cdr_default_path_view: view,
            ..current
        },
    )
    .await
}

/// Valida e salva le impostazioni, poi aggiorna la conservazione dei
/// record. Il Paese si accetta anche minuscolo. Errori di validazione:
/// `Invalid` sul campo `retention_months`, `default_country` o `timezone`.
/// Se cambia il fuso orario o la lingua, rigenera la configurazione: gli
/// orari del dialplan si valutano in quel fuso e la lingua è scritta nei
/// context del tenant.
pub async fn settings_update(
    state: &AppState,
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
    new.timezone = settings::canonical_timezone(&new.timezone)
        .map_err(|error| ServiceError::from_validation(error, "timezone", false))?;
    let previous = settings_get(state, tenant).await?;
    settings::update_settings(&tenant.db, &new)
        .await
        .map_err(|error| match error {
            TelephonyError::InvalidValue(message) => ServiceError::Invalid {
                field: "retention_months",
                message,
            },
            error => ServiceError::internal(error),
        })?;
    if new.default_country != previous.default_country {
        // Le chiavi dei numeri della rubrica dipendono dal Paese (spec
        // della rubrica, §7.5): si riscrivono prima di rispondere.
        yggdrasil_telephony::contacts::ContactStore::shared(&tenant.db)
            .rekey(&new.default_country)
            .await
            .map_err(ServiceError::internal)?;
        // Stesso passo per i contatti personali di tutti gli utenti: solo
        // le chiavi, nessun contenuto (spec dei contatti personali, §9.5).
        yggdrasil_telephony::contacts::PersonalRekey::run(&tenant.db, &new.default_country)
            .await
            .map_err(ServiceError::internal)?;
    }
    if new.timezone != previous.timezone || new.language != previous.language {
        super::regenerate_and_reload(state).await?;
    }
    Ok(())
}

/// Campi generali da cambiare in un `PATCH` della v1 (spec 7a §14): assente
/// resta com'è. I campi delle registrazioni non ci sono (li porta 7b).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SettingsPatch {
    pub timezone: Option<String>,
    pub language: Option<settings::SystemLanguage>,
    pub default_country: Option<String>,
    pub cdr_retention_months: Option<u8>,
    pub mask_external_names: Option<bool>,
    pub cdr_default_path_view: Option<DefaultPathView>,
}

impl SettingsPatch {
    /// Nessun campo da cambiare.
    pub fn is_empty(&self) -> bool {
        self.changed_fields().is_empty()
    }

    /// Nomi dei campi presenti, nell'ordine della risorsa.
    pub fn changed_fields(&self) -> Vec<&'static str> {
        [
            ("timezone", self.timezone.is_some()),
            ("language", self.language.is_some()),
            ("default_country", self.default_country.is_some()),
            ("cdr_retention_months", self.cdr_retention_months.is_some()),
            ("mask_external_names", self.mask_external_names.is_some()),
            (
                "cdr_default_path_view",
                self.cdr_default_path_view.is_some(),
            ),
        ]
        .into_iter()
        .filter_map(|(name, present)| present.then_some(name))
        .collect()
    }
}

/// Cambia i campi presenti di `patch` e dà le impostazioni salvate. Tutti i
/// campi si validano con le regole di [`settings_update`] prima della
/// scrittura, in un solo salvataggio: un campo sbagliato non lascia scritti
/// gli altri. Rigenera una volta sola, e solo se cambiano fuso o lingua. La
/// conservazione fuori intervallo è `Invalid` sul campo
/// `cdr_retention_months` (il nome del corpo della v1).
pub async fn settings_patch(
    state: &AppState,
    tenant: &TenantContext,
    patch: SettingsPatch,
) -> Result<TenantSettings, ServiceError> {
    let current = settings_get(state, tenant).await?;
    let next = TenantSettings {
        timezone: patch.timezone.unwrap_or(current.timezone),
        language: patch.language.unwrap_or(current.language),
        default_country: patch.default_country.unwrap_or(current.default_country),
        cdr_retention_months: patch
            .cdr_retention_months
            .unwrap_or(current.cdr_retention_months),
        mask_external_names: patch
            .mask_external_names
            .unwrap_or(current.mask_external_names),
        cdr_default_path_view: patch
            .cdr_default_path_view
            .unwrap_or(current.cdr_default_path_view),
        recording_retention_days: current.recording_retention_days,
        recording_announce_sound: current.recording_announce_sound,
    };
    settings_update(state, tenant, next)
        .await
        .map_err(|error| match error {
            ServiceError::Invalid {
                field: "retention_months",
                message,
            } => ServiceError::Invalid {
                field: "cdr_retention_months",
                message,
            },
            error => error,
        })?;
    settings_get(state, tenant).await
}

/// Cambia solo la lingua dei messaggi di sistema; le altre impostazioni
/// restano quelle salvate. Il cambio rigenera la configurazione (vedi
/// [`settings_update`]).
pub async fn set_language(
    state: &AppState,
    tenant: &TenantContext,
    language: settings::SystemLanguage,
) -> Result<(), ServiceError> {
    let current = settings_get(state, tenant).await?;
    settings_update(
        state,
        tenant,
        TenantSettings {
            language,
            ..current
        },
    )
    .await
}

/// Cambia solo il fuso orario del tenant (nome IANA, anche minuscolo:
/// si salva canonico); le altre impostazioni restano quelle salvate. Un
/// fuso sconosciuto è `Invalid` sul campo `timezone`; il cambio rigenera la
/// configurazione (vedi [`settings_update`]).
pub async fn set_timezone(
    state: &AppState,
    tenant: &TenantContext,
    timezone: &str,
) -> Result<(), ServiceError> {
    let current = settings_get(state, tenant).await?;
    settings_update(
        state,
        tenant,
        TenantSettings {
            timezone: timezone.to_string(),
            ..current
        },
    )
    .await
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
            contact: None,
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
                name: None,
            }],
            search_numbers: vec!["+393331234567".to_string()],
            search_extensions: vec!["201".to_string()],
        }
    }

    fn export_masking() -> Masking {
        Masking {
            direction_label: |value| value.to_string(),
            outcome_label: |value| value.to_string(),
        }
    }

    async fn collect(
        source: Vec<Result<CdrRecord, &'static str>>,
    ) -> Vec<Result<Bytes, std::io::Error>> {
        csv_stream(
            stream::iter(source),
            TenantSettings::default(),
            true,
            export_masking(),
            jiff::tz::TimeZone::UTC,
        )
        .collect()
        .await
    }

    /// Un errore della sorgente a metà flusso arriva come `Err` e il flusso
    /// finisce: niente file troncato che sembra completo.
    #[tokio::test]
    async fn export_stream_emits_an_error_then_ends() {
        let items = collect(vec![Ok(record()), Err("database fallito"), Ok(record())]).await;
        assert_eq!(items.len(), 3);
        assert!(
            items[0]
                .as_ref()
                .is_ok_and(|bytes| bytes.starts_with("\u{feff}".as_bytes()))
        );
        assert!(items[1].is_ok());
        assert!(items[2].is_err());
    }

    #[tokio::test]
    async fn export_stream_without_errors_has_header_and_rows() {
        let items = collect(vec![Ok(record()), Ok(record())]).await;
        assert_eq!(items.len(), 3);
        assert!(items.iter().all(Result::is_ok));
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

    /// Il numero esterno di una destinazione sta in `detail`: va censurato
    /// come quello in `subject`, e solo nei passaggi con una destinazione.
    #[test]
    fn external_destinations_in_detail_are_censored() {
        let mut call = record();
        for kind in ["ivr", "ring_group", "queue_leave", "follow_me", "schedule"] {
            call.steps.push(Step {
                kind: kind.to_string(),
                subject: "menu".to_string(),
                subject_kind: PartyKind::TenantNumber,
                detail: Some("numero 3331234567".to_string()),
                from: None,
                ..call.steps[0].clone()
            });
        }
        call.steps.push(Step {
            kind: "trunk_try".to_string(),
            subject: "a".to_string(),
            subject_kind: PartyKind::TenantNumber,
            detail: Some("numero 1".to_string()),
            from: None,
            ..call.steps[0].clone()
        });
        let shown = censor(call.clone(), &TenantSettings::default(), true);
        assert_eq!(
            shown.steps[1].detail.as_deref(),
            Some("numero +39 3331234567")
        );
        let hidden = censor(call, &TenantSettings::default(), false);
        for step in &hidden.steps[1..6] {
            assert_eq!(
                step.detail.as_deref(),
                Some("numero +39 333 ••• •567"),
                "{}",
                step.kind
            );
        }
        assert_eq!(hidden.steps[6].detail.as_deref(), Some("numero 1"));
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

    /// Fix I3 (review finale): con la censura del nome spenta, un nome che
    /// contiene il numero (molti provider lo mettono nel display name) resta
    /// censurato per chi non vede i numeri.
    #[test]
    fn a_name_that_carries_the_number_is_masked_even_with_the_setting_off() {
        let settings = TenantSettings {
            mask_external_names: false,
            ..TenantSettings::default()
        };
        for name in [
            "+39 333 123 4567",
            "3331234567",
            "Rossi 333-1234567",
            "Tel 1234567",
        ] {
            let mut input = record();
            input.caller.name = Some(name.to_string());
            let censored = censor(input, &settings, false);
            assert_eq!(censored.caller.name.as_deref(), Some(MASKED_NAME), "{name}");
        }
        // Sei cifre nazionali: sotto la soglia delle 7, ma sono il numero.
        let mut input = record();
        input.caller = Party {
            kind: PartyKind::External,
            number: "+299123456".to_string(),
            name: Some("299123456".to_string()),
            e164: Some("+299123456".to_string()),
            country: Some("GL".to_string()),
            contact: None,
        };
        let censored = censor(input, &settings, false);
        assert_eq!(censored.caller.name.as_deref(), Some(MASKED_NAME));
        // Un nome con poche cifre resta visibile.
        let mut input = record();
        input.caller.name = Some("Studio 12".to_string());
        let censored = censor(input, &settings, false);
        assert_eq!(censored.caller.name.as_deref(), Some("Studio 12"));
        // Chi vede i numeri vede anche il nome.
        let mut input = record();
        input.caller.name = Some("3331234567".to_string());
        let censored = censor(input, &settings, true);
        assert_eq!(censored.caller.name.as_deref(), Some("3331234567"));
    }

    /// Minor della review finale: la forma mostrata usa l'E.164 e il Paese
    /// salvati, non una nuova normalizzazione con il Paese predefinito di
    /// oggi.
    #[test]
    fn the_stored_e164_wins_over_the_current_default_country() {
        let mut input = record();
        // Salvato quando il Paese predefinito era IT.
        input.caller = Party {
            kind: PartyKind::External,
            number: "0612345678".to_string(),
            name: None,
            e164: Some("+390612345678".to_string()),
            country: Some("IT".to_string()),
            contact: None,
        };
        let settings = TenantSettings {
            default_country: "FR".to_string(),
            ..TenantSettings::default()
        };
        let shown = censor(input.clone(), &settings, true);
        assert_eq!(shown.caller.number, "+39 0612345678");
        let masked = censor(input, &settings, false);
        assert_eq!(masked.caller.number, "+39 061 ••• •678");
        assert_eq!(masked.caller.country.as_deref(), Some("IT"));
    }
}
