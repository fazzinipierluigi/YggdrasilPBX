//! Pagine d'errore: 403 ("Accesso negato"), 404 ("Pagina non trovata"),
//! 503 ("Servizio non disponibile").
//!
//! Il server le risponde come documenti statici ([`forbidden_document`],
//! [`not_found_document`], [`unavailable_document`]): stessa `<head>` della
//! shell (CSS e script del tema) e stessi componenti, ma senza gli script di
//! idratazione. Il WASM idraterebbe [`crate::App`], che per l'URL della
//! richiesta renderizzerebbe un'altra pagina (per esempio quella protetta
//! che la guardia ha appena rifiutato). [`NotFound`] è anche il fallback
//! delle route di Leptos, per la navigazione nel client.

use crate::components::ui::button::{ButtonClass, ButtonSize, ButtonVariant};
use crate::components::ui::empty::{
    Empty, EmptyContent, EmptyDescription, EmptyHeader, EmptyMedia, EmptyMediaVariant, EmptyTitle,
};
use crate::layout::{HeadCommon, PRODUCT_NAME};
use crate::pages::login::AuthLayout;
use icons::{FileQuestion, ServerOff, ShieldX};
use leptos::prelude::*;
use tw_merge::IntoTailwindClass;

/// Icona del tipo di errore.
#[derive(Debug, Clone, Copy)]
enum ErrorIcon {
    Forbidden,
    NotFound,
    Unavailable,
}

/// `Empty` centrato (blocco `login03` per l'impaginazione) con icona, titolo
/// e spiegazione dell'errore e un collegamento (con l'aspetto del `Button`,
/// che fuori dal `Router` non può avere `href`) verso la pagina iniziale.
/// Contenuto statico: nessun dettaglio della richiesta né dell'errore.
#[component]
fn ErrorCard(icon: ErrorIcon, title: &'static str, message: &'static str) -> impl IntoView {
    let icon = match icon {
        ErrorIcon::Forbidden => view! { <ShieldX /> }.into_any(),
        ErrorIcon::NotFound => view! { <FileQuestion /> }.into_any(),
        ErrorIcon::Unavailable => view! { <ServerOff /> }.into_any(),
    };
    view! {
        <AuthLayout wide=true>
            <Empty class="border-solid bg-card">
                <EmptyHeader>
                    <EmptyMedia variant=EmptyMediaVariant::Icon>{icon}</EmptyMedia>
                    <EmptyTitle>{title}</EmptyTitle>
                    <EmptyDescription>{message}</EmptyDescription>
                </EmptyHeader>
                <EmptyContent>
                    <a href="/" class=ButtonClass { variant: ButtonVariant::default(), size: ButtonSize::default() }.to_class()>
                        "Torna alla pagina iniziale"
                    </a>
                </EmptyContent>
            </Empty>
        </AuthLayout>
    }
}

/// Pagina 404.
#[component]
pub fn NotFound() -> impl IntoView {
    view! {
        <ErrorCard
            icon=ErrorIcon::NotFound
            title="Pagina non trovata"
            message="L'indirizzo richiesto non corrisponde a nessuna pagina."
        />
    }
}

/// Pagina 403.
#[component]
pub fn Forbidden() -> impl IntoView {
    view! { <ErrorCard icon=ErrorIcon::Forbidden title="Accesso negato" message="Non hai il permesso di vedere questa pagina." /> }
}

/// Pagina 503.
#[component]
pub fn Unavailable() -> impl IntoView {
    view! {
        <ErrorCard
            icon=ErrorIcon::Unavailable
            title="Servizio non disponibile"
            message="Il servizio non risponde in questo momento. Riprovare tra poco."
        />
    }
}

/// Documento HTML completo di una pagina d'errore, senza idratazione.
fn error_document(title: &'static str, content: AnyView) -> impl IntoView {
    view! {
        <!DOCTYPE html>
        <html lang="it">
            <head>
                <HeadCommon />
                <title>{title}" · "{PRODUCT_NAME}</title>
            </head>
            <body>{content}</body>
        </html>
    }
}

/// Pagina 403 ("Accesso negato"), risposta dalla guardia delle pagine.
pub fn forbidden_document() -> impl IntoView {
    error_document("Accesso negato", view! { <Forbidden /> }.into_any())
}

/// Pagina 404 ("Pagina non trovata"), risposta dal fallback del server.
pub fn not_found_document() -> impl IntoView {
    error_document("Pagina non trovata", view! { <NotFound /> }.into_any())
}

/// Pagina 503 ("Servizio non disponibile"), risposta dalla guardia quando
/// MongoDB non risponde.
pub fn unavailable_document() -> impl IntoView {
    error_document(
        "Servizio non disponibile",
        view! { <Unavailable /> }.into_any(),
    )
}
