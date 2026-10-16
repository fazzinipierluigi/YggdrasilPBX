//! Componente radice e documento HTML completo servito dall'SSR.

use leptos::prelude::*;
use leptos_meta::{MetaTags, Title, provide_meta_context};
use leptos_router::components::{Route, Router, Routes};
use leptos_router::path;

/// Documento HTML completo per l'SSR: `<head>` con gli script di idratazione,
/// il foglio di stile del sito e i meta di `leptos_meta`; `<body>` con [`App`].
///
/// Il foglio di stile è un `<link>` scritto qui e non il componente
/// `Stylesheet` di `leptos_meta`: quest'ultimo compare nell'HTML solo quando
/// l'integrazione con Axum raccoglie i meta (`ServerMetaContext`), mentre il
/// CSS deve esserci in ogni documento. Il markup è lo stesso (`id="leptos"`,
/// usato da cargo-leptos per ricaricare il CSS).
///
/// Il `Router` lato server legge l'URL della richiesta dal contesto
/// (`RequestUrl`), fornito da `leptos_axum` per ogni richiesta servita da
/// `yggdrasil_server::ui::router`; chi renderizza la shell fuori da lì (i
/// test) deve fornirlo.
pub fn shell(options: LeptosOptions) -> impl IntoView {
    view! {
        <!DOCTYPE html>
        <html lang="it">
            <head>
                <meta charset="utf-8"/>
                <meta name="viewport" content="width=device-width, initial-scale=1"/>
                <link id="leptos" rel="stylesheet" href="/pkg/yggdrasil.css"/>
                <AutoReload options=options.clone()/>
                <HydrationScripts options/>
                <MetaTags/>
            </head>
            <body>
                <App/>
            </body>
        </html>
    }
}

/// Componente radice: meta della pagina e instradamento.
///
/// Ogni percorso ha una voce in `yggdrasil_server::ui_auth::UI_PAGES` con il
/// suo accesso (pubblico, sessione di piattaforma o permesso del tenant): un
/// test del server fallisce se ne manca una. Le pagine di piattaforma
/// precedono quelle con `:tenant`, così `/platform/` non è letto come un
/// tenant (lo slug `platform` è comunque riservato).
///
/// Scheletro: titolo e poco altro; il contenuto vero arriva con il guscio, il
/// login e la dashboard.
#[component]
pub fn App() -> impl IntoView {
    provide_meta_context();

    view! {
        <Title text="Yggdrasil PBX"/>
        <Router>
            <header>
                <p class="text-sm font-semibold text-primary">"Yggdrasil PBX"</p>
            </header>
            <main>
                <Routes fallback=NotFound>
                    <Route path=path!("/platform/login") view=PlatformLogin/>
                    <Route path=path!("/platform/") view=PlatformDashboard/>
                    <Route path=path!("/:tenant/login") view=TenantLogin/>
                    <Route path=path!("/:tenant/") view=TenantDashboard/>
                </Routes>
            </main>
        </Router>
    }
}

/// Dashboard del tenant (richiede `Stato: Lettura`).
#[component]
fn TenantDashboard() -> impl IntoView {
    view! { <h1 class="text-2xl font-semibold">"Dashboard"</h1> }
}

/// Accesso degli utenti del tenant.
#[component]
fn TenantLogin() -> impl IntoView {
    view! { <h1 class="text-2xl font-semibold">"Accedi"</h1> }
}

/// Dashboard della piattaforma (richiede la sessione di piattaforma).
#[component]
fn PlatformDashboard() -> impl IntoView {
    view! { <h1 class="text-2xl font-semibold">"Piattaforma"</h1> }
}

/// Accesso degli amministratori della piattaforma.
#[component]
fn PlatformLogin() -> impl IntoView {
    view! { <h1 class="text-2xl font-semibold">"Accesso alla piattaforma"</h1> }
}

/// Pagina 404.
#[component]
pub fn NotFound() -> impl IntoView {
    view! { <h1 class="text-2xl font-semibold">"Pagina non trovata"</h1> }
}

/// Contenuto della pagina 403.
#[component]
pub fn Forbidden() -> impl IntoView {
    view! {
        <h1 class="text-2xl font-semibold">"Accesso negato"</h1>
        <p>"Non hai il permesso di vedere questa pagina."</p>
    }
}

/// Contenuto della pagina 503.
#[component]
pub fn Unavailable() -> impl IntoView {
    view! {
        <h1 class="text-2xl font-semibold">"Servizio non disponibile"</h1>
        <p>"Il servizio non risponde in questo momento. Riprovare tra poco."</p>
    }
}

/// Documento HTML completo per le risposte d'errore della guardia e del
/// fallback del server (403, 404, 503): stessa `<head>` di [`shell`] (foglio
/// di stile del sito), senza gli script di idratazione. Il WASM idraterebbe
/// [`App`], che per l'URL della richiesta renderizzerebbe un'altra pagina.
/// Contenuto statico: nessun dettaglio della richiesta né dell'errore.
fn error_document(title: &'static str, content: AnyView) -> impl IntoView {
    view! {
        <!DOCTYPE html>
        <html lang="it">
            <head>
                <meta charset="utf-8"/>
                <meta name="viewport" content="width=device-width, initial-scale=1"/>
                <link id="leptos" rel="stylesheet" href="/pkg/yggdrasil.css"/>
                <title>{title}" · Yggdrasil PBX"</title>
            </head>
            <body>
                <header>
                    <p class="text-sm font-semibold text-primary">"Yggdrasil PBX"</p>
                </header>
                <main>{content}</main>
            </body>
        </html>
    }
}

/// Pagina 403 ("Accesso negato"), risposta dalla guardia delle pagine.
pub fn forbidden_document() -> impl IntoView {
    error_document("Accesso negato", view! { <Forbidden/> }.into_any())
}

/// Pagina 404 ("Pagina non trovata"), risposta dal fallback del server.
pub fn not_found_document() -> impl IntoView {
    error_document("Pagina non trovata", view! { <NotFound/> }.into_any())
}

/// Pagina 503 ("Servizio non disponibile"), risposta dalla guardia quando
/// MongoDB non risponde.
pub fn unavailable_document() -> impl IntoView {
    error_document(
        "Servizio non disponibile",
        view! { <Unavailable/> }.into_any(),
    )
}
