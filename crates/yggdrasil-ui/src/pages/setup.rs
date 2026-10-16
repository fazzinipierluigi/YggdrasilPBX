//! Wizard di primo avvio (`/setup`), raggiungibile solo in modalità setup.
//!
//! La pagina mostra il passo corrente ([`SetupStep`]), che il server
//! ricalcola a ogni richiesta e mette nel contesto. Ogni passo è un
//! `ActionForm` verso la sua server function (`/setup/api/*`): con
//! JavaScript la chiamata parte dal client e, riuscita, ricarica `/setup`;
//! senza, è un `<form method="post">` e il server risponde con un redirect.
//! Gli errori passano dall'allowlist dei messaggi ([`error_message`]).

use crate::components::ui::alert::{Alert, AlertDescription};
use crate::components::ui::button::{Button, ButtonSize, ButtonVariant};
use crate::components::ui::card::{Card, CardContent, CardDescription, CardHeader, CardTitle};
use crate::components::ui::input::{Input, InputType};
use crate::components::ui::label::Label;
use crate::layout::PRODUCT_NAME;
use crate::server::{
    SetupCreatePlatformAdmin, SetupCreateTenant, SetupOutcome, SetupSaveConfig, SetupStep,
    error_message,
};
use crate::theme_toggle::ThemeToggle;
use leptos::form::ActionForm;
use leptos::prelude::*;
use leptos::server_fn::error::ServerFnUrlError;
use leptos_router::hooks::use_query_map;

/// Riempie il campo password con 20 caratteri alfanumerici casuali, dal
/// generatore crittografico del browser (`crypto.getRandomValues`). Senza
/// bias: un byte vale solo se è sotto 248 (= 4 × 62, multiplo dell'alfabeto),
/// gli altri si scartano (rejection sampling), quindi `b % 62` è uniforme.
const RANDOM_PASSWORD_SCRIPT: &str = "var f=document.querySelector('input[name=\"password\"]');var a='ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789',p='',b=new Uint8Array(32);while(p.length<20){crypto.getRandomValues(b);for(var i=0;i<b.length&&p.length<20;i++){if(b[i]<248){p+=a.charAt(b[i]%62);}}}f.value=p;";
/// Mostra o nasconde il contenuto del campo password.
const TOGGLE_PASSWORD_SCRIPT: &str = "var f=document.querySelector('input[name=\"password\"]');f.type=(f.type==='password')?'text':'password';";

/// Passo corrente dal contesto del server, serializzato nella pagina per
/// l'idratazione (il client non ha il contesto della richiesta).
fn current_step() -> Option<SetupStep> {
    SharedValue::new(use_context::<SetupStep>).into_inner()
}

/// Pagina del wizard.
#[component]
pub fn SetupPage() -> impl IntoView {
    let step = current_step();
    let query = use_query_map().read_untracked();
    let outcome = query
        .get("esito")
        .and_then(|value| SetupOutcome::from_query_value(&value));
    let earlier_error = earlier_step_error(step, query.get("__path"), query.get("__err"));
    let (number, title, description, content) = match step {
        Some(SetupStep::PlatformAdmin) => (
            1,
            "Amministratore della piattaforma",
            "Account che amministra la piattaforma e i tenant.",
            view! { <PlatformAdminStep /> }.into_any(),
        ),
        Some(SetupStep::Tenant) => (
            2,
            "Tenant iniziale",
            "Primo tenant e il suo amministratore (ruolo tenant-admin).",
            view! { <TenantStep /> }.into_any(),
        ),
        Some(SetupStep::Config) => (
            3,
            "Configurazione di base",
            "Scrive la configurazione di Asterisk e ferma il servizio, che va riavviato.",
            view! { <ConfigStep outcome=outcome /> }.into_any(),
        ),
        None => (
            0,
            "Servizio non disponibile",
            "Il servizio non risponde in questo momento. Riprovare tra poco.",
            ().into_any(),
        ),
    };
    view! {
        <div class="flex min-h-svh flex-col">
            <div class="flex justify-end p-4">
                <ThemeToggle />
            </div>
            <main class="flex flex-1 items-start justify-center p-4 md:items-center">
                <Card class="w-full max-w-md">
                    <CardHeader>
                        <p class="text-sm font-semibold text-primary">
                            {PRODUCT_NAME}" · Configurazione iniziale"
                        </p>
                        {(number > 0)
                            .then(|| {
                                view! {
                                    <p class="text-xs text-muted-foreground" data-name="SetupStep">
                                        {format!("Passo {number} di 3")}
                                    </p>
                                }
                            })}
                        <CardTitle class="text-xl">{title}</CardTitle>
                        <CardDescription>{description}</CardDescription>
                    </CardHeader>
                    <CardContent>
                        <div class="flex flex-col gap-4">
                            {earlier_error
                                .map(|message| {
                                    view! {
                                        <Alert
                                            class="border-destructive/50 text-destructive"
                                            attr:role="alert"
                                        >
                                            <AlertDescription>{message}</AlertDescription>
                                        </Alert>
                                    }
                                })}
                            {content}
                        </div>
                    </CardContent>
                </Card>
            </main>
        </div>
    }
}

/// Server function del form di `step`.
fn step_function(step: Option<SetupStep>) -> Option<&'static str> {
    match step? {
        SetupStep::PlatformAdmin => Some("/setup/api/setup_create_platform_admin"),
        SetupStep::Tenant => Some("/setup/api/setup_create_tenant"),
        SetupStep::Config => Some("/setup/api/setup_save_config"),
    }
}

/// Errore (nell'URL, dopo un form senza JavaScript) di una server function
/// del wizard diversa da quella del passo mostrato, per esempio un passo già
/// completato inviato di nuovo: il form del passo corrente non lo mostrerebbe
/// (`ServerAction` legge solo gli errori del proprio percorso). Passa
/// dall'allowlist dei messaggi.
fn earlier_step_error(
    step: Option<SetupStep>,
    path: Option<String>,
    error: Option<String>,
) -> Option<String> {
    let (path, error) = (path?, error?);
    if !path.starts_with("/setup/api/") || Some(path.as_str()) == step_function(step) {
        return None;
    }
    let error = ServerFnUrlError::<ServerFnError>::decode_err(&error);
    Some(error_message(&error))
}

/// Passo 1.
#[component]
fn PlatformAdminStep() -> impl IntoView {
    let action = ServerAction::<SetupCreatePlatformAdmin>::new();
    let value = action.value();
    view! {
        <ActionForm action=action>
            <div class="flex flex-col gap-4">
                <AdminFields />
                <StepError value=value.into() />
                <Button class="w-full">"Crea amministratore della piattaforma"</Button>
            </div>
        </ActionForm>
    }
}

/// Passo 2.
#[component]
fn TenantStep() -> impl IntoView {
    let action = ServerAction::<SetupCreateTenant>::new();
    let value = action.value();
    view! {
        <ActionForm action=action>
            <div class="flex flex-col gap-4">
                <Field id="tenant_slug" label="Slug del tenant" autocomplete="off" />
                <Field id="tenant_name" label="Nome del tenant" autocomplete="organization" />
                <AdminFields />
                <StepError value=value.into() />
                <Button class="w-full">"Crea tenant e amministratore"</Button>
            </div>
        </ActionForm>
    }
}

/// Passo 3: il messaggio finale arriva dalla server function (con
/// JavaScript) o dall'URL (`esito`, dopo un form senza JavaScript).
#[component]
fn ConfigStep(outcome: Option<SetupOutcome>) -> impl IntoView {
    let action = ServerAction::<SetupSaveConfig>::new();
    let value = action.value();
    let done = move || match value.get() {
        Some(Ok(outcome)) => Some(outcome),
        Some(Err(_)) => None,
        None => outcome,
    };
    view! {
        <ActionForm action=action>
            <div class="flex flex-col gap-4">
                {move || {
                    done()
                        .map(|outcome| {
                            view! {
                                <Alert attr:role="status">
                                    <AlertDescription>{outcome.message()}</AlertDescription>
                                </Alert>
                            }
                        })
                }}
                <StepError value=Signal::derive(move || value.get().map(|result| result.map(|_| ())))
                />
                <Button class="w-full">"Scrivi configurazione di base"</Button>
            </div>
        </ActionForm>
    }
}

/// Campi dell'amministratore (passi 1 e 2), con i nomi degli argomenti
/// delle server function.
#[component]
fn AdminFields() -> impl IntoView {
    view! {
        <Field id="display_name" label="Nome visualizzato" autocomplete="name" />
        <Field id="username" label="Nome utente" autocomplete="username" />
        <div class="flex flex-col gap-2">
            <Label html_for="email">"Email (facoltativa)"</Label>
            <Input id="email" name="email" r#type=InputType::Email autocomplete="email" />
        </div>
        <div class="flex flex-col gap-2">
            <Label html_for="password">"Password (almeno 8 caratteri)"</Label>
            <Input
                id="password"
                name="password"
                r#type=InputType::Password
                autocomplete="new-password"
                required=true
            />
            <div class="flex gap-2">
                <Button
                    variant=ButtonVariant::Outline
                    size=ButtonSize::Sm
                    attr:r#type="button"
                    attr:onclick=RANDOM_PASSWORD_SCRIPT
                >
                    "Genera password casuale"
                </Button>
                <Button
                    variant=ButtonVariant::Outline
                    size=ButtonSize::Sm
                    attr:r#type="button"
                    attr:onclick=TOGGLE_PASSWORD_SCRIPT
                >
                    "Mostra/Nascondi"
                </Button>
            </div>
        </div>
    }
}

/// Campo di testo obbligatorio con etichetta.
#[component]
fn Field(id: &'static str, label: &'static str, autocomplete: &'static str) -> impl IntoView {
    view! {
        <div class="flex flex-col gap-2">
            <Label html_for=id>{label}</Label>
            <Input id=id name=id autocomplete=autocomplete required=true />
        </div>
    }
}

/// Errore dell'ultimo invio del passo, se c'è.
#[component]
fn StepError(value: Signal<Option<Result<(), ServerFnError>>>) -> impl IntoView {
    move || {
        value.get().and_then(Result::err).map(|error| {
            view! {
                <Alert class="border-destructive/50 text-destructive" attr:role="alert">
                    <AlertDescription>{error_message(&error)}</AlertDescription>
                </Alert>
            }
        })
    }
}
