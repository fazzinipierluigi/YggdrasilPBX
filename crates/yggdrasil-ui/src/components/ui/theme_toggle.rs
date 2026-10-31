use icons::SvgIcon;
use leptos::prelude::*;

// yggdrasil: senza `use_theme_mode` (contesto `ThemeMode`, chiave `darkmode`): le
// pagine d'errore sono documenti senza idratazione e il tema vive in
// `crate::theme_toggle` (chiave `yggdrasil-tema`, classe `dark` su <html>, script
// inline). Il pulsante esegue quello script; lo stato dell'animazione segue la
// classe `dark` di <html> invece di `.switch`.
use crate::theme_toggle::THEME_TOGGLE_SCRIPT;

#[component]
pub fn ThemeToggle() -> impl IntoView {
    view! {
        <style>
            {"
            .theme__toggle_transition {
            -webkit-tap-highlight-color: transparent;
            }
            .theme__toggle_transition svg path {
            transform-origin: center;
            transition: all .6s ease;
            transform: translate3d(0,0,0);
            backface-visibility: hidden;
            }
            .theme__toggle_transition svg path.sun {
            transform: scale(.4) rotate(60deg);
            opacity: 0;
            }
            .theme__toggle_transition svg path.moon {
            opacity: 1;
            }
            .dark .theme__toggle_transition svg path.sun {
            transform: scale(1) rotate(0);
            opacity: 1;
            }
            .dark .theme__toggle_transition svg path.moon {
            transform: scale(.4) rotate(-60deg);
            opacity: 0;
            }
            "}
        </style>

        <button
            type="button"
            aria-label="Cambia tema"
            title="Cambia tema"
            class="theme__toggle_transition inline-flex size-9 items-center justify-center rounded-md hover:bg-accent hover:cursor-pointer"
            onclick=THEME_TOGGLE_SCRIPT
        >
            <SvgIcon class="size-5">
                <path
                    d="M12 1.75V3.25M12 20.75V22.25M1.75 12H3.25M20.75 12H22.25M4.75216 4.75216L5.81282 5.81282M18.1872 18.1872L19.2478 19.2478M4.75216 19.2478L5.81282 18.1872M18.1872 5.81282L19.2478 4.75216M16.25 12C16.25 14.3472 14.3472 16.25 12 16.25C9.65279 16.25 7.75 14.3472 7.75 12C7.75 9.65279 9.65279 7.75 12 7.75C14.3472 7.75 16.25 9.65279 16.25 12Z"
                    stroke="currentColor"
                    stroke-width="1.5"
                    stroke-linecap="round"
                    class="sun text-neutral-300"
                />
                <path
                    d="M2.75 12C2.75 17.1086 6.89137 21.25 12 21.25C16.7154 21.25 20.6068 17.7216 21.1778 13.161C20.1198 13.8498 18.8566 14.25 17.5 14.25C13.7721 14.25 10.75 11.2279 10.75 7.5C10.75 5.66012 11.4861 3.99217 12.6799 2.77461C12.4554 2.7583 12.2287 2.75 12 2.75C6.89137 2.75 2.75 6.89137 2.75 12Z"
                    stroke="currentColor"
                    stroke-width="1.5"
                    stroke-linejoin="round"
                    class="moon text-neutral-700"
                />
            </SvgIcon>
        </button>
    }
}
