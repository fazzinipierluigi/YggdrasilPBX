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

use crate::components::ui::card::{Card, CardContent, CardDescription, CardHeader, CardTitle};
use crate::layout::{HeadCommon, PRODUCT_NAME};
use crate::theme_toggle::ThemeToggle;
use leptos::prelude::*;

/// Scheda centrata con titolo e spiegazione dell'errore e un collegamento
/// alla pagina iniziale. Contenuto statico: nessun dettaglio della richiesta
/// né dell'errore.
#[component]
pub fn ErrorCard(title: &'static str, message: &'static str) -> impl IntoView {
    view! {
        <div class="flex min-h-svh flex-col">
            <div class="flex justify-end p-4">
                <ThemeToggle />
            </div>
            <main class="flex flex-1 items-start justify-center p-4 md:items-center">
                <Card class="w-full max-w-md">
                    <CardHeader>
                        <p class="text-sm font-semibold text-primary">{PRODUCT_NAME}</p>
                        <CardTitle class="text-xl">{title}</CardTitle>
                        <CardDescription>{message}</CardDescription>
                    </CardHeader>
                    <CardContent>
                        <a class="text-sm font-medium text-primary underline-offset-4 hover:underline" href="/">
                            "Torna alla pagina iniziale"
                        </a>
                    </CardContent>
                </Card>
            </main>
        </div>
    }
}

/// Pagina 404.
#[component]
pub fn NotFound() -> impl IntoView {
    view! {
        <ErrorCard
            title="Pagina non trovata"
            message="L'indirizzo richiesto non corrisponde a nessuna pagina."
        />
    }
}

/// Pagina 403.
#[component]
pub fn Forbidden() -> impl IntoView {
    view! { <ErrorCard title="Accesso negato" message="Non hai il permesso di vedere questa pagina." /> }
}

/// Pagina 503.
#[component]
pub fn Unavailable() -> impl IntoView {
    view! {
        <ErrorCard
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
