//! Impostazioni del tenant (`/{t}/admin/settings`): conservazione del
//! registro chiamate, censura dei nomi esterni, Paese predefinito e vista
//! del percorso predefinita. Si leggono con `Cdr: Lettura` e si modificano
//! con `Cdr: Scrittura`; senza, la pagina è di sola lettura.
//!
//! La vista predefinita ha una scheda e una server function sue
//! (`cdr_set_default_view`): il modulo delle altre impostazioni
//! (`TenantSettingsForm`) lo usa anche la TUI e non cambia.

use crate::call_apps::{
    SMTP_DESCRIPTION, SMTP_PASSWORD_HINT, SMTP_SECURITIES, TEMPLATE_DESCRIPTION, smtp_form_errors,
    smtp_security_label, template_form_errors,
};
use crate::components::ui::button::{Button, ButtonSize, ButtonVariant};
use crate::components::ui::card::{
    Card, CardContent, CardDescription, CardHeader, CardSize, CardTitle,
};
use crate::components::ui::field::{Field, FieldDescription, FieldError, FieldLabel};
use crate::components::ui::input::{Input, InputType};
use crate::components::ui::textarea::Textarea;
use crate::layout::PathViewMenuState;
use crate::pages::destination::{ChoiceField, NumberInput, TextInput};
use crate::pages::manage::{
    CheckField, DetailItem, ErrorAlert, Loading, NoScriptNotice, SelectField, SuccessNotice,
    TextField, field_error, general_error, use_hydrated,
};
use crate::pages::recordings::RecordingSettingsSection;
use crate::pages::{PageHeader, TenantShell, path_param};
use crate::routing::TIMEZONE_SAVED;
use crate::server::{
    AccessLevel, CdrSetDefaultView, EmailSettingsView, EmailTemplateSave, PathViewChoice,
    SmtpClear, SmtpForm, SmtpSave, SmtpTest, TenantLanguageSet, TenantSettingsForm,
    TenantSettingsUpdate, TenantTimezoneSet, cdr_view_settings, current_permissions,
    email_settings_get, tenant_language_get, tenant_settings_get, tenant_timezone_get,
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
    let email = {
        let tenant = tenant.clone();
        Resource::new(|| (), move |_| email_settings_get(tenant.clone()))
    };
    let email_tenant = tenant.clone();
    let recordings = (current_permissions().call_recordings >= AccessLevel::Lettura)
        .then(|| view! { <RecordingSettingsSection tenant=tenant.clone() /> });
    view! {
        <TenantShell>
            <div class="flex flex-col gap-3">
                <PageHeader
                    title="Impostazioni"
                    description="Registro chiamate del tenant (conservazione, dati personali e vista del percorso), fuso orario degli orari, lingua ed email degli avvisi."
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
                {recordings}
                <Transition fallback=Loading>
                    {move || {
                        let tenant = email_tenant.clone();
                        email
                            .get()
                            .map(|outcome| match outcome {
                                Ok(settings) => {
                                    view! { <EmailSection tenant=tenant settings=settings can_write=can_write /> }
                                        .into_any()
                                }
                                Err(error) => view! { <ErrorAlert error=error tenant=tenant /> }.into_any(),
                            })
                    }}
                </Transition>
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

/// Sezione «Email»: server SMTP del tenant (password solo in scrittura),
/// prova di invio e modello dell'avviso.
#[component]
pub fn EmailSection(tenant: String, settings: EmailSettingsView, can_write: bool) -> impl IntoView {
    view! {
        <section data-name="EmailSettings" class="flex flex-col gap-3">
            <h2 class="text-lg font-semibold tracking-tight">"Email"</h2>
            <div class="grid items-start gap-3 lg:grid-cols-2">
                <SmtpCard tenant=tenant.clone() settings=settings.clone() can_write=can_write />
                <TemplateCard tenant=tenant settings=settings can_write=can_write />
            </div>
        </section>
    }
}

fn password_text(set: bool) -> &'static str {
    if set {
        "Password impostata"
    } else {
        "Password non impostata"
    }
}

/// Campi del modulo SMTP con l'errore accanto.
const SMTP_FIELDS: &[&str] = &["host", "port", "from", "user", "password", "security"];

#[component]
fn SmtpCard(tenant: String, settings: EmailSettingsView, can_write: bool) -> impl IntoView {
    let password_set = settings.password_set;
    if !can_write {
        let body = match settings.smtp {
            Some(smtp) => view! {
                <dl class="grid gap-3 sm:grid-cols-2">
                    <DetailItem label="Host"><span class="font-mono">{format!("{}:{}", smtp.host, smtp.port)}</span></DetailItem>
                    <DetailItem label="Sicurezza">{smtp_security_label(&smtp.security)}</DetailItem>
                    <DetailItem label="Utente">{smtp.user}</DetailItem>
                    <DetailItem label="Password">{password_text(password_set)}</DetailItem>
                    <DetailItem label="Mittente">{smtp.from}</DetailItem>
                </dl>
            }
            .into_any(),
            None => view! { <p class="text-sm text-muted-foreground">"Nessun server SMTP del tenant."</p> }.into_any(),
        };
        return view! {
            <Card size=CardSize::Sm>
                <CardHeader>
                    <CardTitle>"Server SMTP"</CardTitle>
                    <CardDescription>{SMTP_DESCRIPTION}</CardDescription>
                </CardHeader>
                <CardContent>{body}</CardContent>
            </Card>
        }
        .into_any();
    }
    let save = ServerAction::<SmtpSave>::new();
    let clear = ServerAction::<SmtpClear>::new();
    let test = ServerAction::<SmtpTest>::new();
    let hydrated = use_hydrated();
    let configured = settings.smtp.is_some();
    let smtp = settings.smtp.unwrap_or(SmtpForm {
        host: String::new(),
        port: 587,
        security: "starttls".to_string(),
        user: String::new(),
        password: String::new(),
        from: String::new(),
    });
    let host = RwSignal::new(smtp.host.clone());
    let port = RwSignal::new(smtp.port.to_string());
    let security = RwSignal::new(smtp.security.clone());
    let user = RwSignal::new(smtp.user.clone());
    let password = RwSignal::new(String::new());
    let from = RwSignal::new(smtp.from.clone());
    let port_n = move || port.get().trim().parse::<u32>().unwrap_or(0);
    let error = Signal::derive(move || {
        save.value()
            .get()
            .and_then(Result::err)
            .or_else(|| clear.value().get().and_then(Result::err))
            .or_else(|| test.value().get().and_then(Result::err))
    });
    let errors = move || smtp_form_errors(&host.get(), port_n(), &from.get());
    let at = move |field: &'static str| {
        Signal::derive(move || {
            field_error(error.get(), field).or_else(|| {
                errors()
                    .into_iter()
                    .find(|(name, _)| *name == field)
                    .filter(|_| hydrated.get() && !host.with(|h| h.trim().is_empty()))
                    .map(|(_, message)| message.to_string())
            })
        })
    };
    let payload = move || {
        serde_json::to_string(&SmtpForm {
            host: host.get().trim().to_string(),
            port: port_n(),
            security: security.get(),
            user: user.get().trim().to_string(),
            password: password.get(),
            from: from.get().trim().to_string(),
        })
        .unwrap_or_default()
    };
    let initial = serde_json::to_string(&smtp).unwrap_or_default();
    let saved = move || !save.pending().get() && matches!(save.value().get(), Some(Ok(())));
    let cleared = move || matches!(clear.value().get(), Some(Ok(())));
    let outcome = move || match test.value().get() {
        Some(Ok(result)) if result.sent => Some(
            view! { <SuccessNotice message="Email di prova spedita al mittente." /> }.into_any(),
        ),
        Some(Ok(result)) => Some(
            view! {
                <p data-name="SmtpTestError" class="text-sm text-destructive">
                    {format!("Prova non riuscita: {}", result.error.unwrap_or_default())}
                </p>
            }
            .into_any(),
        ),
        _ => None,
    };
    let options: Vec<(String, String)> = SMTP_SECURITIES
        .iter()
        .map(|value| ((*value).to_string(), smtp_security_label(value).to_string()))
        .collect();
    let invalid = Signal::derive(move || !errors().is_empty());
    let alert_tenant = tenant.clone();
    let (test_tenant, clear_tenant) = (tenant.clone(), tenant.clone());
    let general = move || {
        error.get().filter(|error| {
            error
                .field
                .as_deref()
                .is_none_or(|field| !SMTP_FIELDS.contains(&field))
        })
    };
    let port_message = at("port");
    let password_message = at("password");
    view! {
        <Card size=CardSize::Sm>
            <CardHeader>
                <CardTitle>"Server SMTP"</CardTitle>
                <CardDescription>{SMTP_DESCRIPTION}</CardDescription>
            </CardHeader>
            <CardContent>
                <div class="flex flex-col gap-4">
                    {move || saved().then(|| view! { <SuccessNotice message="Server SMTP salvato." /> })}
                    {move || cleared().then(|| view! { <SuccessNotice message="Server SMTP tolto." /> })}
                    {move || general().map(|error| view! { <ErrorAlert error=error tenant=alert_tenant.clone() /> })}
                    <ActionForm action=save>
                        <input type="hidden" name="tenant" value=tenant.clone() />
                        <input type="hidden" name="payload" value=initial prop:value=payload />
                        <div class="flex flex-col gap-4">
                            <div class="grid gap-4 sm:grid-cols-2">
                                <TextInput id="field-smtp-host" label="Host" value=host placeholder="smtp.example.it" message=at("host") />
                                <div class="flex flex-col gap-1">
                                    <NumberInput id="field-smtp-port" label="Porta" value=port min="1" max="65535" />
                                    {move || port_message.get().map(|text| view! { <FieldError>{text}</FieldError> })}
                                </div>
                                <ChoiceField id="field-smtp-security" label="Sicurezza" value=security options=options />
                                <TextInput id="field-smtp-user" label="Utente (facoltativo)" value=user placeholder="avvisi" message=at("user") />
                                <Field class="gap-2">
                                    <FieldLabel html_for="field-smtp-password">"Password"</FieldLabel>
                                    <Input id="field-smtp-password" r#type=InputType::Password autocomplete="new-password"
                                        placeholder=if password_set { "lascia vuoto per tenerla" } else { "" } bind_value=password />
                                    <FieldDescription class="text-xs">
                                        <span data-name="SmtpPasswordState" class="font-medium">{password_text(password_set)}</span>
                                        ". "
                                        {SMTP_PASSWORD_HINT}
                                    </FieldDescription>
                                    {move || password_message.get().map(|text| view! { <FieldError>{text}</FieldError> })}
                                </Field>
                                <TextInput id="field-smtp-from" label="Mittente" value=from placeholder="centralino@example.it" message=at("from") />
                            </div>
                            <NoScriptNotice />
                            <div>
                                <Button size=ButtonSize::Sm attr:r#type="submit" attr:disabled=move || !hydrated.get() || invalid.get() || save.pending().get()>
                                    "Salva server SMTP"
                                </Button>
                            </div>
                        </div>
                    </ActionForm>
                    <div class="flex flex-wrap items-center gap-2">
                        <ActionForm action=test>
                            <input type="hidden" name="tenant" value=test_tenant />
                            <Button variant=ButtonVariant::Outline size=ButtonSize::Sm attr:r#type="submit" attr:disabled=move || !hydrated.get() || test.pending().get()>
                                {move || if test.pending().get() { "Invio…" } else { "Invia una email di prova" }}
                            </Button>
                        </ActionForm>
                        {configured.then(|| view! {
                            <ActionForm action=clear>
                                <input type="hidden" name="tenant" value=clear_tenant />
                                <Button variant=ButtonVariant::Ghost size=ButtonSize::Sm attr:r#type="submit" attr:disabled=move || !hydrated.get() || clear.pending().get()>
                                    "Togli il server del tenant"
                                </Button>
                            </ActionForm>
                        })}
                    </div>
                    {outcome}
                </div>
            </CardContent>
        </Card>
    }
    .into_any()
}

#[component]
fn TemplateCard(tenant: String, settings: EmailSettingsView, can_write: bool) -> impl IntoView {
    if !can_write {
        return view! {
            <Card size=CardSize::Sm>
                <CardHeader>
                    <CardTitle>"Modello dell'email"</CardTitle>
                    <CardDescription>{TEMPLATE_DESCRIPTION}</CardDescription>
                </CardHeader>
                <CardContent>
                    <dl class="flex flex-col gap-3">
                        <DetailItem label="Oggetto">{settings.subject}</DetailItem>
                        <DetailItem label="Testo"><span class="whitespace-pre-line">{settings.body}</span></DetailItem>
                    </dl>
                </CardContent>
            </Card>
        }
        .into_any();
    }
    let update = ServerAction::<EmailTemplateSave>::new();
    let hydrated = use_hydrated();
    let pending = update.pending();
    let error = Signal::derive(move || update.value().get().and_then(Result::err));
    let saved = move || !pending.get() && matches!(update.value().get(), Some(Ok(())));
    let subject = RwSignal::new(settings.subject.clone());
    let body = RwSignal::new(settings.body.clone());
    let subject_message = Signal::derive(move || {
        field_error(error.get(), "subject").or_else(|| {
            template_form_errors(&subject.get())
                .first()
                .filter(|_| hydrated.get())
                .map(|(_, message)| message.to_string())
        })
    });
    let alert_tenant = tenant.clone();
    view! {
        <Card size=CardSize::Sm>
            <CardHeader>
                <CardTitle>"Modello dell'email"</CardTitle>
                <CardDescription>{TEMPLATE_DESCRIPTION}</CardDescription>
            </CardHeader>
            <CardContent>
                <ActionForm action=update>
                    <div class="flex flex-col gap-4">
                        <input type="hidden" name="tenant" value=tenant />
                        <input type="hidden" name="subject" value=settings.subject prop:value=move || subject.get() />
                        {move || saved().then(|| view! { <SuccessNotice message="Modello salvato." /> })}
                        {move || {
                            general_error(error.get(), &["subject", "body"])
                                .map(|error| view! { <ErrorAlert error=error tenant=alert_tenant.clone() /> })
                        }}
                        <TextInput id="field-template-subject" label="Oggetto" value=subject message=subject_message />
                        <Field class="gap-2">
                            <FieldLabel html_for="field-template-body">"Testo"</FieldLabel>
                            <Textarea id="field-template-body" name="body" rows=8u32 bind_value=body />
                        </Field>
                        <NoScriptNotice />
                        <div>
                            <Button size=ButtonSize::Sm attr:r#type="submit"
                                attr:disabled=move || !hydrated.get() || pending.get() || subject.with(|s| s.trim().is_empty())>
                                {move || if pending.get() { "Salvataggio…" } else { "Salva modello" }}
                            </Button>
                        </div>
                    </div>
                </ActionForm>
            </CardContent>
        </Card>
    }
    .into_any()
}
