//! Tema chiaro e scuro: classe `.dark` su `<html>`, scelta salvata nel
//! browser (`localStorage`), altrimenti la preferenza di sistema
//! (`prefers-color-scheme`).
//!
//! Sia lo script iniziale sia l'interruttore sono JavaScript inline di una
//! riga, senza risorse esterne: funzionano anche prima che il WASM sia
//! caricato e nelle pagine d'errore, che non hanno idratazione.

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scripts_use_the_storage_key() {
        assert!(THEME_INIT_SCRIPT.contains(THEME_STORAGE_KEY));
        assert!(THEME_TOGGLE_SCRIPT.contains(THEME_STORAGE_KEY));
    }
}
