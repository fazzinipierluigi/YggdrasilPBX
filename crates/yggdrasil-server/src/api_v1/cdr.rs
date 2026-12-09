//! Storico chiamate nella v1 (spec Fase 4 §11.3): handler sottili sopra
//! `services::cdr`, con la guardia `Cdr: Lettura` di [`super::V1_ROUTES`].
//!
//! Filtri: `number`, `from` e `to` (istanti RFC 3339, `from` compreso, `to`
//! escluso), `direction` e `outcome` (i valori salvati); un valore non
//! valido è 400 `validation` sul campo. La censura è quella del servizio,
//! con i numeri esterni completi solo per chi ha `PersonalData: Lettura`
//! (sessione o applicazione): senza, la ricerca per numero guarda solo gli
//! interni. I campi di ricerca del record non escono mai; il percorso
//! (`steps`) solo nel dettaglio. L'esportazione è un CSV in streaming (al
//! più 100.000 righe) con la voce d'audit `cdr.export` a nome della
//! credenziale ([`super::V1Caller::audit_name`]).

use super::error::ErrorBody;
use super::extract::{V1Query, V1Tenant};
use super::page::{ListQuery, ListResponse};
use crate::api_v1::ApiError;
use crate::services::ServiceError;
use crate::services::cdr as service;
use crate::services::users::Page;
use crate::tenant::AppState;
use axum::Json;
use axum::body::Body;
use axum::extract::{Path, State};
use axum::http::{HeaderValue, header};
use axum::response::{IntoResponse, Response};
use mongodb::bson::DateTime;
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use yggdrasil_acl::{Level, Module};
use yggdrasil_telephony::cdr::record::{CdrRecord, Direction, OutcomeKind, Party, PartyKind, Step};
use yggdrasil_telephony::cdr::store::CdrFilter;

fn rfc3339(date: DateTime) -> String {
    date.try_to_rfc3339_string().unwrap_or_default()
}

/// Una parte della chiamata.
#[derive(Debug, Serialize, ToSchema)]
pub struct PartyView {
    /// `extension`, `external` o `tenant_number`.
    #[schema(value_type = String)]
    pub kind: PartyKind,
    /// Interno, numero del tenant o numero esterno (`+cc nsn`, mascherato
    /// senza `PersonalData: Lettura`).
    pub number: String,
    pub name: Option<String>,
    /// Forma E.164 del numero esterno; `null` senza `PersonalData: Lettura`.
    pub e164: Option<String>,
    /// Paese del numero esterno.
    pub country: Option<String>,
    /// Id del contatto della rubrica riconosciuto, se visibile.
    pub contact: Option<String>,
}

impl From<Party> for PartyView {
    fn from(party: Party) -> Self {
        Self {
            kind: party.kind,
            number: party.number,
            name: party.name,
            e164: party.e164,
            country: party.country,
            contact: party.contact,
        }
    }
}

/// Un passo del percorso della chiamata.
#[derive(Debug, Serialize, ToSchema)]
pub struct StepView {
    /// Millisecondi dall'inizio della chiamata.
    pub offset_ms: i64,
    /// Tipo del passo (`ivr`, `queue_enter`, `ring`, ...).
    pub kind: String,
    pub subject: String,
    /// `extension`, `external` o `tenant_number`.
    #[schema(value_type = String)]
    pub subject_kind: PartyKind,
    pub outcome: Option<String>,
    pub duration_ms: Option<i64>,
    pub detail: Option<String>,
    /// Chi ha trasferito, se il passo è un trasferimento.
    pub from: Option<String>,
    pub name: Option<String>,
}

impl From<Step> for StepView {
    fn from(step: Step) -> Self {
        Self {
            offset_ms: step.offset_ms,
            kind: step.kind,
            subject: step.subject,
            subject_kind: step.subject_kind,
            outcome: step.outcome,
            duration_ms: step.duration_ms,
            detail: step.detail,
            from: step.from,
            name: step.name,
        }
    }
}

/// Una chiamata dello storico, già censurata.
#[derive(Debug, Serialize, ToSchema)]
pub struct CdrView {
    pub id: String,
    /// RFC 3339.
    pub started_at: String,
    /// RFC 3339; `null` se nessuno ha risposto.
    pub answered_at: Option<String>,
    /// RFC 3339.
    pub ended_at: String,
    /// Durata totale in millisecondi.
    pub total_ms: i64,
    /// Durata della conversazione in millisecondi.
    pub talk_ms: i64,
    /// `inbound`, `outbound` o `internal`.
    #[schema(value_type = String)]
    pub direction: Direction,
    pub caller: PartyView,
    pub callee: PartyView,
    /// `answered`, `no_answer`, `busy`, `lost_in_queue`, `failed` o
    /// `interrupted`.
    #[schema(value_type = String)]
    pub outcome: OutcomeKind,
    /// Interno che ha risposto.
    pub answered_by: Option<String>,
    /// Vero se la chiamata non è stata seguita fino in fondo.
    pub incomplete: bool,
}

/// Il record e il suo percorso. I campi di ricerca non escono mai.
fn split(record: CdrRecord) -> (CdrView, Vec<Step>) {
    let view = CdrView {
        id: record.id,
        started_at: rfc3339(record.started_at),
        answered_at: record.answered_at.map(rfc3339),
        ended_at: rfc3339(record.ended_at),
        total_ms: record.total_ms,
        talk_ms: record.talk_ms,
        direction: record.direction,
        caller: record.caller.into(),
        callee: record.callee.into(),
        outcome: record.outcome,
        answered_by: record.answered_by,
        incomplete: record.incomplete,
    };
    (view, record.steps)
}

/// Dettaglio di una chiamata: il record con il percorso.
#[derive(Debug, Serialize, ToSchema)]
pub struct CdrDetail {
    #[serde(flatten)]
    pub record: CdrView,
    pub steps: Vec<StepView>,
}

/// Filtri dello storico; tutti facoltativi.
#[derive(Debug, Clone, Default, Deserialize, IntoParams)]
pub struct CdrFilterQuery {
    /// Numero o interno cercato (parte del numero). Senza `PersonalData:
    /// Lettura` si cercano solo gli interni.
    #[serde(default)]
    pub number: String,
    /// Istante RFC 3339 da cui cercare (compreso).
    #[param(value_type = Option<String>)]
    pub from: Option<jiff::Timestamp>,
    /// Istante RFC 3339 fino a cui cercare (escluso).
    #[param(value_type = Option<String>)]
    pub to: Option<jiff::Timestamp>,
    /// `inbound`, `outbound` o `internal`.
    #[param(value_type = Option<String>)]
    pub direction: Option<Direction>,
    /// `answered`, `no_answer`, `busy`, `lost_in_queue`, `failed` o
    /// `interrupted`.
    #[param(value_type = Option<String>)]
    pub outcome: Option<OutcomeKind>,
}

impl CdrFilterQuery {
    /// Il filtro dell'archivio; il Paese e il permesso sui numeri li mette
    /// il servizio.
    fn filter(&self) -> CdrFilter {
        let at = |at: jiff::Timestamp| DateTime::from_millis(at.as_millisecond());
        let number = self.number.trim();
        CdrFilter {
            number: (!number.is_empty()).then(|| number.to_string()),
            numbers_allowed: false,
            default_country: String::new(),
            from: self.from.map(at),
            to: self.to.map(at),
            direction: self.direction,
            outcome: self.outcome,
        }
    }
}

/// Ricerca a cursore: i filtri più `limit` e `cursor`. I campi di
/// [`CdrFilterQuery`] sono ripetuti e non annidati con `#[serde(flatten)]`:
/// `serde_urlencoded` con `flatten` passa i valori come stringhe e rompe
/// la lettura dei campi non testuali (date, scelte, numeri).
#[derive(Debug, Clone, Default, Deserialize, IntoParams)]
pub struct CdrListQuery {
    /// Voci per pagina: da 1 a 200, predefinito 50.
    pub limit: Option<u32>,
    /// Cursore della pagina precedente.
    pub cursor: Option<String>,
    #[serde(default)]
    pub number: String,
    #[param(value_type = Option<String>)]
    pub from: Option<jiff::Timestamp>,
    #[param(value_type = Option<String>)]
    pub to: Option<jiff::Timestamp>,
    #[param(value_type = Option<String>)]
    pub direction: Option<Direction>,
    #[param(value_type = Option<String>)]
    pub outcome: Option<OutcomeKind>,
}

impl CdrListQuery {
    fn into_parts(self) -> (ListQuery, CdrFilterQuery) {
        (
            ListQuery {
                limit: self.limit,
                cursor: self.cursor,
            },
            CdrFilterQuery {
                number: self.number,
                from: self.from,
                to: self.to,
                direction: self.direction,
                outcome: self.outcome,
            },
        )
    }
}

/// Un cursore che si decodifica ma non è una chiave dello storico è un
/// parametro sbagliato come uno illeggibile: 400 `validation` su `cursor`.
fn cursor_error(error: ServiceError) -> ApiError {
    match error {
        ServiceError::Invalid {
            field: "cursor",
            message,
        } => ApiError::validation("cursor", message),
        other => other.into(),
    }
}

/// `PersonalData: Lettura` del chiamante: numeri esterni completi.
fn numbers_visible(session: &V1Tenant) -> bool {
    session.caller.permits(Module::PersonalData, Level::Lettura)
}

/// Data UTC `AAAA-MM-GG` di un istante, per il nome del file.
fn day(at: Option<jiff::Timestamp>) -> Option<String> {
    at.map(|at| at.strftime("%Y-%m-%d").to_string())
}

/// Nome del file: `registro-chiamate-<tenant>-<da>-<a>.csv` con le date UTC
/// dei due istanti. Una data che il filtro non dà diventa `tutto`; senza
/// nessuna delle due il nome è `registro-chiamate-<tenant>-tutto.csv`.
fn file_name(tenant: &str, query: &CdrFilterQuery) -> String {
    let range = match (day(query.from), day(query.to)) {
        (None, None) => "tutto".to_string(),
        (None, Some(to)) => format!("tutto-{to}"),
        (Some(from), None) => format!("{from}-tutto"),
        (Some(from), Some(to)) => format!("{from}-{to}"),
    };
    format!("registro-chiamate-{tenant}-{range}.csv")
}

/// Storico dal più recente, a cursore.
#[utoipa::path(
    get, path = "/api/v1/cdr", tag = "cdr",
    params(CdrListQuery),
    responses(
        (status = 200, body = ListResponse<CdrView>),
        (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("session" = []), ("bearer" = []))
)]
pub async fn search(
    State(state): State<AppState>,
    session: V1Tenant,
    V1Query(query): V1Query<CdrListQuery>,
) -> Result<Json<ListResponse<CdrView>>, ApiError> {
    let (page, filter) = query.into_parts();
    let page = page.to_page_request()?;
    let found = service::search_page(
        &state,
        &session.ctx,
        filter.filter(),
        page,
        numbers_visible(&session),
    )
    .await
    .map_err(cursor_error)?;
    Ok(Json(ListResponse::from_page(Page {
        items: found
            .items
            .into_iter()
            .map(|record| split(record).0)
            .collect(),
        next_after: found.next_after,
    })))
}

/// Una chiamata con il suo percorso.
#[utoipa::path(
    get, path = "/api/v1/cdr/{id}", tag = "cdr",
    params(("id" = String, Path)),
    responses(
        (status = 200, body = CdrDetail),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("session" = []), ("bearer" = []))
)]
pub async fn get_one(
    State(state): State<AppState>,
    session: V1Tenant,
    Path(id): Path<String>,
) -> Result<Json<CdrDetail>, ApiError> {
    let record = service::get_record(&state, &session.ctx, &id, numbers_visible(&session)).await?;
    let (record, steps) = split(record);
    Ok(Json(CdrDetail {
        record,
        steps: steps.into_iter().map(StepView::from).collect(),
    }))
}

/// CSV in streaming della ricerca (al più 100.000 righe); voce d'audit
/// `cdr.export`.
#[utoipa::path(
    get, path = "/api/v1/cdr/export", tag = "cdr",
    params(CdrFilterQuery),
    responses(
        (status = 200, description = "File CSV", content_type = "text/csv", body = String),
        (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 422, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("session" = []), ("bearer" = []))
)]
pub async fn export(
    State(state): State<AppState>,
    session: V1Tenant,
    V1Query(query): V1Query<CdrFilterQuery>,
) -> Result<Response, ApiError> {
    let stream = service::export(
        &state,
        &session.ctx,
        query.filter(),
        numbers_visible(&session),
        &session.caller.audit_name(),
    )
    .await?;
    let disposition = format!(
        "attachment; filename=\"{}\"",
        file_name(session.ctx.slug.as_str(), &query)
    );
    let disposition = HeaderValue::from_str(&disposition).map_err(ServiceError::internal)?;
    Ok((
        [
            (
                header::CONTENT_TYPE,
                HeaderValue::from_static("text/csv; charset=utf-8"),
            ),
            (header::CONTENT_DISPOSITION, disposition),
        ],
        Body::from_stream(stream),
    )
        .into_response())
}
