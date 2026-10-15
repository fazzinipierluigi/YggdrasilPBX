//! Componente radice e documento HTML completo servito dall'SSR.

use leptos::prelude::*;
use leptos_meta::{MetaTags, Title, provide_meta_context};
use leptos_router::StaticSegment;
use leptos_router::components::{Route, Router, Routes};

/// Documento HTML completo per l'SSR: `<head>` con gli script di idratazione,
/// il foglio di stile del sito e i meta di `leptos_meta`; `<body>` con [`App`].
///
/// Il foglio di stile è un `<link>` scritto qui e non il componente
/// `Stylesheet` di `leptos_meta`: quest'ultimo compare nell'HTML solo quando
/// l'integrazione con Axum raccoglie i meta (`ServerMetaContext`), mentre il
/// CSS deve esserci in ogni documento. Il markup è lo stesso (`id="leptos"`,
/// usato da cargo-leptos per ricaricare il CSS).
pub fn shell(options: LeptosOptions) -> impl IntoView {
    #[cfg(feature = "ssr")]
    ensure_request_url();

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

/// Il `Router` lato server legge l'URL della richiesta dal contesto
/// (`RequestUrl`, fornito da `leptos_axum`) e senza di esso va in panic.
/// Se il contesto manca (rendering fuori da una richiesta, per esempio nei
/// test) si usa la radice `/` invece di interrompere il processo.
#[cfg(feature = "ssr")]
fn ensure_request_url() {
    use leptos_router::location::RequestUrl;

    if use_context::<RequestUrl>().is_none() {
        provide_context(RequestUrl::default());
    }
}

/// Componente radice: meta della pagina e instradamento.
#[component]
pub fn App() -> impl IntoView {
    provide_meta_context();

    view! {
        <Title text="Yggdrasil PBX"/>
        <Router>
            <main>
                <Routes fallback=|| "Pagina non trovata.".into_view()>
                    <Route path=StaticSegment("") view=Home/>
                </Routes>
            </main>
        </Router>
    }
}

/// Pagina iniziale provvisoria.
#[component]
fn Home() -> impl IntoView {
    view! { <h1 class="text-2xl font-semibold text-primary">"Yggdrasil PBX"</h1> }
}
