//! Server function delle pagine degli orari (`/{t}/admin/schedules`).
//!
//! Come per le altre pagine di gestione, il tenant è un argomento e il
//! backend (`yggdrasil_server::ui_schedules`) controlla il permesso su quel
//! tenant prima di leggere qualunque dato: gli orari si vedono con
//! `Routes: Elenco` e si gestiscono con `Routes: Scrittura` (spec, decisione
//! 6).
//!
//! I tipi delle regole ricalcano `yggdrasil_telephony::schedule` (che non si
//! compila per il browser) con gli stessi nomi dei campi e la stessa forma
//! JSON: le regole viaggiano verso il server come JSON nel campo `rules` dei
//! moduli e il server le legge direttamente nei tipi del dominio.

use super::manage::ManageError;
use leptos::prelude::*;
use serde::{Deserialize, Serialize};

/// Giorno della settimana, con le abbreviazioni salvate dal dominio (quelle
/// di `GotoIfTime`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Day {
    Mon,
    Tue,
    Wed,
    Thu,
    Fri,
    Sat,
    Sun,
}

impl Day {
    /// Da lunedì a domenica.
    pub const ALL: [Day; 7] = [
        Day::Mon,
        Day::Tue,
        Day::Wed,
        Day::Thu,
        Day::Fri,
        Day::Sat,
        Day::Sun,
    ];
}

/// Fascia oraria `HH:MM`–`HH:MM`, semiaperta; con l'inizio dopo la fine
/// passa la mezzanotte.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Hash)]
pub struct TimeRange {
    pub start: String,
    pub end: String,
}

/// Giorno della settimana; con `ordinal` solo quello n-esimo del mese
/// (negativo dalla fine).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Hash)]
pub struct WeekdaySpec {
    #[serde(default)]
    pub ordinal: Option<i8>,
    pub day: Day,
}

/// Data con o senza anno (senza: ogni anno).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Hash)]
pub struct DateSpec {
    #[serde(default)]
    pub year: Option<i16>,
    pub month: u8,
    pub day: u8,
}

/// Intervallo di date con estremi compresi.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Hash)]
pub struct DateRange {
    pub from: DateSpec,
    pub to: DateSpec,
}

/// Una regola dell'orario: campi facoltativi in AND, valori di uno stesso
/// campo in OR (vedi `yggdrasil_telephony::schedule::ScheduleRule`). I nomi
/// dei campi sono quelli di [`SCHEDULE_RULE_FIELDS`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, Hash)]
#[serde(default)]
pub struct ScheduleRule {
    pub exclude: bool,
    pub times: Vec<TimeRange>,
    pub weekdays: Vec<WeekdaySpec>,
    pub monthdays: Vec<i8>,
    pub months: Vec<u8>,
    pub date_range: Option<DateRange>,
    pub dates: Vec<DateSpec>,
    pub easter_offsets: Vec<i16>,
    pub schedule_ref: Option<String>,
}

/// Nomi dei campi di una regola, come li salvano MongoDB e li scambiano
/// REST, pannello e TUI. L'editor del pannello usa gli stessi nomi.
pub const SCHEDULE_RULE_FIELDS: [&str; 9] = [
    "exclude",
    "times",
    "weekdays",
    "monthdays",
    "months",
    "date_range",
    "dates",
    "easter_offsets",
    "schedule_ref",
];

/// Riga dell'elenco degli orari.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Hash)]
pub struct ScheduleRow {
    pub name: String,
    pub description: Option<String>,
    pub rules: Vec<ScheduleRule>,
}

/// Dettaglio di un orario (risposta di [`schedule_get`]): i dati e chi lo
/// usa (rotte e altri orari, in ordine alfabetico; si vedono con lo stesso
/// permesso dell'orario).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScheduleDetail {
    pub name: String,
    pub description: Option<String>,
    pub rules: Vec<ScheduleRule>,
    pub used_by: Vec<String>,
}

/// Un giorno dell'anteprima: la data (`AAAA-MM-GG`), il giorno della
/// settimana e le fasce in cui l'orario corrisponde (vuote: mai). Una fascia
/// che arriva a mezzanotte finisce a `24:00`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PreviewDay {
    pub date: String,
    pub weekday: Day,
    pub ranges: Vec<TimeRange>,
}

/// Giorni dell'anteprima nella pagina di un orario.
pub const PREVIEW_DAYS: u16 = 14;

/// Nome proposto per l'orario delle festività italiane.
pub const HOLIDAYS_NAME: &str = "festivita";

/// Elenco degli orari del tenant. Accesso dichiarato: `Routes: Elenco`.
#[server(prefix = "/api", endpoint = "schedules_list")]
pub async fn schedules_list(tenant: String) -> Result<Vec<ScheduleRow>, ManageError> {
    (super::manage::manage_backend()?.schedules_list)(tenant).await
}

/// Dettaglio di un orario; `None` se non esiste. Accesso dichiarato:
/// `Routes: Elenco`.
#[server(prefix = "/api", endpoint = "schedule_get")]
pub async fn schedule_get(
    tenant: String,
    name: String,
) -> Result<Option<ScheduleDetail>, ManageError> {
    (super::manage::manage_backend()?.schedule_get)(tenant, name).await
}

/// Anteprima dei prossimi [`PREVIEW_DAYS`] giorni, da oggi nel fuso del
/// tenant. Accesso dichiarato: `Routes: Elenco`.
#[server(prefix = "/api", endpoint = "schedule_preview")]
pub async fn schedule_preview(
    tenant: String,
    name: String,
) -> Result<Vec<PreviewDay>, ManageError> {
    (super::manage::manage_backend()?.schedule_preview)(tenant, name).await
}

/// Dati del modulo di un orario: `rules` è il JSON delle regole
/// (`Vec<ScheduleRule>`); descrizione vuota: nessuna.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScheduleInput {
    pub name: String,
    pub description: String,
    pub rules: String,
}

/// Crea l'orario e porta alla sua pagina. Accesso dichiarato:
/// `Routes: Scrittura`.
#[server(prefix = "/api", endpoint = "schedule_create")]
pub async fn schedule_create(
    tenant: String,
    name: String,
    description: String,
    rules: String,
) -> Result<(), ManageError> {
    (super::manage::manage_backend()?.schedule_create)(
        tenant,
        ScheduleInput {
            name,
            description,
            rules,
        },
    )
    .await
}

/// Modifica descrizione e regole dell'orario `name` (il nome non cambia:
/// rotte e orari lo citano per nome) e ricarica la pagina. Accesso
/// dichiarato: `Routes: Scrittura`.
#[server(prefix = "/api", endpoint = "schedule_update")]
pub async fn schedule_update(
    tenant: String,
    name: String,
    description: String,
    rules: String,
) -> Result<(), ManageError> {
    (super::manage::manage_backend()?.schedule_update)(
        tenant,
        ScheduleInput {
            name,
            description,
            rules,
        },
    )
    .await
}

/// Elimina l'orario e torna all'elenco; un orario usato da rotte o da altri
/// orari non si elimina. Accesso dichiarato: `Routes: Scrittura`.
#[server(prefix = "/api", endpoint = "schedule_delete")]
pub async fn schedule_delete(tenant: String, name: String) -> Result<(), ManageError> {
    (super::manage::manage_backend()?.schedule_delete)(tenant, name).await
}

/// «Crea festività italiane»: un orario `name` con le festività nazionali
/// (date fisse, Pasqua e Pasquetta) e porta alla sua pagina. Accesso
/// dichiarato: `Routes: Scrittura`.
#[server(prefix = "/api", endpoint = "schedule_create_holidays")]
pub async fn schedule_create_holidays(tenant: String, name: String) -> Result<(), ManageError> {
    (super::manage::manage_backend()?.schedule_create_holidays)(tenant, name).await
}
