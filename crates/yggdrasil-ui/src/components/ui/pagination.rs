// yggdrasil: il registro Leptos serve per `pagination` un file di costanti; componente da GitHub rust-ui/ui, percorsi crate:: riscritti.
use icons::{ChevronLeft, ChevronRight, Ellipsis};
use leptos::prelude::*;
use leptos_ui::clx;
use leptos_ui::clx::IntoTailwindClass;
use strum::Display;
use tw_merge::*;

use crate::components::hooks::use_pagination::{PaginationContext, use_pagination};
use crate::components::ui::button::{ButtonClass, ButtonSize, ButtonVariant};

mod components {
    use super::*;
    clx! {PaginationNav, nav, "flex justify-center mx-auto w-full"}
    clx! {PaginationList, ul, "flex flex-row gap-1 items-center [&_li:nth-last-child(2):has(a[aria-current=page])~li:last-child]:opacity-0 [&_li:nth-last-child(2):has(a[aria-current=page])~li:last-child]:pointer-events-none"}
    clx! {PaginationItem, li, ""}
    clx! {EllipsisRoot, span, "flex justify-center items-center size-9"}
}

pub use components::*;

/* ========================================================== */
/*                    ✨ COMPONENTS ✨                        */
/* ========================================================== */

#[component]
pub fn Pagination(children: Children, #[prop(default = false.into(), into)] scroll: Signal<bool>) -> impl IntoView {
    let ctx = use_pagination();
    provide_context(ctx);
    provide_context(scroll);

    view! { <PaginationNav>{children()}</PaginationNav> }
}

/* ========================================================== */
/*                     ✨ FUNCTIONS ✨                        */
/* ========================================================== */

#[derive(Display)]
#[strum(serialize_all = "lowercase")]
pub enum PageDirection {
    Previous,
    Next,
}

// yggdrasil: collegamenti con rel="external" e senza navigazione nel client (`use_navigate`): le pagine leggono la query una volta e si ricaricano intere; etichette in italiano.
#[component]
pub fn PaginationNavButton(direction: PageDirection) -> impl IntoView {
    let ctx = expect_context::<PaginationContext>();

    let (href, is_disabled, icon, label) = match direction {
        PageDirection::Previous => {
            (ctx.prev_href, ctx.is_first_page, view! { <ChevronLeft /> }.into_any(), "Pagina precedente")
        }
        PageDirection::Next => {
            (ctx.next_href, Signal::derive(|| false), view! { <ChevronRight /> }.into_any(), "Pagina successiva")
        }
    };

    let button_class = ButtonClass { variant: ButtonVariant::Ghost, size: ButtonSize::Default };

    view! {
        <a
            href=href
            rel="external"
            class=button_class.with_class("")
            class:opacity-0=is_disabled
            class:pointer-events-none=is_disabled
            aria-hidden=move || is_disabled.get().then_some("true")
            tabindex=move || is_disabled.get().then_some("-1")
            aria-label=label
        >
            {icon}
        </a>
    }
}

#[component]
pub fn PaginationLink(page: u32, #[prop(into, optional)] class: String) -> impl IntoView {
    let ctx = expect_context::<PaginationContext>();

    let href = Signal::derive(move || ctx.page_href.run(page));
    let aria_current = move || ctx.aria_current.run(page);

    let button_class = ButtonClass { variant: ButtonVariant::Ghost, size: ButtonSize::Icon };

    let merged_class = button_class.with_class(tw_merge!(
        "aria-[current=page]:bg-primary aria-[current=page]:text-primary-foreground aria-[current=page]:hover:bg-primary/90",
        class
    ));

    view! {
        <a href=href rel="external" aria-current=aria_current class=merged_class>
            {page}
        </a>
    }
}

#[component]
pub fn PaginationEllipsis() -> impl IntoView {
    view! {
        <EllipsisRoot attr:aria-hidden="true">
            <Ellipsis class="size-4" />
            <span class="hidden">More pages</span>
        </EllipsisRoot>
    }
}
