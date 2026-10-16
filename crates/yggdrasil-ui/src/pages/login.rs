//! Pagine di login del tenant (`/{tenant}/login`) e della piattaforma
//! (`/platform/login`).
//!
//! Il form è un `ActionForm`: con JavaScript chiama la server function dal
//! client; senza, è un normale `<form method="post">` verso la stessa
//! server function, che risponde con un redirect. Un errore torna alla
//! pagina nell'URL (`__err`) e `ServerAction` lo legge già nell'SSR.

use crate::components::ui::alert::{Alert, AlertDescription};
use crate::components::ui::button::Button;
use crate::components::ui::card::{Card, CardContent, CardDescription, CardHeader, CardTitle};
use crate::components::ui::input::{Input, InputType};
use crate::components::ui::label::Label;
use crate::layout::PRODUCT_NAME;
use crate::server::{PlatformLogin, TenantLogin, error_message};
use crate::theme_toggle::ThemeToggle;
use leptos::form::ActionForm;
use leptos::prelude::*;
use leptos_router::hooks::use_params_map;

/// Accesso degli utenti del tenant del percorso.
#[component]
pub fn TenantLoginPage() -> impl IntoView {
    let tenant = use_params_map()
        .read_untracked()
        .get("tenant")
        .unwrap_or_default();
    let action = ServerAction::<TenantLogin>::new();
    let value = action.value();
    view! {
        <LoginLayout title="Accedi" description=format!("Tenant {tenant}")>
            <ActionForm action=action>
                <div class="flex flex-col gap-4">
                    <input type="hidden" name="tenant" value=tenant />
                    <Credentials />
                    <LoginError value=value.into() />
                    <Button class="w-full">"Accedi"</Button>
                </div>
            </ActionForm>
        </LoginLayout>
    }
}

/// Accesso degli amministratori della piattaforma.
#[component]
pub fn PlatformLoginPage() -> impl IntoView {
    let action = ServerAction::<PlatformLogin>::new();
    let value = action.value();
    view! {
        <LoginLayout
            title="Accesso alla piattaforma"
            description="Amministrazione della piattaforma".to_string()
        >
            <ActionForm action=action>
                <div class="flex flex-col gap-4">
                    <Credentials />
                    <LoginError value=value.into() />
                    <Button class="w-full">"Accedi"</Button>
                </div>
            </ActionForm>
        </LoginLayout>
    }
}

/// Scheda di login centrata.
#[component]
fn LoginLayout(title: &'static str, description: String, children: Children) -> impl IntoView {
    view! {
        <div class="flex min-h-svh flex-col">
            <div class="flex justify-end p-4">
                <ThemeToggle />
            </div>
            <main class="flex flex-1 items-start justify-center p-4 md:items-center">
                <Card class="w-full max-w-sm">
                    <CardHeader>
                        <p class="text-sm font-semibold text-primary">{PRODUCT_NAME}</p>
                        <CardTitle class="text-xl">{title}</CardTitle>
                        <CardDescription>{description}</CardDescription>
                    </CardHeader>
                    <CardContent>{children()}</CardContent>
                </Card>
            </main>
        </div>
    }
}

/// Campi "Nome utente" e "Password" (nomi uguali agli argomenti delle
/// server function).
#[component]
fn Credentials() -> impl IntoView {
    view! {
        <div class="flex flex-col gap-2">
            <Label html_for="username">"Nome utente"</Label>
            <Input id="username" name="username" autocomplete="username" required=true />
        </div>
        <div class="flex flex-col gap-2">
            <Label html_for="password">"Password"</Label>
            <Input
                id="password"
                name="password"
                r#type=InputType::Password
                autocomplete="current-password"
                required=true
            />
        </div>
    }
}

/// Messaggio dell'ultimo tentativo fallito, se c'è.
#[component]
fn LoginError(value: Signal<Option<Result<(), ServerFnError>>>) -> impl IntoView {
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
