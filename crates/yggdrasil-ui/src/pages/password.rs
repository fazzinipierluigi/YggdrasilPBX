//! Cambio della propria password (`/{t}/password`, Fase 4, pezzo 1, spec
//! §7.2-§7.3 e §11), per ogni sessione del tenant (`TenantSelf`), anche
//! quella limitata dopo l'accesso con una password temporanea: in quel caso
//! la pagina è l'unica raggiungibile e si mostra fuori dal pannello, con
//! «Esci»; altrimenti dentro il pannello, dal menu utente.
//!
//! Il modulo è un `ActionForm` (funziona anche senza JavaScript); la
//! server function chiude le altre sessioni e, riuscita, torna qui con
//! l'esito. La conferma della nuova password si controlla solo nel client
//! e non viaggia.

use crate::components::ui::button::{Button, ButtonVariant};
use crate::components::ui::card::{Card, CardContent, CardDescription, CardHeader, CardTitle};
use crate::components::ui::field::{Field, FieldDescription, FieldError, FieldGroup, FieldLabel};
use crate::components::ui::input::{Input, InputType};
use crate::pages::login::AuthLayout;
use crate::pages::manage::{
    ErrorAlert, SectionCard, SuccessNotice, field_error, general_error, link_button_class,
};
use crate::pages::{PageHeader, TenantLogoutForm, TenantShell, path_param};
use crate::server::{ManageError, UiChangePassword, current_password_change};
use crate::users::{self as texts};
use leptos::form::ActionForm;
use leptos::prelude::*;
use leptos_router::hooks::use_query_map;

/// Pagina «Cambia password».
#[component]
pub fn PasswordPage() -> impl IntoView {
    let tenant = path_param("tenant");
    let changed = use_query_map()
        .read_untracked()
        .get("esito")
        .is_some_and(|outcome| outcome == "cambiata");
    if current_password_change().required {
        return view! {
            <AuthLayout wide=true>
                <Card>
                    <CardHeader>
                        <CardTitle class="text-xl">{texts::PASSWORD_TITLE}</CardTitle>
                        <CardDescription>{texts::PASSWORD_FORCED_DESCRIPTION}</CardDescription>
                    </CardHeader>
                    <CardContent>
                        <div class="flex flex-col gap-4">
                            <PasswordForm tenant=tenant.clone() />
                            <TenantLogoutForm tenant=tenant />
                        </div>
                    </CardContent>
                </Card>
            </AuthLayout>
        }
        .into_any();
    }
    let back = changed.then(|| {
        let href = format!("/{tenant}/");
        view! {
            <a href=href rel="external" class=link_button_class(ButtonVariant::Outline)>
                {texts::BACK_TO_PANEL}
            </a>
        }
        .into_any()
    });
    view! {
        <TenantShell>
            <div class="flex w-full min-w-0 flex-col gap-3">
                <PageHeader title=texts::PASSWORD_TITLE description=texts::PASSWORD_DESCRIPTION actions=back />
                {changed.then(|| view! { <SuccessNotice message=texts::PASSWORD_CHANGED /> })}
                <SectionCard title=texts::CHANGE_PASSWORD class="w-full max-w-xl">
                    <PasswordForm tenant=tenant />
                </SectionCard>
            </div>
        </TenantShell>
    }
    .into_any()
}

/// Campo di una password, con l'errore del server per `name`.
#[component]
fn PasswordInput(
    id: &'static str,
    #[prop(optional)] name: Option<&'static str>,
    label: &'static str,
    autocomplete: &'static str,
    #[prop(optional)] hint: Option<&'static str>,
    value: RwSignal<String>,
    #[prop(into)] message: Signal<Option<String>>,
) -> impl IntoView {
    let invalid = move || {
        if message.get().is_some() {
            "true"
        } else {
            "false"
        }
    };
    view! {
        <Field class="gap-2" attr:data-invalid=invalid>
            <FieldLabel html_for=id>{label}</FieldLabel>
            <Input
                id=id
                attr:name=name
                r#type=InputType::Password
                required=true
                autocomplete=autocomplete
                bind_value=value
                attr:aria-invalid=invalid
            />
            {hint.map(|hint| view! { <FieldDescription class="text-xs">{hint}</FieldDescription> })}
            {move || message.get().map(|message| view! { <FieldError>{message}</FieldError> })}
        </Field>
    }
    .into_any()
}

/// Password attuale, nuova e ripetuta.
#[component]
fn PasswordForm(tenant: String) -> impl IntoView {
    let action = ServerAction::<UiChangePassword>::new();
    let pending = action.pending();
    let current = RwSignal::new(String::new());
    let new = RwSignal::new(String::new());
    let confirm = RwSignal::new(String::new());
    let error = Signal::derive(move || action.value().get().and_then(Result::err));
    let server = move |field: &'static str| Signal::derive(move || field_error(error.get(), field));
    let mismatch = Signal::derive(move || {
        let confirm = confirm.get();
        (!confirm.is_empty() && confirm != new.get()).then(|| texts::PASSWORD_MISMATCH.to_string())
    });
    let login = tenant.clone();
    view! {
        <ActionForm action=action>
            <FieldGroup class="gap-4">
                <input type="hidden" name="tenant" value=tenant />
                {move || {
                    general_error(error.get(), &["current_password", "new_password"])
                        .map(|error: ManageError| view! { <ErrorAlert error=error tenant=login.clone() /> })
                }}
                <PasswordInput
                    id="password-current"
                    name="current_password"
                    label=texts::FIELD_CURRENT_PASSWORD
                    autocomplete="current-password"
                    value=current
                    message=server("current_password")
                />
                <PasswordInput
                    id="password-new"
                    name="new_password"
                    label=texts::FIELD_NEW_PASSWORD
                    autocomplete="new-password"
                    value=new
                    message=server("new_password")
                />
                <PasswordInput
                    id="password-confirm"
                    label=texts::FIELD_CONFIRM_PASSWORD
                    autocomplete="new-password"
                    value=confirm
                    message=mismatch
                />
                <Button
                    class="w-full sm:w-fit"
                    attr:disabled=move || pending.get() || mismatch.get().is_some()
                >
                    {texts::CHANGE_PASSWORD}
                </Button>
            </FieldGroup>
        </ActionForm>
    }
    .into_any()
}
