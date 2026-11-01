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
use crate::components::ui::field::{Field, FieldGroup, FieldLabel};
use crate::components::ui::input::{Input, InputType};
use crate::components::ui::theme_toggle::ThemeToggle;
use crate::layout::PRODUCT_NAME;
use crate::server::{PlatformLogin, TenantLogin, error_message};
use icons::TreePine;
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
                <FieldGroup class="gap-4">
                    <input type="hidden" name="tenant" value=tenant />
                    <Credentials />
                    <LoginError value=value.into() />
                    <Button class="w-full">"Accedi"</Button>
                </FieldGroup>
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
                <FieldGroup class="gap-4">
                    <Credentials />
                    <LoginError value=value.into() />
                    <Button class="w-full">"Accedi"</Button>
                </FieldGroup>
            </ActionForm>
        </LoginLayout>
    }
}

/// Pagina centrata dal blocco `login03` del registro: sfondo `muted`, marchio
/// sopra la scheda, interruttore del tema nell'angolo. Usata anche dal wizard
/// di setup e dalle pagine d'errore. `wide` allarga la colonna per il wizard.
#[component]
pub fn AuthLayout(
    #[prop(optional)] wide: bool,
    #[prop(optional, into)] subtitle: Option<&'static str>,
    children: Children,
) -> impl IntoView {
    let width = if wide { "max-w-md" } else { "max-w-sm" };
    view! {
        <div class="relative flex min-h-svh flex-col items-center justify-center bg-muted p-6 md:p-10">
            <div class="absolute right-3 top-3">
                <ThemeToggle />
            </div>
            <div class=format!("flex w-full flex-col gap-6 {width}")>
                <a href="/" class="flex items-center gap-2 self-center font-medium">
                    // Abete a `size-5`: a `size-4` sembrava una campanella.
                    <span class="flex size-7 items-center justify-center rounded-md bg-primary text-primary-foreground">
                        <TreePine class="size-5" />
                    </span>
                    <span>{PRODUCT_NAME}</span>
                    {subtitle
                        .map(|text| {
                            view! { <span class="text-sm font-normal text-muted-foreground">"· "{text}</span> }
                        })}
                </a>
                {children()}
            </div>
        </div>
    }
}

/// Scheda di login centrata.
#[component]
fn LoginLayout(title: &'static str, description: String, children: Children) -> impl IntoView {
    view! {
        <AuthLayout>
            <Card>
                <CardHeader class="items-center text-center">
                    <CardTitle class="text-xl">{title}</CardTitle>
                    <CardDescription>{description}</CardDescription>
                </CardHeader>
                <CardContent>{children()}</CardContent>
            </Card>
        </AuthLayout>
    }
}

/// Campi "Nome utente" e "Password" (nomi uguali agli argomenti delle
/// server function).
#[component]
fn Credentials() -> impl IntoView {
    view! {
        <Field class="gap-2">
            <FieldLabel html_for="username">"Nome utente"</FieldLabel>
            <Input id="username" name="username" autocomplete="username" required=true />
        </Field>
        <Field class="gap-2">
            <FieldLabel html_for="password">"Password"</FieldLabel>
            <Input
                id="password"
                name="password"
                r#type=InputType::Password
                autocomplete="current-password"
                required=true
            />
        </Field>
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
