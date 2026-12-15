//! Pagine delle rotte in uscita del tenant: elenco (Data Grid) nell'ordine di
//! valutazione con il riordino su/giù, la trasformazione in chiaro, l'avviso
//! sulle rotte il cui trunk non è attivo e la prova di un numero; pagina di
//! modifica con l'aiuto sulla sintassi dei pattern, la descrizione del
//! pattern, la scelta del trunk e, accanto, l'anteprima del numero che esce
//! sul trunk (calcolata nel browser con la regola del dialplan,
//! `crate::route_preview`).

use crate::components::ui::button::{Button, ButtonSize, ButtonVariant};
use crate::components::ui::card::{Card, CardSize};
use crate::components::ui::collapsible::{Collapsible, CollapsibleContent, CollapsibleTrigger};
use crate::components::ui::dialog::use_dialog_trigger_id;
use crate::components::ui::field::{Field, FieldDescription, FieldError, FieldLabel};
use crate::components::ui::input::{Input, InputType};
use crate::components::ui::select_native::SelectNative;
use crate::pages::extensions::EDIT_LAYOUT;
use crate::pages::manage::{
    DeleteCard, DetailItem, EditPageHeader, EmptyState, ErrorAlert, FORM_GRID, GridColumn,
    InfoNotice, ListGrid, Loading, NewButton, NoScriptNotice, ReadOnlyField, RowEditButton,
    SearchBox, SectionCard, SuccessNotice, TextField, field_error, general_error, matches_search,
    notice_identifier, shown_label, use_hydrated,
};
use crate::pages::outbound_rules::{FallbackCard, OutboundRuleChoices, OutboundRulesCard};
use crate::pages::record_option::{RecordKind, RecordOptionCard};
use crate::pages::route_rules::{rules_outcome, schedule_names};
use crate::pages::{PageHeader, TenantShell, path_param};
use crate::route_preview::{
    MAX_STRIP, describe_pattern, parse_strip, route_preview, transformation_label,
};
use crate::server::{
    AccessLevel, DestinationType, MOVE_DOWN, MOVE_UP, ManageError, OutboundFormOptions,
    OutboundRouteCreate, OutboundRouteDelete, OutboundRouteDetail, OutboundRouteList,
    OutboundRouteMove, OutboundRouteRow, OutboundRouteUpdate, OutboundRulesView, RouteTrunkState,
    TrunkOption, current_permissions, outbound_route_get, outbound_route_options,
    outbound_route_rules, outbound_routes_list, schedules_list,
};
use icons::{ArrowDown, ArrowUp, ChevronRight, PhoneOutgoing, TriangleAlert};
use leptos::form::ActionForm;
use leptos::prelude::*;
use leptos_router::hooks::use_query_map;
use std::sync::Arc;

/// Id del modulo di una rotta in uscita (il pulsante "Salva"
/// dell'intestazione lo invia da fuori).
const FORM: &str = "outbound-route-form";

/// Campi del modulo di una rotta in uscita.
const FIELDS: &[&str] = &[
    "name",
    "priority",
    "pattern",
    "strip",
    "prepend",
    "trunk",
    "caller_id",
];

pub const NAME_HINT: &str = "Un nome per riconoscerla, per esempio cellulari: lettere, cifre e _, al massimo 64 caratteri, e diverso da new. Non si potrà cambiare.";
pub const PATTERN_HINT: &str = "I numeri composti dagli interni che questa rotta prende: un numero esatto (per esempio 112) oppure _ seguito da cifre e simboli (per esempio _0X. per i numeri che iniziano con 0). Al massimo 40 caratteri.";
pub const STRIP_HINT: &str =
    "Quante cifre togliere all'inizio del numero composto prima di mandarlo al trunk (da 0 a 20).";
pub const PREPEND_HINT: &str = "Cifre da aggiungere all'inizio, dopo aver tolto quelle indicate sopra, per esempio +39 (cifre, +, * e #, al massimo 20).";
pub const PRIORITY_HINT: &str = "Le rotte si provano dalla priorità più bassa alla più alta: vince la prima il cui pattern prende il numero. Nell'elenco puoi anche riordinarle con le frecce.";
pub const CALLER_ID_HINT: &str = "Il numero presentato a chi riceve le chiamate di questa rotta, per esempio +390212345678 (cifre e +, al massimo 20). Vale se l'interno non ne ha uno suo; se vuoto vale quello del trunk.";

/// Numero di prova come lo comporrebbe un telefono: senza spazi e senza
/// i separatori che si scrivono per leggibilità (`- . / ( )`).
pub fn dialed_number(input: &str) -> String {
    input
        .chars()
        .filter(|c| !c.is_whitespace() && !"-./()".contains(*c))
        .collect()
}

/// Esito della prova di un numero sull'elenco delle rotte.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct NumberTest {
    /// Il numero è un interno o una coda del tenant: non passa dalle rotte
    /// (nel dialplan gli `exten` del context precedono gli `include`).
    pub local: Option<(DestinationType, String)>,
    /// La rotta che instrada il numero e il numero che esce sul trunk.
    pub route: Option<(String, String)>,
    /// Rotte che prenderebbero il numero ma sono saltate: il loro trunk non
    /// è attivo.
    pub skipped: Vec<String>,
}

/// Prova `number`: se è un interno o una coda del tenant (numeri noti solo
/// a chi li vede) non passa dalle rotte; altrimenti la prima rotta
/// (nell'ordine di valutazione) che lo prende e il cui trunk è attivo (o di
/// stato non noto) instrada. Le rotte con il trunk in attesa, rifiutato o
/// inesistente non sono nel dialplan: sono saltate.
pub fn test_number(
    routes: &[OutboundRouteRow],
    extensions: &[String],
    queues: &[String],
    number: &str,
) -> NumberTest {
    let mut result = NumberTest::default();
    if extensions.iter().any(|extension| extension == number) {
        result.local = Some((DestinationType::Extension, number.to_string()));
        return result;
    }
    if queues.iter().any(|queue| queue == number) {
        result.local = Some((DestinationType::Queue, number.to_string()));
        return result;
    }
    for route in routes {
        let Some(out) = route_preview(&route.pattern, route.strip, &route.prepend, number) else {
            continue;
        };
        match route.trunk_state {
            Some(state) if state != RouteTrunkState::Active => {
                result.skipped.push(route.name.clone());
            }
            _ => {
                result.route = Some((route.name.clone(), out));
                break;
            }
        }
    }
    result
}

/// Rotte che corrispondono alla ricerca (nome, pattern, trunk,
/// trasformazione, CallerID), nell'ordine di valutazione.
pub fn visible_outbound_routes(rows: &[OutboundRouteRow], query: &str) -> Vec<OutboundRouteRow> {
    rows.iter()
        .filter(|row| {
            let transformation = transformation_label(row.strip, &row.prepend);
            matches_search(
                query,
                &[
                    &row.name,
                    &row.pattern,
                    &row.trunk,
                    &transformation,
                    row.caller_id.as_deref().unwrap_or_default(),
                ],
            )
        })
        .cloned()
        .collect()
}

/// Avviso di una rotta il cui trunk non è attivo (Review Focus 4: la rotta
/// si salva ma non instrada).
#[component]
pub fn TrunkWarning(state: Option<RouteTrunkState>, #[prop(into)] trunk: String) -> impl IntoView {
    state
        .and_then(|state| state.warning(&trunk))
        .map(|warning| {
            view! {
                <p data-name="TrunkWarning" class="text-sm text-amber-700 dark:text-amber-400">
                    {warning}
                </p>
            }
        })
}

/// Avviso compatto nella cella di una griglia (una riga alta 40 px):
/// l'icona con il testo nel `title` e per i lettori di schermo.
#[component]
pub fn TrunkWarningIcon(
    state: Option<RouteTrunkState>,
    #[prop(into)] trunk: String,
) -> impl IntoView {
    state
        .and_then(|state| state.warning(&trunk))
        .map(|warning| {
            let title = warning.clone();
            view! {
                <span
                    data-name="TrunkWarning"
                    title=title
                    class="inline-flex shrink-0 text-amber-600 dark:text-amber-400"
                >
                    <TriangleAlert class="size-4" />
                    <span class="sr-only">{warning}</span>
                </span>
            }
        })
}

/// Trunk di una riga: collegamento alla sua pagina (con `Trunks: Lettura`)
/// e l'avviso se non è attivo.
pub fn trunk_cell(
    tenant: &str,
    trunk: &str,
    state: Option<RouteTrunkState>,
    link: bool,
) -> AnyView {
    let name = if link {
        let href = format!("/{tenant}/admin/trunks/{trunk}");
        view! {
            <a class="truncate font-mono underline-offset-4 hover:underline" href=href rel="external">
                {trunk.to_string()}
            </a>
        }
        .into_any()
    } else {
        view! { <span class="truncate font-mono">{trunk.to_string()}</span> }.into_any()
    };
    view! {
        <span class="inline-flex min-w-0 items-center gap-1.5">
            {name}
            <TrunkWarningIcon state=state trunk=trunk.to_string() />
        </span>
    }
    .into_any()
}

/// Riepilogo sopra la griglia delle rotte il cui trunk non è attivo.
pub fn inactive_trunks_notice(count: usize) -> Option<String> {
    match count {
        0 => None,
        1 => Some(
            "1 rotta usa un trunk non attivo: non instrada chiamate finché il trunk non è attivo."
                .to_string(),
        ),
        count => Some(format!(
            "{count} rotte usano un trunk non attivo: non instradano chiamate finché il trunk non è attivo."
        )),
    }
}

/// Il trunk della rotta non è attivo (in attesa, rifiutato o inesistente).
pub fn trunk_inactive(state: Option<RouteTrunkState>) -> bool {
    state.is_some_and(|state| state != RouteTrunkState::Active)
}

/// Elenco (`Routes: Elenco`) nell'ordine di valutazione.
///
/// La griglia si costruisce una volta: dopo uno spostamento cambiano solo le
/// righe, così le colonne fissate o nascoste restano come sono.
#[component]
pub fn OutboundRoutesPage() -> impl IntoView {
    let tenant = path_param("tenant");
    let can_write = current_permissions().routes >= AccessLevel::Scrittura;
    let query = use_query_map().read_untracked();
    let search = RwSignal::new(query.get("q").unwrap_or_default());
    let deleted = notice_identifier(query.get("eliminata"));
    let moves = ServerAction::<OutboundRouteMove>::new();
    // Dopo ogni spostamento l'elenco si rilegge (nuovo ordine).
    let data = {
        let tenant = tenant.clone();
        Resource::new(
            move || moves.version().get(),
            move |_| outbound_routes_list(tenant.clone()),
        )
    };
    // L'ultimo elenco letto: resta in pagina mentre si rilegge.
    let last_valid = RwSignal::new(None::<OutboundRouteList>);
    Effect::new(move |_| {
        if let Some(Ok(list)) = data.get() {
            last_valid.set(Some(list));
        }
    });
    let list = Signal::derive(move || match data.get() {
        Some(Ok(list)) => Some(list),
        _ => last_valid.get(),
    });
    let new_href = format!("/{tenant}/admin/outbound-routes/new");
    let actions = can_write.then(|| {
        view! { <NewButton href=new_href.clone() label="Nuova rotta in uscita" /> }.into_any()
    });
    let move_error = Signal::derive(move || moves.value().get().and_then(Result::err));
    let (error_tenant, move_tenant, grid_tenant) = (tenant.clone(), tenant.clone(), tenant);
    view! {
        <TenantShell>
            <div class="flex flex-col gap-3">
                <PageHeader
                    title="Rotte in uscita"
                    description="Quando un interno compone un numero esterno, il centralino prova le rotte dall'alto in basso: la prima il cui pattern prende il numero lo trasforma e lo manda sul suo trunk. Un numero che è un interno o una coda del centralino non passa dalle rotte."
                    actions=actions
                />
                {deleted.map(|name| view! { <SuccessNotice message=format!("Rotta {name} eliminata.") /> })}
                {move || move_error.get().map(|error| view! { <ErrorAlert error=error tenant=move_tenant.clone() /> })}
                <Transition fallback=Loading>
                    {move || {
                        data.get()
                            .and_then(Result::err)
                            .map(|error| view! { <ErrorAlert error=error tenant=error_tenant.clone() /> })
                    }}
                    <Show
                        when=move || list.with(|list| list.as_ref().is_some_and(|list| !list.rows.is_empty()))
                        fallback={
                            let new_href = new_href.clone();
                            move || {
                                let loaded = list.with(Option::is_some);
                                loaded.then(|| view! { <NoOutboundRoutes new_href=new_href.clone() can_write=can_write /> })
                            }
                        }
                    >
                        <OutboundGrid list=list search=search tenant=grid_tenant.clone() moves=moves />
                    </Show>
                </Transition>
            </div>
        </TenantShell>
    }
    .into_any()
}

/// Stato vuoto dell'elenco delle rotte in uscita.
#[component]
fn NoOutboundRoutes(new_href: String, can_write: bool) -> impl IntoView {
    let action = can_write
        .then(|| view! { <NewButton href=new_href label="Nuova rotta in uscita" /> }.into_any());
    let description = if can_write {
        "Crea la prima rotta per far uscire le chiamate verso l'esterno attraverso un trunk, per esempio _0X. per i numeri nazionali."
    } else {
        "Non ci sono ancora rotte in uscita. Chiedi a un amministratore di crearle."
    };
    view! {
        <EmptyState
            title="Nessuna rotta in uscita"
            description=description
            icon=view! { <PhoneOutgoing /> }.into_any()
            action=action
        />
    }
    .into_any()
}

/// Riga della griglia: la rotta con la sua posizione nell'ordine di
/// valutazione (da 1) su `total`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct OutboundGridRow {
    pub position: usize,
    pub total: usize,
    pub route: OutboundRouteRow,
}

/// Larghezza della colonna delle azioni con le frecce (tre pulsanti).
const MOVE_ACTIONS_WIDTH: u16 = 124;

/// Griglia delle rotte con ricerca, conteggio, avviso sui trunk non attivi,
/// frecce per riordinare (con `Scrittura`) e, sotto, la prova di un numero.
#[component]
pub fn OutboundGrid(
    list: Signal<Option<OutboundRouteList>>,
    search: RwSignal<String>,
    tenant: String,
    moves: ServerAction<OutboundRouteMove>,
) -> impl IntoView {
    let permissions = current_permissions();
    let can_write = permissions.routes >= AccessLevel::Scrittura;
    let can_read = permissions.routes >= AccessLevel::Lettura;
    let link_trunks = permissions.trunks >= AccessLevel::Lettura;
    let hydrated = use_hydrated();
    let pending = moves.pending();
    let all_rows = Signal::derive(move || {
        list.with(|list| {
            list.as_ref()
                .map(|list| list.rows.clone())
                .unwrap_or_default()
        })
    });
    let total = move || all_rows.with(Vec::len);
    let rows = Signal::derive(move || {
        let all = all_rows.get();
        let total = all.len();
        visible_outbound_routes(&all, &search.get())
            .into_iter()
            .map(|route| OutboundGridRow {
                position: all
                    .iter()
                    .position(|other| other.name == route.name)
                    .map(|index| index + 1)
                    .unwrap_or_default(),
                total,
                route,
            })
            .collect::<Vec<_>>()
    });
    let searching = move || !search.get().trim().is_empty();
    let shown = move || shown_label(rows.with(Vec::len), total(), "rotta", "rotte");
    let notice = move || {
        let count = all_rows.with(|rows| {
            rows.iter()
                .filter(|row| trunk_inactive(row.trunk_state))
                .count()
        });
        inactive_trunks_notice(count).map(|message| view! { <InfoNotice message=message /> })
    };
    let columns = vec![
        GridColumn::new("position", "#", 72)
            .pinned()
            .class("tabular-nums text-muted-foreground"),
        GridColumn::new("name", "Nome", 170)
            .primary()
            .pinned()
            .class("font-mono"),
        GridColumn::new("pattern", "Pattern", 150)
            .hideable()
            .class("font-mono"),
        GridColumn::new("transformation", "Trasformazione", 240)
            .grow()
            .hideable(),
        GridColumn::new("trunk", "Trunk", 190).hideable(),
        GridColumn::new("caller_id", "CallerID", 160)
            .hideable()
            .class("font-mono"),
    ];
    let cell = {
        let tenant = tenant.clone();
        Arc::new(move |row: &OutboundGridRow, column: &'static str| {
            let route = &row.route;
            match column {
                "position" => view! {
                    <span title=format!("Priorità {}", route.priority)>{row.position}</span>
                }
                .into_any(),
                "name" => route.name.clone().into_any(),
                "pattern" => {
                    let description = describe_pattern(&route.pattern).unwrap_or_default();
                    view! { <code title=description>{route.pattern.clone()}</code> }.into_any()
                }
                "transformation" => transformation_label(route.strip, &route.prepend).into_any(),
                "trunk" => trunk_cell(&tenant, &route.trunk, route.trunk_state, link_trunks),
                _ => route
                    .caller_id
                    .clone()
                    .unwrap_or_else(|| "—".to_string())
                    .into_any(),
            }
        })
    };
    let detail = {
        let tenant = tenant.clone();
        move |row: &OutboundGridRow| format!("/{tenant}/admin/outbound-routes/{}", row.route.name)
    };
    let row_href = {
        let detail = detail.clone();
        Arc::new(move |row: &OutboundGridRow| can_read.then(|| detail(row)))
    };
    let toolbar = move || {
        view! {
            <SearchBox search=search placeholder="Cerca per nome, pattern o trunk" />
            <span data-name="ListCount" class="text-sm text-muted-foreground">{shown}</span>
            {can_write
                .then(|| {
                    view! {
                        <span class="text-sm text-muted-foreground" class:hidden=move || !searching()>
                            "Cancella la ricerca per riordinare le rotte."
                        </span>
                    }
                })}
        }
    };
    let empty = move || {
        let query = search.get();
        view! {
            <div class="flex flex-col items-start gap-2">
                <span>{format!("Nessuna rotta corrisponde a «{}».", query.trim())}</span>
                <a
                    href="?"
                    class="font-medium text-foreground underline underline-offset-4"
                    on:click=move |event| {
                        event.prevent_default();
                        search.set(String::new());
                    }
                >
                    "Cancella la ricerca"
                </a>
            </div>
        }
    };
    let row_key = Arc::new(|row: &OutboundGridRow| row.route.name.clone());
    let grid = if can_write {
        let actions = Arc::new(move |row: &OutboundGridRow| {
            let disabled = Signal::derive(move || !hydrated.get() || pending.get() || searching());
            let (first, last) = (row.position <= 1, row.position >= row.total);
            view! {
                <div class="flex items-center gap-1">
                    <MoveButtons
                        tenant=tenant.clone()
                        name=row.route.name.clone()
                        first=first
                        last=last
                        disabled=disabled
                        moves=moves
                    />
                    <RowEditButton href=detail(row) />
                </div>
            }
            .into_any()
        });
        view! {
            <ListGrid
                label="Rotte in uscita"
                columns=columns
                rows=rows
                row_key=row_key
                cell=cell
                row_href=row_href
                actions=actions
                actions_width=MOVE_ACTIONS_WIDTH
                toolbar=toolbar
                empty=empty
            />
        }
        .into_any()
    } else if can_read {
        let actions = Arc::new(move |row: &OutboundGridRow| {
            view! { <RowEditButton href=detail(row) /> }.into_any()
        });
        view! {
            <ListGrid
                label="Rotte in uscita"
                columns=columns
                rows=rows
                row_key=row_key
                cell=cell
                row_href=row_href
                actions=actions
                toolbar=toolbar
                empty=empty
            />
        }
        .into_any()
    } else {
        view! {
            <ListGrid
                label="Rotte in uscita"
                columns=columns
                rows=rows
                row_key=row_key
                cell=cell
                row_href=row_href
                toolbar=toolbar
                empty=empty
            />
        }
        .into_any()
    };
    view! {
        <div class="flex flex-col gap-3">
            {notice}
            {grid}
            <NumberTester list=list />
        </div>
    }
    .into_any()
}

/// Pulsanti "su" e "giù" di una rotta.
#[component]
fn MoveButtons(
    tenant: String,
    name: String,
    first: bool,
    last: bool,
    disabled: Signal<bool>,
    moves: ServerAction<OutboundRouteMove>,
) -> impl IntoView {
    let up = {
        let (tenant, name) = (tenant.clone(), name.clone());
        move |_| {
            moves.dispatch(OutboundRouteMove {
                tenant: tenant.clone(),
                name: name.clone(),
                direction: MOVE_UP.to_string(),
            });
        }
    };
    let down = {
        let (tenant, name) = (tenant, name.clone());
        move |_| {
            moves.dispatch(OutboundRouteMove {
                tenant: tenant.clone(),
                name: name.clone(),
                direction: MOVE_DOWN.to_string(),
            });
        }
    };
    view! {
        <Button
            variant=ButtonVariant::Ghost
            size=ButtonSize::IconSm
            attr:r#type="button"
            attr:aria-label=format!("Sposta {name} più in alto")
            attr:title="Più in alto: provata prima"
            attr:disabled=move || first || disabled.get()
            on:click=up
        >
            <ArrowUp />
        </Button>
        <Button
            variant=ButtonVariant::Ghost
            size=ButtonSize::IconSm
            attr:r#type="button"
            attr:aria-label=format!("Sposta {name} più in basso")
            attr:title="Più in basso: provata dopo"
            attr:disabled=move || last || disabled.get()
            on:click=down
        >
            <ArrowDown />
        </Button>
    }
    .into_any()
}

/// "Prova un numero": quale rotta lo prende e che numero esce sul trunk.
/// Interni e code (numeri visibili all'utente) hanno la precedenza.
#[component]
fn NumberTester(list: Signal<Option<OutboundRouteList>>) -> impl IntoView {
    let number = RwSignal::new(String::new());
    let result = move || {
        let dialed = dialed_number(&number.get());
        if dialed.is_empty() {
            return view! {
                <p class="text-sm text-muted-foreground">
                    "Scrivi un numero come lo comporrebbe un interno, per esempio 0212345678: vedrai quale rotta lo prende e che numero esce sul trunk."
                </p>
            }
            .into_any();
        }
        let (test, rows) = list.with(|list| match list {
            Some(list) => (
                test_number(
                    &list.rows,
                    &list.extension_numbers,
                    &list.queue_numbers,
                    &dialed,
                ),
                list.rows.clone(),
            ),
            None => (NumberTest::default(), Vec::new()),
        });
        if let Some((kind, number)) = test.local {
            let what = match kind {
                DestinationType::Queue => "la coda",
                _ => "l'interno",
            };
            return view! {
                <p class="text-sm" data-name="NumberTestResult">
                    {format!(
                        "È {what} {number} del centralino: non passa dalle rotte e la chiamata resta interna.",
                    )}
                </p>
            }
            .into_any();
        }
        let skipped = (!test.skipped.is_empty()).then(|| {
            view! {
                <p class="text-sm text-amber-700 dark:text-amber-400">
                    {format!(
                        "Saltate perché il loro trunk non è attivo: {}.",
                        test.skipped.join(", "),
                    )}
                </p>
            }
        });
        let outcome = match test.route {
            Some((name, out)) => {
                let trunk = rows
                    .iter()
                    .find(|row| row.name == name)
                    .map(|row| row.trunk.clone())
                    .unwrap_or_default();
                if out.is_empty() {
                    return view! {
                        <p class="text-sm text-destructive" data-name="NumberTestResult">
                            "La prende la rotta "
                            <span class="font-mono font-medium">{name}</span>
                            ", ma non resta nessuna cifra da mandare sul trunk: la chiamata fallirebbe."
                        </p>
                    }
                    .into_any();
                }
                view! {
                    <p class="text-sm" data-name="NumberTestResult">
                        "La prende la rotta "
                        <span class="font-mono font-medium">{name}</span>
                        ": sul trunk "
                        <span class="font-mono">{trunk}</span>
                        " esce il numero "
                        <span class="font-mono font-medium">{out}</span>
                        "."
                    </p>
                }
                .into_any()
            }
            None => view! {
                <p class="text-sm text-destructive" data-name="NumberTestResult">
                    "Nessuna rotta prende questo numero: la chiamata non esce."
                </p>
            }
            .into_any(),
        };
        view! { {outcome} {skipped} }.into_any()
    };
    view! {
        <SectionCard
            title="Prova un numero"
            description="La prova segue la stessa regola del centralino. Gli interni e le code hanno la precedenza sulle rotte."
        >
            <div class="flex flex-col gap-3 sm:flex-row sm:items-start sm:gap-4">
                <div class="w-full sm:max-w-56">
                    <Input
                        id="number-test"
                        r#type=InputType::Tel
                        placeholder="0212345678"
                        autocomplete="off"
                        bind_value=number
                        attr:aria-label="Numero da provare"
                    />
                </div>
                <div class="flex min-h-9 flex-col justify-center gap-1">{result}</div>
            </div>
        </SectionCard>
    }
    .into_any()
}

/// Aiuto sulla sintassi dei pattern, con esempi, a richiesta
/// (`Collapsible`).
#[component]
pub fn PatternHelp() -> impl IntoView {
    let symbols: [(&str, &str); 7] = [
        ("X", "una cifra qualsiasi da 0 a 9"),
        ("Z", "una cifra da 1 a 9"),
        ("N", "una cifra da 2 a 9"),
        ("[15-7]", "una cifra fra quelle indicate: qui 1, 5, 6 o 7"),
        (".", "uno o più caratteri qualsiasi (va in fondo)"),
        ("!", "zero o più caratteri qualsiasi (va in fondo)"),
        ("-", "nessun effetto: serve solo a leggere meglio"),
    ];
    let examples: [(&str, &str); 6] = [
        ("_0X.", "numeri fissi nazionali (iniziano con 0)"),
        (
            "_3XXXXXXXXX",
            "cellulari italiani: 10 cifre che iniziano con 3",
        ),
        (
            "_00X.",
            "numeri internazionali (00 e il prefisso del paese)",
        ),
        (
            "_1XX",
            "numeri brevi di emergenza e servizio, come 112 o 118",
        ),
        ("_8[04]X.", "numeri verdi e a tariffa speciale (800, 840…)"),
        ("112", "esattamente il 112"),
    ];
    let list = |items: [(&'static str, &'static str); 7]| {
        items
            .into_iter()
            .map(|(symbol, meaning)| {
                view! {
                    <dt class="font-mono text-foreground">{symbol}</dt>
                    <dd>{meaning}</dd>
                }
            })
            .collect_view()
    };
    let examples = examples
        .into_iter()
        .map(|(pattern, meaning)| {
            view! {
                <dt class="font-mono text-foreground">{pattern}</dt>
                <dd>{meaning}</dd>
            }
        })
        .collect_view();
    view! {
        <div data-name="PatternHelp">
            <Collapsible class="text-xs text-muted-foreground">
                <CollapsibleTrigger class="inline-flex items-center gap-1 font-medium underline-offset-4 hover:underline data-[state=open]:[&_svg]:rotate-90 [&_svg]:size-3 [&_svg]:transition-transform">
                    <ChevronRight />
                    "Come si scrive un pattern"
                </CollapsibleTrigger>
                <CollapsibleContent>
                    <Card size=CardSize::Sm class="mt-2 grid gap-3 rounded-md p-3 shadow-none lg:grid-cols-2">
                        <div class="flex flex-col gap-2">
                            <p>
                                "Senza _ iniziale il pattern prende solo quel numero esatto. Con _ iniziale le cifre valgono per sé e questi simboli valgono per gruppi di cifre:"
                            </p>
                            <dl class="grid grid-cols-[auto_1fr] gap-x-4 gap-y-1">{list(symbols)}</dl>
                        </div>
                        <div class="flex flex-col gap-2">
                            <p>"Esempi:"</p>
                            <dl class="grid grid-cols-[auto_1fr] gap-x-4 gap-y-1">{examples}</dl>
                        </div>
                    </Card>
                </CollapsibleContent>
            </Collapsible>
        </div>
    }
    .into_any()
}

/// Esito dell'anteprima di una rotta su un numero di prova.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PreviewOutcome {
    /// Nessun numero di prova.
    NoNumber,
    /// Le cifre da togliere non sono un numero da 0 a [`MAX_STRIP`].
    InvalidStrip,
    /// Il pattern prende il numero (composto) ma non resta nessuna cifra.
    NothingLeft(String),
    /// Il pattern prende il numero: numero composto e numero sul trunk.
    Out(String, String),
    /// Il pattern non prende il numero composto.
    NoMatch(String),
}

/// Testi dell'anteprima (la pagina mette in evidenza i numeri fra i pezzi).
pub const PREVIEW_NO_NUMBER: &str =
    "Scrivi un numero di prova per vedere se la rotta lo prende e che numero esce sul trunk.";
pub const PREVIEW_TAKES: &str = "La rotta prende ";
pub const PREVIEW_NOTHING_LEFT: &str = ", ma non resta nessuna cifra da mandare sul trunk: la chiamata fallirebbe. Togli meno cifre o aggiungi un prefisso.";
pub const PREVIEW_OUT: &str = ": sul trunk esce ";
pub const PREVIEW_NO_MATCH: &str = "Il pattern non prende ";
pub const PREVIEW_LEFT_TO_OTHERS: &str = ": questa rotta lo lascia alle altre.";

/// Cifre da togliere non valide nell'anteprima.
pub fn preview_invalid_strip() -> String {
    format!("Le cifre da togliere devono essere un numero da 0 a {MAX_STRIP}.")
}

impl PreviewOutcome {
    /// L'esito in una riga di testo, con gli stessi pezzi della pagina.
    pub fn text(&self) -> String {
        match self {
            Self::NoNumber => PREVIEW_NO_NUMBER.to_string(),
            Self::InvalidStrip => preview_invalid_strip(),
            Self::NothingLeft(dialed) => format!("{PREVIEW_TAKES}{dialed}{PREVIEW_NOTHING_LEFT}"),
            Self::Out(dialed, out) => format!("{PREVIEW_TAKES}{dialed}{PREVIEW_OUT}{out}."),
            Self::NoMatch(dialed) => format!("{PREVIEW_NO_MATCH}{dialed}{PREVIEW_LEFT_TO_OTHERS}"),
        }
    }
}

/// Anteprima dai testi dei campi del modulo e dal numero di prova (come lo
/// scrive l'utente: [`dialed_number`] toglie spazi e separatori).
pub fn preview_outcome(pattern: &str, strip: &str, prepend: &str, number: &str) -> PreviewOutcome {
    let dialed = dialed_number(number);
    if dialed.is_empty() {
        return PreviewOutcome::NoNumber;
    }
    let Some(strip) = parse_strip(strip) else {
        return PreviewOutcome::InvalidStrip;
    };
    match route_preview(pattern, strip, prepend, &dialed) {
        Some(out) if out.is_empty() => PreviewOutcome::NothingLeft(dialed),
        Some(out) => PreviewOutcome::Out(dialed, out),
        None => PreviewOutcome::NoMatch(dialed),
    }
}

/// Anteprima: dato un numero di prova, se il pattern lo prende e quale
/// numero esce sul trunk (stessa regola del dialplan).
#[component]
pub fn RoutePreview(
    pattern: Signal<String>,
    strip: Signal<String>,
    prepend: Signal<String>,
) -> impl IntoView {
    let number = RwSignal::new(String::new());
    let result = move || match preview_outcome(
        &pattern.get(),
        &strip.get(),
        &prepend.get(),
        &number.get(),
    ) {
        PreviewOutcome::NoNumber => view! {
            <p class="text-sm text-muted-foreground">
                {PREVIEW_NO_NUMBER}
            </p>
        }
        .into_any(),
        PreviewOutcome::InvalidStrip => view! {
            <p class="text-sm text-destructive">
                {preview_invalid_strip()}
            </p>
        }
        .into_any(),
        PreviewOutcome::NothingLeft(dialed) => view! {
            <p class="text-sm text-destructive" data-name="PreviewResult">
                {PREVIEW_TAKES}
                <span class="font-mono">{dialed}</span>
                {PREVIEW_NOTHING_LEFT}
            </p>
        }
        .into_any(),
        PreviewOutcome::Out(dialed, out) => view! {
            <p class="text-sm" data-name="PreviewResult">
                {PREVIEW_TAKES}
                <span class="font-mono">{dialed}</span>
                {PREVIEW_OUT}
                <span class="font-mono font-medium">{out}</span>
                "."
            </p>
        }
        .into_any(),
        PreviewOutcome::NoMatch(dialed) => view! {
            <p class="text-sm text-muted-foreground" data-name="PreviewResult">
                {PREVIEW_NO_MATCH}
                <span class="font-mono">{dialed}</span>
                {PREVIEW_LEFT_TO_OTHERS}
            </p>
        }
        .into_any(),
    };
    view! {
        <div data-name="RoutePreview" class="flex flex-col gap-3">
            <Field class="gap-2">
                <FieldLabel html_for="route-preview-number">"Numero di prova"</FieldLabel>
                <Input
                    id="route-preview-number"
                    r#type=InputType::Tel
                    placeholder="0212345678"
                    autocomplete="off"
                    bind_value=number
                />
            </Field>
            <div aria-live="polite">{result}</div>
        </div>
    }
    .into_any()
}

/// Scheda dell'anteprima accanto al modulo (o ai dati in sola lettura):
/// la trasformazione in chiaro e la prova di un numero.
#[component]
fn PreviewCard(
    pattern: Signal<String>,
    strip: Signal<String>,
    prepend: Signal<String>,
) -> impl IntoView {
    let transformation = move || match parse_strip(&strip.get()) {
        Some(strip) => format!(
            "Trasformazione: {}.",
            transformation_label(strip, &prepend.get())
        ),
        None => {
            format!(
                "Trasformazione: le cifre da togliere devono essere un numero da 0 a {MAX_STRIP}."
            )
        }
    };
    view! {
        <SectionCard
            title="Anteprima"
            description="Con i valori del modulo, anche prima di salvare: se la rotta prende il numero e che numero esce sul trunk."
        >
            <div class="flex flex-col gap-3">
                <p data-name="Transformation" class="text-sm font-medium">
                    {transformation}
                </p>
                <RoutePreview pattern=pattern strip=strip prepend=prepend />
            </div>
        </SectionCard>
    }
    .into_any()
}

/// Trunk da proporre nel modulo e scelta iniziale. In modifica il trunk
/// attuale (`initial`) resta scelto anche se non esiste più: un'opzione lo
/// segnala invece di cambiarlo in silenzio. Senza trunk attuale la scelta è
/// il primo trunk attivo, altrimenti il primo.
pub fn trunk_choices(mut trunks: Vec<TrunkOption>, initial: &str) -> (Vec<TrunkOption>, String) {
    if !initial.is_empty() && !trunks.iter().any(|trunk| trunk.name == initial) {
        trunks.insert(
            0,
            TrunkOption {
                name: initial.to_string(),
                display_name: String::new(),
                state: RouteTrunkState::Missing,
            },
        );
    }
    let chosen = if trunks.iter().any(|trunk| trunk.name == initial) {
        initial.to_string()
    } else {
        trunks
            .iter()
            .find(|trunk| trunk.state == RouteTrunkState::Active)
            .or(trunks.first())
            .map(|trunk| trunk.name.clone())
            .unwrap_or_default()
    };
    (trunks, chosen)
}

/// Trunk della rotta: `SelectNative` con lo stato di ciascuno e l'avviso
/// se quello scelto non è attivo; senza permesso sui trunk un campo di
/// testo.
#[component]
pub fn TrunkField(
    trunks: Option<Vec<TrunkOption>>,
    /// Trunk attuale (in modifica) o vuoto.
    initial: String,
    #[prop(into)] tenant: String,
    error: Signal<Option<ManageError>>,
) -> impl IntoView {
    let Some(trunks) = trunks else {
        return view! {
            <TextField
                name="trunk"
                label="Trunk"
                required=true
                value=initial
                pattern="[A-Za-z0-9_]{1,64}"
                maxlength=64
                hint="Non hai accesso all'elenco dei trunk: scrivi il nome del trunk da usare (te lo dice chi gestisce i trunk)."
                error=error
            />
        }
        .into_any();
    };
    let message = move || field_error(error.get(), "trunk");
    let invalid = move || if message().is_some() { "true" } else { "false" };
    let (trunks, initial) = trunk_choices(trunks, &initial);
    if trunks.is_empty() {
        let href = format!("/{tenant}/admin/trunks/new");
        return view! {
            <Field class="gap-2" attr:data-invalid=invalid>
                <FieldLabel>"Trunk"</FieldLabel>
                <input type="hidden" name="trunk" value="" />
                <p class="text-sm text-muted-foreground">
                    "Non ci sono trunk: "
                    <a class="underline underline-offset-4" href=href rel="external">
                        "aggiungi prima un trunk"
                    </a>
                    "."
                </p>
                {move || message().map(|message| view! { <FieldError>{message}</FieldError> })}
            </Field>
        }
        .into_any();
    }
    let selected = RwSignal::new(initial.clone());
    let trunks = StoredValue::new(trunks);
    let options = trunks.with_value(|trunks| {
        trunks
            .iter()
            .map(|trunk| {
                view! {
                    <option value=trunk.name.clone() selected=trunk.name == initial>
                        {trunk.label()}
                    </option>
                }
            })
            .collect_view()
    });
    let warning = move || {
        let name = selected.get();
        let state = trunks.with_value(|trunks| {
            trunks
                .iter()
                .find(|trunk| trunk.name == name)
                .map(|trunk| trunk.state)
        });
        state.and_then(|state| state.warning(&name)).map(|warning| {
            view! {
                <p data-name="TrunkWarning" class="text-xs text-amber-700 dark:text-amber-400">
                    {warning}
                    " La rotta si può salvare comunque: instraderà quando il trunk sarà attivo."
                </p>
            }
        })
    };
    let change = Callback::new(move |event: leptos::ev::Event| {
        selected.set(event_target_value(&event));
    });
    view! {
        <Field class="gap-2" attr:data-invalid=invalid>
            <FieldLabel html_for="field-trunk">"Trunk"</FieldLabel>
            <SelectNative id="field-trunk" name="trunk" value=selected.read_only() on_change=change>
                {options}
            </SelectNative>
            <FieldDescription class="text-xs">
                "Il trunk da cui escono le chiamate prese da questa rotta."
            </FieldDescription>
            {warning}
            {move || message().map(|message| view! { <FieldError>{message}</FieldError> })}
        </Field>
    }
    .into_any()
}

/// Valori iniziali del modulo di una rotta in uscita.
#[derive(Debug, Clone, PartialEq, Eq)]
struct RouteValues {
    name: String,
    priority: u32,
    pattern: String,
    strip: u8,
    prepend: String,
    trunk: String,
    caller_id: String,
}

/// Valori del modulo che l'anteprima segue mentre si scrive.
#[derive(Clone, Copy)]
struct PreviewInputs {
    pattern: RwSignal<String>,
    strip: RwSignal<String>,
    prepend: RwSignal<String>,
}

impl PreviewInputs {
    fn new(values: &RouteValues) -> Self {
        Self {
            pattern: RwSignal::new(values.pattern.clone()),
            strip: RwSignal::new(values.strip.to_string()),
            prepend: RwSignal::new(values.prepend.clone()),
        }
    }
}

/// Campi del modulo di una rotta in uscita, nella griglia a due colonne,
/// con la descrizione del pattern che si aggiorna mentre si scrive.
#[component]
fn OutboundFields(
    values: RouteValues,
    inputs: PreviewInputs,
    trunks: Option<Vec<TrunkOption>>,
    editing: bool,
    tenant: String,
    error: Signal<Option<ManageError>>,
) -> impl IntoView {
    let PreviewInputs {
        pattern,
        strip,
        prepend,
    } = inputs;
    let name = if editing {
        view! {
            <input type="hidden" name="name" value=values.name.clone() />
            <ReadOnlyField
                label="Nome"
                value=values.name.clone()
                hint="Il nome non si può cambiare: per un nome diverso crea una nuova rotta."
            />
        }
        .into_any()
    } else {
        view! {
            <TextField
                name="name"
                label="Nome"
                required=true
                autofocus=true
                pattern="[A-Za-z0-9_]{1,64}"
                maxlength=64
                placeholder="cellulari"
                hint=NAME_HINT
                error=error
            />
        }
        .into_any()
    };
    let description = move || {
        let pattern = pattern.get();
        if pattern.trim().is_empty() {
            return String::new();
        }
        describe_pattern(&pattern)
            .map(|text| format!("Prende: {text}"))
            .unwrap_or_else(|| "Pattern incompleto: controlla le parentesi quadre.".to_string())
    };
    view! {
        {name}
        <TextField
            name="priority"
            label="Priorità"
            required=true
            input_type=InputType::Number
            min="0"
            value=values.priority.to_string()
            hint=PRIORITY_HINT
            error=error
        />
        <div class="flex flex-col gap-2 md:col-span-2">
            <TextField
                name="pattern"
                label="Pattern"
                required=true
                value=values.pattern
                maxlength=40
                placeholder="_0X."
                hint=PATTERN_HINT
                bind=pattern
                error=error
            />
            <p data-name="PatternDescription" class="text-sm font-medium empty:hidden">
                {description}
            </p>
            <PatternHelp />
        </div>
        <TextField
            name="strip"
            label="Cifre da togliere"
            required=true
            input_type=InputType::Number
            min="0"
            max="20"
            value=values.strip.to_string()
            hint=STRIP_HINT
            bind=strip
            error=error
        />
        <TextField
            name="prepend"
            label="Prefisso da aggiungere"
            value=values.prepend
            pattern="[0-9+*#]{0,20}"
            maxlength=20
            placeholder="+39"
            hint=PREPEND_HINT
            bind=prepend
            error=error
        />
        <TrunkField trunks=trunks initial=values.trunk tenant=tenant error=error />
        <TextField
            name="caller_id"
            label="CallerID"
            value=values.caller_id
            pattern="[0-9+]{1,20}"
            maxlength=20
            placeholder="+390212345678"
            hint=CALLER_ID_HINT
            error=error
        />
    }
    .into_any()
}

/// Colonna di destra della pagina di una rotta (sotto il modulo sugli
/// schermi stretti); su quelli larghi resta in vista scorrendo il modulo.
const SIDE_COLUMN: &str =
    "flex flex-col gap-3 xl:sticky xl:top-16 xl:col-start-2 xl:row-span-2 xl:row-start-1";

/// Creazione (`Routes: Scrittura`); riuscita, porta al dettaglio.
#[component]
pub fn OutboundRouteNewPage() -> impl IntoView {
    let tenant = path_param("tenant");
    let options = {
        let tenant = tenant.clone();
        Resource::new(|| (), move |_| outbound_route_options(tenant.clone()))
    };
    view! {
        <TenantShell>
            <div class="flex flex-col gap-3">
                <Suspense fallback=Loading>
                    {move || {
                        let tenant = tenant.clone();
                        Suspend::new(async move {
                            match options.await {
                                Ok(options) => {
                                    view! { <OutboundRouteNewForm options=options tenant=tenant /> }.into_any()
                                }
                                Err(error) => {
                                    view! {
                                        <PageHeader title="Nuova rotta in uscita" />
                                        <ErrorAlert error=error tenant=tenant />
                                    }
                                        .into_any()
                                }
                            }
                        })
                    }}
                </Suspense>
            </div>
        </TenantShell>
    }
    .into_any()
}

/// Pagina "Nuova rotta in uscita": intestazione con Salva e Annulla, il
/// modulo e, accanto, l'anteprima.
#[component]
pub fn OutboundRouteNewForm(options: OutboundFormOptions, tenant: String) -> impl IntoView {
    let create = ServerAction::<OutboundRouteCreate>::new();
    let hydrated = use_hydrated();
    let error = Signal::derive(move || create.value().get().and_then(Result::err));
    let list_href = format!("/{tenant}/admin/outbound-routes");
    let alert_tenant = tenant.clone();
    let values = RouteValues {
        name: String::new(),
        priority: options.next_priority,
        pattern: String::new(),
        strip: 0,
        prepend: String::new(),
        trunk: String::new(),
        caller_id: String::new(),
    };
    let inputs = PreviewInputs::new(&values);
    view! {
        <EditPageHeader
            title="Nuova rotta in uscita"
            form=FORM
            cancel_href=list_href
            pending=create.pending()
            disabled=Signal::derive(move || !hydrated.get())
        />
        <NoScriptNotice />
        <div class=EDIT_LAYOUT>
            <ActionForm action=create attr:id=FORM>
                <SectionCard
                    title="Dati della rotta"
                    description="La nuova rotta va in fondo all'elenco: le rotte prima di lei restano provate prima."
                >
                    <div class=FORM_GRID>
                        <input type="hidden" name="tenant" value=tenant.clone() />
                        {move || {
                            general_error(error.get(), FIELDS)
                                .map(|error| {
                                    view! {
                                        <div class="md:col-span-2">
                                            <ErrorAlert error=error tenant=alert_tenant.clone() />
                                        </div>
                                    }
                                })
                        }}
                        <OutboundFields
                            values=values
                            inputs=inputs
                            trunks=options.trunks
                            editing=false
                            tenant=tenant
                            error=error
                        />
                    </div>
                </SectionCard>
            </ActionForm>
            <div class=SIDE_COLUMN>
                <PreviewCard pattern=inputs.pattern.into() strip=inputs.strip.into() prepend=inputs.prepend.into() />
            </div>
        </div>
    }
    .into_any()
}

/// Dettaglio e modifica (`Routes: Lettura`; modifica ed eliminazione
/// richiedono `Scrittura`).
#[component]
pub fn OutboundRouteDetailPage() -> impl IntoView {
    let tenant = path_param("tenant");
    let name = path_param("name");
    let can_write = current_permissions().routes >= AccessLevel::Scrittura;
    let query = use_query_map().read_untracked();
    let notice = if query.get("creata").is_some() {
        Some("Rotta creata.")
    } else if query.get("salvata").is_some() {
        Some("Modifiche salvate.")
    } else if query.get("regole").is_some() {
        Some("Regole salvate.")
    } else if query.get("ordine").is_some() {
        Some("Ordine delle regole salvato.")
    } else if query.get("gruppo").is_some() {
        Some("Gruppo «altrimenti» salvato.")
    } else {
        None
    };
    let title = format!("Rotta in uscita {name}");
    let detail = {
        let (tenant, name) = (tenant.clone(), name.clone());
        Resource::new(
            || (),
            move |_| outbound_route_get(tenant.clone(), name.clone()),
        )
    };
    let options = can_write.then(|| {
        let tenant = tenant.clone();
        Resource::new(|| (), move |_| outbound_route_options(tenant.clone()))
    });
    let rules = {
        let (tenant, name) = (tenant.clone(), name.clone());
        Resource::new(
            || (),
            move |_| outbound_route_rules(tenant.clone(), name.clone()),
        )
    };
    let schedules = can_write.then(|| {
        let tenant = tenant.clone();
        Resource::new(|| (), move |_| schedules_list(tenant.clone()))
    });
    view! {
        <TenantShell>
            <div class="flex flex-col gap-3">
                <Suspense fallback=Loading>
                    {move || {
                        let tenant = tenant.clone();
                        let name = name.clone();
                        let title = title.clone();
                        Suspend::new(async move {
                            let detail = detail.await;
                            let options = match options {
                                Some(options) => Some(options.await),
                                None => None,
                            };
                            let rules = rules_outcome(rules.await);
                            let schedules = match schedules {
                                Some(schedules) => schedule_names(schedules.await),
                                None => None,
                            };
                            match detail {
                                Ok(Some(detail)) => {
                                    view! {
                                        <OutboundRouteEditor
                                            detail=detail
                                            options=options
                                            tenant=tenant
                                            notice=notice
                                            rules=rules
                                            schedules=schedules
                                        />
                                    }
                                        .into_any()
                                }
                                Ok(None) => {
                                    view! {
                                        <PageHeader title=title />
                                        <EmptyState
                                            title="Rotta inesistente"
                                            description=format!(
                                                "La rotta {name} non esiste: potrebbe essere stata eliminata.",
                                            )
                                        />
                                    }
                                        .into_any()
                                }
                                Err(error) => {
                                    view! {
                                        <PageHeader title=title />
                                        <ErrorAlert error=error tenant=tenant />
                                    }
                                        .into_any()
                                }
                            }
                        })
                    }}
                </Suspense>
            </div>
        </TenantShell>
    }
    .into_any()
}

/// Pagina di una rotta esistente: con `Scrittura` "Modifica rotta in uscita
/// …" con Salva e Annulla in alto, il modulo e l'eliminazione a sinistra,
/// l'anteprima a destra; senza, gli stessi dati in sola lettura con
/// l'anteprima.
#[component]
pub fn OutboundRouteEditor(
    detail: OutboundRouteDetail,
    /// Opzioni del modulo: `Some` solo con `Scrittura`.
    options: Option<Result<OutboundFormOptions, ManageError>>,
    tenant: String,
    /// Esito dall'URL (creata, salvata, regole, ordine o gruppo salvati).
    #[prop(optional_no_strip)]
    notice: Option<&'static str>,
    /// Regole e gruppo «altrimenti» (`outbound_route_rules`); senza, le
    /// schede non compaiono.
    #[prop(optional_no_strip)]
    rules: Option<Result<OutboundRulesView, ManageError>>,
    /// Orari da scegliere nelle regole: solo con `Scrittura`.
    #[prop(optional_no_strip)]
    schedules: Option<Vec<String>>,
) -> impl IntoView {
    let route = detail.route.clone();
    let routing_cards = move |choices: Option<OutboundRuleChoices>,
                              tenant: String,
                              route: String| {
        rules.map(|rules| match rules {
            Ok(rules) => {
                let trunks = choices.as_ref().map(|choices| choices.trunks.clone());
                view! {
                    <FallbackCard fallback=rules.fallback.clone() route=route.clone() tenant=tenant.clone() choices=trunks />
                    <OutboundRulesCard rules=rules route=route tenant=tenant choices=choices />
                }
                .into_any()
            }
            Err(error) => view! { <ErrorAlert error=error tenant=tenant /> }.into_any(),
        })
    };
    let name = route.name.clone();
    let position = format!(
        "Posizione {} di {} nell'ordine di valutazione (priorità {}).",
        detail.position, detail.total, route.priority
    );
    let notice = notice.map(|message| view! { <SuccessNotice message=message /> });
    let warning = view! { <TrunkWarning state=route.trunk_state trunk=route.trunk.clone() /> };
    let options = match options {
        Some(Ok(options)) => options,
        other => {
            let error = other.and_then(Result::err);
            let pattern = Signal::stored(route.pattern.clone());
            let strip = Signal::stored(route.strip.to_string());
            let prepend = Signal::stored(route.prepend.clone());
            return view! {
                <PageHeader title=format!("Rotta in uscita {name}") description=position />
                {notice}
                {error.map(|error| view! { <ErrorAlert error=error tenant=tenant.clone() /> })}
                {warning}
                <div class=EDIT_LAYOUT>
                    <OutboundReadCard route=route />
                    <div class=SIDE_COLUMN>
                        <PreviewCard pattern=pattern strip=strip prepend=prepend />
                    </div>
                    <div class="flex flex-col gap-3 xl:col-start-1">
                        {routing_cards(None, tenant.clone(), name.clone())}
                        <RecordOptionCard kind=RecordKind::OutboundRoute tenant=tenant name=name can_write=false />
                    </div>
                </div>
            }
            .into_any();
        }
    };
    let choices = schedules.map(|schedules| OutboundRuleChoices {
        schedules,
        trunks: options.trunks.clone(),
    });
    let routing_cards = routing_cards(choices, tenant.clone(), name.clone());
    let update = ServerAction::<OutboundRouteUpdate>::new();
    let hydrated = use_hydrated();
    let error = Signal::derive(move || update.value().get().and_then(Result::err));
    let alert_tenant = tenant.clone();
    let values = RouteValues {
        name: route.name.clone(),
        priority: route.priority,
        pattern: route.pattern.clone(),
        strip: route.strip,
        prepend: route.prepend.clone(),
        trunk: route.trunk.clone(),
        caller_id: route.caller_id.unwrap_or_default(),
    };
    let inputs = PreviewInputs::new(&values);
    let (form_tenant, fields_tenant) = (tenant.clone(), tenant.clone());
    view! {
        <EditPageHeader
            title=format!("Modifica rotta in uscita {name}")
            subtitle=Signal::stored(position)
            form=FORM
            cancel_href=format!("/{tenant}/admin/outbound-routes")
            pending=update.pending()
            disabled=Signal::derive(move || !hydrated.get())
        />
        {notice}
        {warning}
        <div class=EDIT_LAYOUT>
            <ActionForm action=update attr:id=FORM>
                <SectionCard title="Dati della rotta" description="Le modifiche valgono dopo il salvataggio, dalla prossima chiamata.">
                    <div class=FORM_GRID>
                        <input type="hidden" name="tenant" value=form_tenant />
                        {move || {
                            general_error(error.get(), FIELDS)
                                .map(|error| {
                                    view! {
                                        <div class="md:col-span-2">
                                            <ErrorAlert error=error tenant=alert_tenant.clone() />
                                        </div>
                                    }
                                })
                        }}
                        <OutboundFields
                            values=values
                            inputs=inputs
                            trunks=options.trunks
                            editing=true
                            tenant=fields_tenant
                            error=error
                        />
                    </div>
                </SectionCard>
                <NoScriptNotice />
            </ActionForm>
            <div class=SIDE_COLUMN>
                <PreviewCard pattern=inputs.pattern.into() strip=inputs.strip.into() prepend=inputs.prepend.into() />
            </div>
            <div class="flex flex-col gap-3 xl:col-start-1">
                {routing_cards}
                <RecordOptionCard kind=RecordKind::OutboundRoute tenant=tenant.clone() name=name.clone() can_write=true />
                <OutboundDeleteCard name=name tenant=tenant />
            </div>
        </div>
    }
    .into_any()
}

/// Rotta in sola lettura.
#[component]
fn OutboundReadCard(route: OutboundRouteRow) -> impl IntoView {
    let description = describe_pattern(&route.pattern).unwrap_or_default();
    view! {
        <SectionCard title="Dati della rotta">
            <dl class="grid gap-3 sm:grid-cols-2">
                <DetailItem label="Pattern">
                    <code class="font-mono">{route.pattern.clone()}</code>
                    <span class="block text-xs text-muted-foreground">{description}</span>
                </DetailItem>
                <DetailItem label="Trasformazione">{transformation_label(route.strip, &route.prepend)}</DetailItem>
                <DetailItem label="Trunk">
                    <span class="font-mono">{route.trunk.clone()}</span>
                </DetailItem>
                <DetailItem label="CallerID">
                    <span class="font-mono">{route.caller_id.clone().unwrap_or_else(|| "—".to_string())}</span>
                </DetailItem>
            </dl>
        </SectionCard>
    }
    .into_any()
}

/// Conseguenze dell'eliminazione di una rotta in uscita.
pub const DELETE_DESCRIPTION: &str = "I numeri presi da questa rotta passeranno alle rotte successive; se nessuna li prende, le chiamate non usciranno.";

/// Eliminazione con conferma (una rotta non è mai bloccata).
#[component]
fn OutboundDeleteCard(name: String, tenant: String) -> impl IntoView {
    let delete = ServerAction::<OutboundRouteDelete>::new();
    let hydrated = use_hydrated();
    let pending = delete.pending();
    let error = Signal::derive(move || delete.value().get().and_then(Result::err));
    let confirm = {
        let (tenant, name) = (tenant.clone(), name.clone());
        move || {
            view! {
                <ActionForm action=delete>
                    <input type="hidden" name="tenant" value=tenant />
                    <input type="hidden" name="name" value=name />
                    <Button
                        variant=ButtonVariant::Destructive
                        attr:r#type="submit"
                        attr:data-dialog-close=use_dialog_trigger_id()
                        attr:disabled=move || !hydrated.get() || pending.get()
                    >
                        "Elimina rotta"
                    </Button>
                </ActionForm>
            }
        }
    };
    view! {
        <DeleteCard
            title="Elimina rotta"
            description=DELETE_DESCRIPTION
            question=format!("Eliminare la rotta {name}?")
            blockers=Vec::new()
            link_routes=false
            tenant=tenant
            subject="la rotta"
            confirm=confirm
            error=error
        />
    }
    .into_any()
}
