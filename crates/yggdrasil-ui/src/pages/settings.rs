//! Impostazioni del tenant (`/{t}/admin/settings`): conservazione del
//! registro chiamate, censura dei nomi esterni e Paese predefinito. Si
//! leggono con `Cdr: Lettura` e si modificano con `Cdr: Scrittura`; senza,
//! la pagina è di sola lettura.

use crate::components::ui::button::Button;
use crate::components::ui::card::{Card, CardContent, CardDescription, CardHeader, CardTitle};
use crate::components::ui::input::InputType;
use crate::components::ui::label::Label;
use crate::pages::manage::{
    DetailItem, ErrorAlert, Loading, NATIVE_CHECKBOX_CLASS, NATIVE_SELECT_CLASS, NoScriptNotice,
    SuccessNotice, TextField, field_error, general_error, use_hydrated,
};
use crate::pages::{PageHeader, TenantShell, path_param};
use crate::server::{
    AccessLevel, TenantSettingsForm, TenantSettingsUpdate, current_permissions, tenant_settings_get,
};
use leptos::form::ActionForm;
use leptos::prelude::*;

/// Campi del modulo.
const FIELDS: &[&str] = &["retention_months", "mask_external_names", "default_country"];

pub const RETENTION_HINT: &str = "Per quanti mesi si conservano le chiamate nel registro, da 1 a 60. Le più vecchie si eliminano da sole.";
pub const MASK_HINT: &str =
    "Mostra «•••» al posto del nome delle persone esterne a chi non può vedere i dati personali.";
pub const COUNTRY_HINT: &str = "Il Paese dei numeri senza prefisso internazionale: serve a riconoscere il Paese di una chiamata.";

/// Impostazioni del tenant.
#[component]
pub fn TenantSettingsPage() -> impl IntoView {
    let tenant = path_param("tenant");
    let can_write = current_permissions().cdr >= AccessLevel::Scrittura;
    let data = {
        let tenant = tenant.clone();
        Resource::new(|| (), move |_| tenant_settings_get(tenant.clone()))
    };
    view! {
        <TenantShell>
            <div class="flex max-w-2xl flex-col gap-4">
                <PageHeader title="Impostazioni" />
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
            </div>
        </TenantShell>
    }
    .into_any()
}

/// Scheda delle impostazioni: modulo con `can_write`, altrimenti i valori
/// in sola lettura.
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
            <Card>
                <CardHeader>
                    <CardTitle>"Registro chiamate"</CardTitle>
                    <CardDescription>
                        "Impostazioni in sola lettura: per cambiarle serve il permesso di scrittura sul registro chiamate."
                    </CardDescription>
                </CardHeader>
                <CardContent>
                    <dl class="flex flex-col gap-4">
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
    let countries = settings
        .countries
        .iter()
        .map(|(code, name)| {
            view! {
                <option value=code.clone() selected=*code == settings.default_country>
                    {name.clone()}
                </option>
            }
        })
        .collect_view();
    let country_error = move || field_error(error.get(), "default_country");
    view! {
        <Card>
            <CardHeader>
                <CardTitle>"Registro chiamate"</CardTitle>
                <CardDescription>"Le modifiche valgono da subito."</CardDescription>
            </CardHeader>
            <CardContent>
                <ActionForm action=update>
                    <div class="flex flex-col gap-5">
                        <input type="hidden" name="tenant" value=tenant />
                        {move || saved().then(|| view! { <SuccessNotice message="Modifiche salvate." /> })}
                        {move || {
                            general_error(error.get(), FIELDS)
                                .map(|error| view! { <ErrorAlert error=error tenant=alert_tenant.clone() /> })
                        }}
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
                            <label class="flex items-center gap-2 text-sm font-medium">
                                <input
                                    type="checkbox"
                                    name="mask_external_names"
                                    class=NATIVE_CHECKBOX_CLASS
                                    checked=settings.mask_external_names
                                />
                                "Censura il nome degli esterni"
                            </label>
                            <p class="text-xs text-muted-foreground">{MASK_HINT}</p>
                        </div>
                        <div class="flex flex-col gap-2">
                            <Label html_for="field-default_country">"Paese predefinito"</Label>
                            <select id="field-default_country" name="default_country" class=NATIVE_SELECT_CLASS>
                                {countries}
                            </select>
                            <p class="text-xs text-muted-foreground">{COUNTRY_HINT}</p>
                            {move || {
                                country_error()
                                    .map(|message| {
                                        view! {
                                            <p class="text-sm text-destructive" role="alert">
                                                {message}
                                            </p>
                                        }
                                    })
                            }}
                        </div>
                        <NoScriptNotice />
                        <Button attr:r#type="submit" attr:disabled=move || !hydrated.get() || pending.get()>
                            {move || if pending.get() { "Salvataggio…" } else { "Salva impostazioni" }}
                        </Button>
                    </div>
                </ActionForm>
            </CardContent>
        </Card>
    }
    .into_any()
}
