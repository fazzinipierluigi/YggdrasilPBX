//! Guscio delle pagine: `<head>` comune e layout delle pagine autenticate
//! (sidebar, barra superiore con utente, tema e logout).

use crate::components::ui::sidenav::{
    Sidenav, SidenavCollapsible, SidenavContent, SidenavGroup, SidenavGroupContent, SidenavHeader,
    SidenavInset, SidenavLink, SidenavMenu, SidenavMenuItem,
};
use crate::server::CurrentUser;
use crate::theme_toggle::{ThemeScript, ThemeToggle};
use leptos::prelude::*;

/// Nome del prodotto, mostrato in ogni pagina.
pub const PRODUCT_NAME: &str = "Yggdrasil PBX";

/// Contenuto comune dell'`<head>`: codifica, viewport, foglio di stile del
/// sito e script del tema. Usato dalla shell e dai documenti d'errore.
///
/// Il foglio di stile è un `<link>` scritto qui e non il componente
/// `Stylesheet` di `leptos_meta`: quest'ultimo compare nell'HTML solo quando
/// l'integrazione con Axum raccoglie i meta (`ServerMetaContext`), mentre il
/// CSS deve esserci in ogni documento. Il markup è lo stesso (`id="leptos"`).
#[component]
pub fn HeadCommon() -> impl IntoView {
    view! {
        <meta charset="utf-8" />
        <meta name="viewport" content="width=device-width, initial-scale=1" />
        <link id="leptos" rel="stylesheet" href="/pkg/yggdrasil.css" />
        <ThemeScript />
    }
}

/// Nome dell'utente della richiesta ([`CurrentUser`], messo nel contesto dal
/// server dopo la guardia). Calcolato sul server e serializzato nella pagina
/// per l'idratazione: il client non ha il contesto della richiesta.
fn current_user_name() -> Option<String> {
    SharedValue::new(|| use_context::<CurrentUser>().map(|user| user.name)).into_inner()
}

/// Layout delle pagine autenticate: sidebar con la voce `nav_label` verso
/// `home`, barra superiore con nome utente, interruttore del tema e il form
/// di logout `logout`, contenuto della pagina.
///
/// I collegamenti sono `rel="external"`: la navigazione ricarica la pagina
/// dal server, così ogni pagina protetta passa sempre dalla guardia.
#[component]
pub fn AppShell(
    #[prop(into)] home: String,
    nav_label: &'static str,
    logout: AnyView,
    children: Children,
) -> impl IntoView {
    let user = current_user_name();
    view! {
        // Non `SidenavWrapper`: registra un ascoltatore di tastiera su
        // `window` anche durante l'SSR, dove wasm-bindgen non è implementato
        // e il panic interromperebbe il processo. Queste sono le sue classi.
        <div class="group/sidenav-wrapper flex min-h-svh w-full" data-name="SidenavWrapper">
            <Sidenav data_collapsible=SidenavCollapsible::None class="hidden md:flex border-r">
                <SidenavHeader>
                    <span class="px-2 py-1 text-sm font-semibold text-primary">{PRODUCT_NAME}</span>
                </SidenavHeader>
                <SidenavContent>
                    <SidenavGroup>
                        <SidenavGroupContent>
                            <SidenavMenu>
                                <SidenavMenuItem>
                                    <SidenavLink href=home attr:rel="external">
                                        {nav_label}
                                    </SidenavLink>
                                </SidenavMenuItem>
                            </SidenavMenu>
                        </SidenavGroupContent>
                    </SidenavGroup>
                </SidenavContent>
            </Sidenav>
            <SidenavInset>
                <header class="flex h-14 items-center gap-2 border-b px-4">
                    <span class="text-sm font-semibold text-primary md:hidden">{PRODUCT_NAME}</span>
                    <div class="ml-auto flex items-center gap-2">
                        {user
                            .map(|name| {
                                view! {
                                    <span class="text-sm text-muted-foreground" data-name="CurrentUser">
                                        {name}
                                    </span>
                                }
                            })}
                        <ThemeToggle />
                        {logout}
                    </div>
                </header>
                <main class="flex-1 p-6">{children()}</main>
            </SidenavInset>
        </div>
    }
}
