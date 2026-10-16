//! Tema chiaro e scuro: classe `.dark` su `<html>`, scelta salvata nel
//! browser (`localStorage`), altrimenti la preferenza di sistema
//! (`prefers-color-scheme`).
//!
//! Sia lo script iniziale sia l'interruttore sono JavaScript inline di una
//! riga, senza risorse esterne: funzionano anche prima che il WASM sia
//! caricato e nelle pagine d'errore, che non hanno idratazione.

use crate::components::ui::button::{Button, ButtonSize, ButtonVariant};
use leptos::prelude::*;

/// Chiave di `localStorage` con la scelta (`"scuro"` o `"chiaro"`).
pub const THEME_STORAGE_KEY: &str = "yggdrasil-tema";

/// Script dell'`<head>`: applica il tema prima del primo disegno, così la
/// pagina non lampeggia con il tema sbagliato. Senza `localStorage`
/// (bloccato, modalità privata) resta la preferenza di sistema.
pub const THEME_INIT_SCRIPT: &str = "try{var t=localStorage.getItem(\"yggdrasil-tema\");document.documentElement.classList.toggle(\"dark\",t?t===\"scuro\":matchMedia(\"(prefers-color-scheme: dark)\").matches)}catch(e){}";

/// Clic sull'interruttore: alterna `.dark` e salva la scelta.
pub const THEME_TOGGLE_SCRIPT: &str = "var d=document.documentElement.classList.toggle(\"dark\");try{localStorage.setItem(\"yggdrasil-tema\",d?\"scuro\":\"chiaro\")}catch(e){}";

/// `<script>` del tema per l'`<head>`. Il contenuto è passato come
/// `inner_html` perché il testo dei nodi verrebbe sottoposto a escape.
#[component]
pub fn ThemeScript() -> impl IntoView {
    view! { <script inner_html=THEME_INIT_SCRIPT></script> }
}

/// Pulsante che alterna tema chiaro e scuro (icona luna nel tema chiaro,
/// sole in quello scuro).
#[component]
pub fn ThemeToggle() -> impl IntoView {
    view! {
        <Button
            variant=ButtonVariant::Ghost
            size=ButtonSize::Icon
            attr:r#type="button"
            attr:aria-label="Cambia tema"
            attr:title="Cambia tema"
            attr:onclick=THEME_TOGGLE_SCRIPT
        >
            <MoonIcon />
            <SunIcon />
        </Button>
    }
}

// Icone luna e sole: stessi tracciati di `icons::Moon` e `icons::Sun`
// (crate `icons`, set Lucide), scritte qui senza l'attributo `xmlns` né il
// `<title>` in inglese del crate: l'SVG inline nell'HTML non ne ha bisogno e
// la pagina non contiene URL.

#[component]
fn MoonIcon() -> impl IntoView {
    view! {
        <svg
            class="dark:hidden"
            width="24"
            height="24"
            viewBox="0 0 24 24"
            fill="none"
            stroke="currentColor"
            stroke-width="2"
            stroke-linecap="round"
            stroke-linejoin="round"
            aria-hidden="true"
        >
            <path d="M12 3a6 6 0 0 0 9 9 9 9 0 1 1-9-9Z"></path>
        </svg>
    }
}

#[component]
fn SunIcon() -> impl IntoView {
    view! {
        <svg
            class="hidden dark:block"
            width="24"
            height="24"
            viewBox="0 0 24 24"
            fill="none"
            stroke="currentColor"
            stroke-width="2"
            stroke-linecap="round"
            stroke-linejoin="round"
            aria-hidden="true"
        >
            <circle cx="12" cy="12" r="4"></circle>
            <path d="M12 2v2"></path>
            <path d="M12 20v2"></path>
            <path d="m4.93 4.93 1.41 1.41"></path>
            <path d="m17.66 17.66 1.41 1.41"></path>
            <path d="M2 12h2"></path>
            <path d="M20 12h2"></path>
            <path d="m6.34 17.66-1.41 1.41"></path>
            <path d="m19.07 4.93-1.41 1.41"></path>
        </svg>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scripts_use_the_storage_key() {
        assert!(THEME_INIT_SCRIPT.contains(THEME_STORAGE_KEY));
        assert!(THEME_TOGGLE_SCRIPT.contains(THEME_STORAGE_KEY));
    }
}
