//! Impostazioni del tenant (`/{t}/admin/settings`): conservazione del
//! registro chiamate, censura dei nomi esterni, Paese predefinito e vista
//! del percorso predefinita. Si leggono con `Cdr: Lettura` e si modificano
//! con `Cdr: Scrittura`; senza, la pagina è di sola lettura.
//!
//! La vista predefinita ha una scheda e una server function sue
//! (`cdr_set_default_view`): il modulo delle altre impostazioni
//! (`TenantSettingsForm`) lo usa anche la TUI e non cambia.

use crate::components::ui::button::Button;
use crate::components::ui::card::{
    Card, CardContent, CardDescription, CardHeader, CardSize, CardTitle,
};
use crate::components::ui::field::FieldError;
use crate::components::ui::input::InputType;
use crate::layout::PathViewMenuState;
use crate::pages::manage::{
    CheckField, DetailItem, ErrorAlert, Loading, NoScriptNotice, SelectField, SuccessNotice,
    TextField, field_error, general_error, use_hydrated,
};
use crate::pages::{PageHeader, TenantShell, path_param};
use crate::routing::TIMEZONE_SAVED;
use crate::server::{
    AccessLevel, CdrSetDefaultView, PathViewChoice, TenantLanguageSet, TenantSettingsForm,
    TenantSettingsUpdate, TenantTimezoneSet, cdr_view_settings, current_permissions,
    tenant_language_get, tenant_settings_get, tenant_timezone_get,
};
use leptos::form::ActionForm;
use leptos::prelude::*;

/// Campi del modulo.
const FIELDS: &[&str] = &["retention_months", "mask_external_names", "default_country"];

pub const RETENTION_HINT: &str = "Per quanti mesi si conservano le chiamate nel registro, da 1 a 60. Le più vecchie si eliminano da sole.";
pub const MASK_HINT: &str =
    "Mostra «•••» al posto del nome delle persone esterne a chi non può vedere i dati personali.";
pub const COUNTRY_HINT: &str = "Il Paese dei numeri senza prefisso internazionale: serve a riconoscere il Paese di una chiamata.";
pub const TIMEZONE_HINT: &str = "Il fuso orario IANA in cui valgono gli orari delle rotte, con l'ora legale, per esempio Europe/Rome.";
/// Sotto il titolo «Fuso orario».
pub const TIMEZONE_DESCRIPTION: &str = "Gli orari si valutano nell'ora locale del tenant.";
pub const DEFAULT_VIEW_HINT: &str = "Come si apre il percorso di una chiamata nel registro per chi non ha scelto una vista dal proprio menu utente.";

/// Valore del campo `view` del modulo: il nome della variante, come lo
/// legge la server function.
fn form_value(view: PathViewChoice) -> &'static str {
    match view {
        PathViewChoice::Timeline => "Timeline",
        PathViewChoice::Table => "Table",
    }
}

/// Impostazioni del tenant.
#[component]
pub fn TenantSettingsPage() -> impl IntoView {
    let tenant = path_param("tenant");
    let can_write = current_permissions().cdr >= AccessLevel::Scrittura;
    let data = {
        let tenant = tenant.clone();
        Resource::new(|| (), move |_| tenant_settings_get(tenant.clone()))
    };
    let views = {
        let tenant = tenant.clone();
        Resource::new(|| (), move |_| cdr_view_settings(tenant.clone()))
    };
    let view_tenant = tenant.clone();
    let timezone = {
        let tenant = tenant.clone();
        Resource::new(|| (), move |_| tenant_timezone_get(tenant.clone()))
    };
    let timezone_tenant = tenant.clone();
    let language = {
        let tenant = tenant.clone();
        Resource::new(|| (), move |_| tenant_language_get(tenant.clone()))
    };
    let language_tenant = tenant.clone();
    view! {
        <TenantShell>
            <div class="flex flex-col gap-3">
                <PageHeader
                    title="Impostazioni"
                    description="Registro chiamate del tenant (conservazione, dati personali e vista del percorso) e fuso orario degli orari."
                />
                <div class="grid items-start gap-3 lg:grid-cols-2">
                    <Transition fallback=Loading>
                        {move || {
                            let tenant = tenant.clone();
                            data
                                .get()
                                .map(|outcome| match outcome {
                                    Ok(settings) => {
                                        view! { <SettingsCard settings=settings tenant=tenant can_write=can_write /> }
                                            .into_any()
                                    }
                                    Err(error) => view! { <ErrorAlert error=error tenant=tenant /> }.into_any(),
                                })
                        }}
                    </Transition>
                    <Transition fallback=Loading>
                        {move || {
                            let tenant = view_tenant.clone();
                            views
                                .get()
                                .map(|outcome| match outcome {
                                    Ok(views) => {
                                        view! {
                                            <DefaultViewCard
                                                tenant=tenant
                                                tenant_default=views.tenant_default
                                                can_write=can_write
                                            />
                                        }
                                            .into_any()
                                    }
                                    Err(error) => view! { <ErrorAlert error=error tenant=tenant /> }.into_any(),
                                })
                        }}
                    </Transition>
                    <Transition fallback=Loading>
                        {move || {
                            let tenant = timezone_tenant.clone();
                            timezone
                                .get()
                                .map(|outcome| match outcome {
                                    Ok(timezone) => {
                                        view! { <TimezoneCard tenant=tenant timezone=timezone can_write=can_write /> }
                                            .into_any()
                                    }
                                    Err(error) => view! { <ErrorAlert error=error tenant=tenant /> }.into_any(),
                                })
                        }}
                    </Transition>
                    <Transition fallback=Loading>
                        {move || {
                            let tenant = language_tenant.clone();
                            language
                                .get()
                                .map(|outcome| match outcome {
                                    Ok(language) => {
                                        view! { <LanguageCard tenant=tenant language=language can_write=can_write /> }
                                            .into_any()
                                    }
                                    Err(error) => view! { <ErrorAlert error=error tenant=tenant /> }.into_any(),
                                })
                        }}
                    </Transition>
                </div>
            </div>
        </TenantShell>
    }
    .into_any()
}

/// Scheda delle impostazioni del registro: modulo con `can_write` (`Field`,
/// `Switch` e `SelectNative` del registro), altrimenti i valori in sola
/// lettura.
#[component]
pub fn SettingsCard(
    settings: TenantSettingsForm,
    tenant: String,
    can_write: bool,
) -> impl IntoView {
    if !can_write {
        let country = settings
            .countries
            .iter()
            .find(|(code, _)| *code == settings.default_country)
            .map_or_else(
                || settings.default_country.clone(),
                |(_, name)| name.clone(),
            );
        return view! {
            <Card size=CardSize::Sm>
                <CardHeader>
                    <CardTitle>"Registro chiamate"</CardTitle>
                    <CardDescription>
                        "Impostazioni in sola lettura: per cambiarle serve il permesso di scrittura sul registro chiamate."
                    </CardDescription>
                </CardHeader>
                <CardContent>
                    <dl class="grid gap-3 sm:grid-cols-3">
                        <DetailItem label="Conservazione">
                            {format!("{} mesi", settings.retention_months)}
                        </DetailItem>
                        <DetailItem label="Censura del nome degli esterni">
                            {if settings.mask_external_names { "Attiva" } else { "Non attiva" }}
                        </DetailItem>
                        <DetailItem label="Paese predefinito">{country}</DetailItem>
                    </dl>
                </CardContent>
            </Card>
        }
        .into_any();
    }
    let update = ServerAction::<TenantSettingsUpdate>::new();
    let hydrated = use_hydrated();
    let pending = update.pending();
    let error = Signal::derive(move || update.value().get().and_then(Result::err));
    let saved = move || !pending.get() && matches!(update.value().get(), Some(Ok(())));
    let alert_tenant = tenant.clone();
    let country_error = move || field_error(error.get(), "default_country");
    view! {
        <Card size=CardSize::Sm>
            <CardHeader>
                <CardTitle>"Registro chiamate"</CardTitle>
                <CardDescription>"Le modifiche valgono da subito."</CardDescription>
            </CardHeader>
            <CardContent>
                <ActionForm action=update>
                    <div class="flex flex-col gap-4">
                        <input type="hidden" name="tenant" value=tenant />
                        {move || saved().then(|| view! { <SuccessNotice message="Modifiche salvate." /> })}
                        {move || {
                            general_error(error.get(), FIELDS)
                                .map(|error| view! { <ErrorAlert error=error tenant=alert_tenant.clone() /> })
                        }}
                        <div class="grid gap-4 sm:grid-cols-2">
                            <TextField
                                name="retention_months"
                                label="Conservazione in mesi"
                                value=settings.retention_months.to_string()
                                hint=RETENTION_HINT
                                required=true
                                input_type=InputType::Number
                                min="1"
                                max="60"
                                error=error
                            />
                            <div class="flex flex-col gap-2">
                                <SelectField
                                    name="default_country"
                                    label="Paese predefinito"
                                    options=settings.countries.clone()
                                    selected=settings.default_country.clone()
                                    hint=COUNTRY_HINT
                                />
                                {move || country_error().map(|message| view! { <FieldError>{message}</FieldError> })}
                            </div>
                        </div>
                        <CheckField
                            name="mask_external_names"
                            label="Censura il nome degli esterni"
                            description=MASK_HINT
                            checked=settings.mask_external_names
                        />
                        <NoScriptNotice />
                        <div>
                            <Button attr:r#type="submit" attr:disabled=move || !hydrated.get() || pending.get()>
                                {move || if pending.get() { "Salvataggio…" } else { "Salva impostazioni" }}
                            </Button>
                        </div>
                    </div>
                </ActionForm>
            </CardContent>
        </Card>
    }
    .into_any()
}

/// Scheda della vista del percorso predefinita del tenant (quella di chi non
/// ne ha scelta una dal menu utente): `SelectNative` con linea del tempo e
/// tabella, salvata con `cdr_set_default_view`; senza `can_write`, il valore
/// in sola lettura.
#[component]
pub fn DefaultViewCard(
    tenant: String,
    tenant_default: PathViewChoice,
    can_write: bool,
) -> impl IntoView {
    if !can_write {
        return view! {
            <Card size=CardSize::Sm>
                <CardHeader>
                    <CardTitle>"Vista del percorso predefinita"</CardTitle>
                    <CardDescription>{DEFAULT_VIEW_HINT}</CardDescription>
                </CardHeader>
                <CardContent>
                    <dl>
                        <DetailItem label="Vista">{tenant_default.label()}</DetailItem>
                    </dl>
                </CardContent>
            </Card>
        }
        .into_any();
    }
    let update = ServerAction::<CdrSetDefaultView>::new();
    let hydrated = use_hydrated();
    let pending = update.pending();
    let error = move || update.value().get().and_then(Result::err);
    let saved = move || !pending.get() && matches!(update.value().get(), Some(Ok(())));
    // Il menu utente rilegge il default appena salvato (etichetta
    // "Predefinita del tenant" e vista effettiva); gli effetti girano solo
    // nel browser.
    if let Some(menu) = use_context::<PathViewMenuState>() {
        Effect::new(move |_| {
            if matches!(update.value().get(), Some(Ok(()))) {
                menu.refresh();
            }
        });
    }
    let alert_tenant = tenant.clone();
    let options = [PathViewChoice::Timeline, PathViewChoice::Table]
        .into_iter()
        .map(|view| (form_value(view).to_string(), view.label().to_string()))
        .collect::<Vec<_>>();
    view! {
        <Card size=CardSize::Sm>
            <CardHeader>
                <CardTitle>"Vista del percorso predefinita"</CardTitle>
                <CardDescription>
                    "Ogni utente può sceglierne un'altra per sé dal menu utente."
                </CardDescription>
            </CardHeader>
            <CardContent>
                <ActionForm action=update>
                    <div class="flex flex-col gap-4">
                        <input type="hidden" name="tenant" value=tenant />
                        {move || saved().then(|| view! { <SuccessNotice message="Vista predefinita salvata." /> })}
                        {move || error().map(|error| view! { <ErrorAlert error=error tenant=alert_tenant.clone() /> })}
                        <SelectField
                            name="view"
                            label="Vista"
                            options=options
                            selected=form_value(tenant_default)
                            hint=DEFAULT_VIEW_HINT
                        />
                        <NoScriptNotice />
                        <div>
                            <Button attr:r#type="submit" attr:disabled=move || !hydrated.get() || pending.get()>
                                {move || if pending.get() { "Salvataggio…" } else { "Salva vista" }}
                            </Button>
                        </div>
                    </div>
                </ActionForm>
            </CardContent>
        </Card>
    }
    .into_any()
}

/// Scheda del fuso orario del tenant (in cui si valutano gli orari delle
/// rotte), salvato con `tenant_timezone_set`; un fuso sconosciuto è
/// l'errore del campo `timezone`. Senza `can_write`, il valore in sola
/// lettura.
#[component]
pub fn TimezoneCard(tenant: String, timezone: String, can_write: bool) -> impl IntoView {
    if !can_write {
        return view! {
            <Card size=CardSize::Sm>
                <CardHeader>
                    <CardTitle>"Fuso orario"</CardTitle>
                    <CardDescription>{TIMEZONE_HINT}</CardDescription>
                </CardHeader>
                <CardContent>
                    <dl>
                        <DetailItem label="Fuso orario">
                            <span class="font-mono">{timezone}</span>
                        </DetailItem>
                    </dl>
                </CardContent>
            </Card>
        }
        .into_any();
    }
    let update = ServerAction::<TenantTimezoneSet>::new();
    let hydrated = use_hydrated();
    let pending = update.pending();
    let error = Signal::derive(move || update.value().get().and_then(Result::err));
    let saved = move || !pending.get() && matches!(update.value().get(), Some(Ok(())));
    let alert_tenant = tenant.clone();
    view! {
        <Card size=CardSize::Sm>
            <CardHeader>
                <CardTitle>"Fuso orario"</CardTitle>
                <CardDescription>{TIMEZONE_DESCRIPTION}</CardDescription>
            </CardHeader>
            <CardContent>
                <ActionForm action=update>
                    <div class="flex flex-col gap-4">
                        <input type="hidden" name="tenant" value=tenant />
                        {move || saved().then(|| view! { <SuccessNotice message=TIMEZONE_SAVED /> })}
                        {move || {
                            general_error(error.get(), &["timezone"])
                                .map(|error| view! { <ErrorAlert error=error tenant=alert_tenant.clone() /> })
                        }}
                        <TextField
                            name="timezone"
                            label="Fuso orario"
                            value=timezone
                            required=true
                            maxlength=64
                            placeholder="Europe/Rome"
                            hint=TIMEZONE_HINT
                            error=error
                        />
                        <NoScriptNotice />
                        <div>
                            <Button attr:r#type="submit" attr:disabled=move || !hydrated.get() || pending.get()>
                                {move || if pending.get() { "Salvataggio…" } else { "Salva fuso orario" }}
                            </Button>
                        </div>
                    </div>
                </ActionForm>
            </CardContent>
        </Card>
    }
    .into_any()
}

/// Spiegazione della lingua di sistema.
pub const LANGUAGE_HINT: &str = "La lingua dei messaggi che Asterisk fa sentire a chi chiama (per esempio «opzione non valida»). Gli audio della libreria non cambiano.";

/// Lingua dei messaggi di sistema del tenant.
#[component]
pub fn LanguageCard(tenant: String, language: String, can_write: bool) -> impl IntoView {
    let label = |value: &str| crate::call_apps::language_label(value).to_string();
    if !can_write {
        return view! {
            <Card size=CardSize::Sm>
                <CardHeader>
                    <CardTitle>"Lingua dei messaggi di sistema"</CardTitle>
                    <CardDescription>{LANGUAGE_HINT}</CardDescription>
                </CardHeader>
                <CardContent>
                    <dl><DetailItem label="Lingua">{label(&language)}</DetailItem></dl>
                </CardContent>
            </Card>
        }
        .into_any();
    }
    let update = ServerAction::<TenantLanguageSet>::new();
    let hydrated = use_hydrated();
    let pending = update.pending();
    let saved = move || !pending.get() && matches!(update.value().get(), Some(Ok(())));
    let error = move || update.value().get().and_then(Result::err);
    let alert_tenant = tenant.clone();
    let options: Vec<(String, String)> = crate::call_apps::SYSTEM_LANGUAGES
        .iter()
        .map(|(code, name)| ((*code).to_string(), (*name).to_string()))
        .collect();
    view! {
        <Card size=CardSize::Sm>
            <CardHeader>
                <CardTitle>"Lingua dei messaggi di sistema"</CardTitle>
                <CardDescription>{LANGUAGE_HINT}</CardDescription>
            </CardHeader>
            <CardContent>
                <ActionForm action=update>
                    <div class="flex flex-col gap-4">
                        <input type="hidden" name="tenant" value=tenant />
                        {move || saved().then(|| view! { <SuccessNotice message="Lingua salvata." /> })}
                        {move || error().map(|error| view! { <ErrorAlert error=error tenant=alert_tenant.clone() /> })}
                        <SelectField name="language" label="Lingua" options=options selected=language />
                        <div>
                            <Button attr:r#type="submit" attr:disabled=move || !hydrated.get() || pending.get()>
                                {move || if pending.get() { "Salvataggio…" } else { "Salva lingua" }}
                            </Button>
                        </div>
                    </div>
                </ActionForm>
            </CardContent>
        </Card>
    }
    .into_any()
}
