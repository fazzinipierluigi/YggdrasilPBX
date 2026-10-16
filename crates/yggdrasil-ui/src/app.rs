//! Componente radice e documento HTML completo servito dall'SSR.

use crate::layout::HeadCommon;
use crate::pages::errors::NotFound;
use crate::pages::login::{PlatformLoginPage, TenantLoginPage};
use crate::pages::setup::SetupPage;
use crate::pages::{PlatformDashboard, TenantDashboard};
use leptos::prelude::*;
use leptos_meta::{MetaTags, Title, provide_meta_context};
use leptos_router::components::{Route, Router, Routes};
use leptos_router::path;

/// Documento HTML completo per l'SSR: `<head>` comune ([`HeadCommon`]: CSS
/// del sito e script del tema), script di idratazione e meta di
/// `leptos_meta`; `<body>` con [`App`].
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
                <HeadCommon />
                <AutoReload options=options.clone() />
                <HydrationScripts options />
                <MetaTags />
            </head>
            <body>
                <App />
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
/// tenant (lo slug `platform` è comunque riservato). `/setup` è il wizard di
/// primo avvio, servito solo in modalità setup.
#[component]
pub fn App() -> impl IntoView {
    provide_meta_context();

    view! {
        <Title text="Yggdrasil PBX" />
        <Router>
            <Routes fallback=NotFound>
                <Route path=path!("/setup") view=SetupPage />
                <Route path=path!("/platform/login") view=PlatformLoginPage />
                <Route path=path!("/platform/") view=PlatformDashboard />
                <Route path=path!("/:tenant/login") view=TenantLoginPage />
                <Route path=path!("/:tenant/") view=TenantDashboard />
            </Routes>
        </Router>
    }
}
