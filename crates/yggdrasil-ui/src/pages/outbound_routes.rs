//! Pagine delle rotte in uscita del tenant: elenco nell'ordine di
//! valutazione con il riordino su/giù, la trasformazione in chiaro, l'avviso
//! sulle rotte il cui trunk non è attivo e la prova di un numero; modulo con
//! l'aiuto sulla sintassi dei pattern, la descrizione del pattern, la scelta
//! del trunk e l'anteprima del numero che esce sul trunk (calcolata nel
//! browser con la regola del dialplan, `crate::route_preview`).

use crate::components::ui::button::{Button, ButtonSize, ButtonVariant};
use crate::components::ui::card::{Card, CardContent, CardDescription, CardHeader, CardTitle};
use crate::components::ui::dialog::use_dialog_trigger_id;
use crate::components::ui::input::{Input, InputType};
use crate::components::ui::label::Label;
use crate::components::ui::table::{
    Table, TableBody, TableCell, TableHead, TableHeader, TableRow, TableWrapper,
};
use crate::pages::manage::{
    BackLink, DeleteCard, DetailItem, EmptyState, ErrorAlert, Loading, NATIVE_SELECT_CLASS,
    NoScriptNotice, ReadOnlyField, SearchBox, SuccessNotice, TextField, detail_link, field_error,
    general_error, matches_search, notice_identifier, shown_label, use_hydrated,
};
use crate::pages::{PageHeader, TenantShell, path_param};
use crate::route_preview::{
    MAX_STRIP, describe_pattern, parse_strip, route_preview, transformation_label,
};
use crate::server::{
    AccessLevel, DestinationType, MOVE_DOWN, MOVE_UP, ManageError, OutboundFormOptions,
    OutboundRouteCreate, OutboundRouteDelete, OutboundRouteDetail, OutboundRouteList,
    OutboundRouteMove, OutboundRouteRow, OutboundRouteUpdate, RouteTrunkState, TrunkOption,
    current_permissions, outbound_route_get, outbound_route_options, outbound_routes_list,
};
use leptos::form::ActionForm;
use leptos::prelude::*;
use leptos_router::hooks::use_query_map;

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
                <p data-name="TrunkWarning" class="text-xs text-amber-700 dark:text-amber-400">
                    {warning}
                </p>
            }
        })
}

/// Elenco (`Routes: Elenco`) nell'ordine di valutazione.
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
    let new_href = format!("/{tenant}/admin/outbound-routes/new");
    let actions = can_write.then(|| {
        view! {
            <Button href=new_href.clone() attr:rel="external">
                "Nuova rotta in uscita"
            </Button>
        }
        .into_any()
    });
    let table_tenant = tenant.clone();
    let move_error = Signal::derive(move || moves.value().get().and_then(Result::err));
    view! {
        <TenantShell>
            <div class="flex flex-col gap-6">
                <PageHeader title="Rotte in uscita" actions=actions />
                <p class="max-w-prose text-sm text-muted-foreground">
                    "Quando un interno compone un numero esterno, il centralino prova le rotte dall'alto in basso: la prima il cui pattern prende il numero lo trasforma e lo manda sul suo trunk. Un numero che è un interno o una coda del centralino non passa dalle rotte."
                </p>
                {deleted.map(|name| view! { <SuccessNotice message=format!("Rotta {name} eliminata.") /> })}
                <SearchBox search=search placeholder="Cerca per nome, pattern o trunk" />
                {
                    let tenant = tenant.clone();
                    move || move_error.get().map(|error| view! { <ErrorAlert error=error tenant=tenant.clone() /> })
                }
                <Transition fallback=Loading>
                    {move || {
                        let tenant = table_tenant.clone();
                        let new_href = new_href.clone();
                        data.get()
                            .map(|outcome| match outcome {
                                Ok(list) => {
                                    view! {
                                        <OutboundTable
                                            list=list
                                            search=search
                                            tenant=tenant
                                            new_href=new_href
                                            can_write=can_write
                                            moves=moves
                                        />
                                    }
                                        .into_any()
                                }
                                Err(error) => view! { <ErrorAlert error=error tenant=tenant /> }.into_any(),
                            })
                    }}
                </Transition>
            </div>
        </TenantShell>
    }
    .into_any()
}

/// Tabella delle rotte (o lo stato vuoto) e prova di un numero.
#[component]
fn OutboundTable(
    list: OutboundRouteList,
    search: RwSignal<String>,
    tenant: String,
    new_href: String,
    can_write: bool,
    moves: ServerAction<OutboundRouteMove>,
) -> impl IntoView {
    let total = list.rows.len();
    if total == 0 {
        let action = can_write.then(|| {
            view! {
                <Button href=new_href attr:rel="external">
                    "Nuova rotta in uscita"
                </Button>
            }
            .into_any()
        });
        let description = if can_write {
            "Crea la prima rotta per far uscire le chiamate verso l'esterno attraverso un trunk, per esempio _0X. per i numeri nazionali."
        } else {
            "Non ci sono ancora rotte in uscita. Chiedi a un amministratore di crearle."
        };
        return view! { <EmptyState title="Nessuna rotta in uscita" description=description action=action /> }
            .into_any();
    }
    let hydrated = use_hydrated();
    let pending = moves.pending();
    let link_trunks = current_permissions().trunks >= AccessLevel::Lettura;
    let can_read = current_permissions().routes >= AccessLevel::Lettura;
    let locals = StoredValue::new((list.extension_numbers, list.queue_numbers));
    let rows = StoredValue::new(list.rows);
    let visible = move || rows.with_value(|rows| visible_outbound_routes(rows, &search.get()));
    let shown = move || shown_label(visible().len(), total, "rotta", "rotte");
    let searching = move || !search.get().trim().is_empty();
    let columns = if can_write { "7" } else { "6" };
    let body = move || {
        let visible = visible();
        if visible.is_empty() {
            let query = search.get();
            return view! {
                <TableRow>
                    <TableCell attr:colspan=columns>
                        <div class="flex flex-col items-start gap-2 text-sm text-muted-foreground">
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
                    </TableCell>
                </TableRow>
            }
            .into_any();
        }
        visible
            .into_iter()
            .map(|row| {
                let position = rows
                    .with_value(|rows| rows.iter().position(|other| other.name == row.name))
                    .map(|index| index + 1)
                    .unwrap_or_default();
                let href = format!("/{tenant}/admin/outbound-routes/{}", row.name);
                let trunk_href = format!("/{tenant}/admin/trunks/{}", row.trunk);
                let trunk = if link_trunks {
                    view! {
                        <a class="font-mono underline-offset-4 hover:underline" href=trunk_href rel="external">
                            {row.trunk.clone()}
                        </a>
                    }
                    .into_any()
                } else {
                    view! { <span class="font-mono">{row.trunk.clone()}</span> }.into_any()
                };
                let description = describe_pattern(&row.pattern).unwrap_or_default();
                let (first, last) = (position <= 1, position >= total);
                let (move_tenant, move_name) = (tenant.clone(), row.name.clone());
                let controls = can_write.then(move || {
                    view! {
                        <TableCell>
                            <MoveButtons
                                tenant=move_tenant
                                name=move_name
                                first=first
                                last=last
                                disabled=Signal::derive(move || !hydrated.get() || pending.get() || searching())
                                moves=moves
                            />
                        </TableCell>
                    }
                });
                let route_attr = row.name.clone();
                view! {
                    <TableRow attr:data-route=route_attr>
                        <TableCell class="tabular-nums text-muted-foreground">
                            <span title=format!("Priorità {}", row.priority)>{position}</span>
                        </TableCell>
                        <TableCell class="font-mono font-medium">
                            {detail_link(can_read, href, row.name.clone())}
                        </TableCell>
                        <TableCell>
                            <code class="font-mono" title=description>{row.pattern.clone()}</code>
                        </TableCell>
                        <TableCell>{transformation_label(row.strip, &row.prepend)}</TableCell>
                        <TableCell>
                            <div class="flex flex-col gap-1">
                                {trunk}
                                <TrunkWarning state=row.trunk_state trunk=row.trunk.clone() />
                            </div>
                        </TableCell>
                        <TableCell class="font-mono">
                            {row.caller_id.clone().unwrap_or_else(|| "—".to_string())}
                        </TableCell>
                        {controls}
                    </TableRow>
                }
            })
            .collect_view()
            .into_any()
    };
    view! {
        <div class="flex flex-col gap-3">
            <div class="flex flex-wrap items-center gap-x-4 gap-y-1 text-sm text-muted-foreground">
                <span data-name="ListCount">{shown}</span>
                {can_write
                    .then(|| {
                        view! {
                            <span class:hidden=move || !searching()>
                                "Cancella la ricerca per riordinare le rotte."
                            </span>
                        }
                    })}
            </div>
            <TableWrapper class="max-h-none">
                <Table>
                    <TableHeader>
                        <TableRow>
                            <TableHead>
                                <span title="Ordine di valutazione">"#"</span>
                            </TableHead>
                            <TableHead>"Nome"</TableHead>
                            <TableHead>"Pattern"</TableHead>
                            <TableHead>"Trasformazione"</TableHead>
                            <TableHead>"Trunk"</TableHead>
                            <TableHead>"CallerID"</TableHead>
                            {can_write.then(|| view! { <TableHead>"Ordine"</TableHead> })}
                        </TableRow>
                    </TableHeader>
                    <TableBody>{body}</TableBody>
                </Table>
            </TableWrapper>
            <NumberTester rows=rows locals=locals />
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
        let (tenant, name) = (tenant.clone(), name.clone());
        move |_| {
            moves.dispatch(OutboundRouteMove {
                tenant: tenant.clone(),
                name: name.clone(),
                direction: MOVE_DOWN.to_string(),
            });
        }
    };
    view! {
        <div class="flex gap-1">
            <Button
                variant=ButtonVariant::Outline
                size=ButtonSize::Sm
                attr:r#type="button"
                attr:aria-label=format!("Sposta {name} più in alto")
                attr:title="Più in alto: provata prima"
                attr:disabled=move || first || disabled.get()
                on:click=up
            >
                "↑"
            </Button>
            <Button
                variant=ButtonVariant::Outline
                size=ButtonSize::Sm
                attr:r#type="button"
                attr:aria-label=format!("Sposta {name} più in basso")
                attr:title="Più in basso: provata dopo"
                attr:disabled=move || last || disabled.get()
                on:click=down
            >
                "↓"
            </Button>
        </div>
    }
    .into_any()
}

/// "Prova un numero": quale rotta lo prende e che numero esce sul trunk.
#[component]
fn NumberTester(
    rows: StoredValue<Vec<OutboundRouteRow>>,
    /// Numeri di interni e code visibili all'utente.
    locals: StoredValue<(Vec<String>, Vec<String>)>,
) -> impl IntoView {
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
        let test = rows.with_value(|rows| {
            locals.with_value(|(extensions, queues)| test_number(rows, extensions, queues, &dialed))
        });
        if let Some((kind, number)) = test.local {
            let what = match kind {
                DestinationType::Extension => "l'interno",
                DestinationType::Queue => "la coda",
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
                let trunk = rows.with_value(|rows| {
                    rows.iter()
                        .find(|row| row.name == name)
                        .map(|row| row.trunk.clone())
                        .unwrap_or_default()
                });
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
        <Card>
            <CardHeader>
                <CardTitle>"Prova un numero"</CardTitle>
                <CardDescription>
                    "La prova segue la stessa regola del centralino. Gli interni e le code hanno la precedenza sulle rotte."
                </CardDescription>
            </CardHeader>
            <CardContent>
                <div class="flex flex-col gap-3">
                    <div class="max-w-xs">
                        <Input
                            r#type=InputType::Tel
                            placeholder="0212345678"
                            autocomplete="off"
                            bind_value=number
                            attr:aria-label="Numero da provare"
                        />
                    </div>
                    {result}
                </div>
            </CardContent>
        </Card>
    }
    .into_any()
}

/// Aiuto sulla sintassi dei pattern, con esempi.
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
    view! {
        <details class="rounded-md border px-4 py-3 text-sm" data-name="PatternHelp">
            <summary class="cursor-pointer font-medium">"Come si scrive un pattern"</summary>
            <div class="mt-3 flex flex-col gap-3 text-muted-foreground">
                <p>
                    "Senza _ iniziale il pattern prende solo quel numero esatto. Con _ iniziale le cifre valgono per sé e questi simboli valgono per gruppi di cifre:"
                </p>
                <dl class="grid grid-cols-[auto_1fr] gap-x-4 gap-y-1">
                    {symbols
                        .into_iter()
                        .map(|(symbol, meaning)| {
                            view! {
                                <dt class="font-mono text-foreground">{symbol}</dt>
                                <dd>{meaning}</dd>
                            }
                        })
                        .collect_view()}
                </dl>
                <p>"Esempi:"</p>
                <dl class="grid grid-cols-[auto_1fr] gap-x-4 gap-y-1">
                    {examples
                        .into_iter()
                        .map(|(pattern, meaning)| {
                            view! {
                                <dt class="font-mono text-foreground">{pattern}</dt>
                                <dd>{meaning}</dd>
                            }
                        })
                        .collect_view()}
                </dl>
            </div>
        </details>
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
        <div data-name="RoutePreview" class="flex flex-col gap-2 rounded-md border bg-muted/30 p-4">
            <Label html_for="route-preview-number">"Numero di prova"</Label>
            <div class="max-w-xs">
                <Input
                    id="route-preview-number"
                    r#type=InputType::Tel
                    placeholder="0212345678"
                    autocomplete="off"
                    bind_value=number
                />
            </div>
            {result}
        </div>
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

/// Trunk della rotta: `<select>` nativo con lo stato di ciascuno e l'avviso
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
    let (trunks, initial) = trunk_choices(trunks, &initial);
    if trunks.is_empty() {
        let href = format!("/{tenant}/admin/trunks/new");
        return view! {
            <div class="flex flex-col gap-2">
                <span class="text-sm font-medium">"Trunk"</span>
                <input type="hidden" name="trunk" value="" />
                <p class="text-sm text-muted-foreground">
                    "Non ci sono trunk: "
                    <a class="underline underline-offset-4" href=href rel="external">
                        "aggiungi prima un trunk"
                    </a>
                    "."
                </p>
                {move || message().map(|message| view! { <p class="text-sm text-destructive" role="alert">{message}</p> })}
            </div>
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
                <p data-name="TrunkWarning" class="text-sm text-amber-700 dark:text-amber-400">
                    {warning}
                    " La rotta si può salvare comunque: instraderà quando il trunk sarà attivo."
                </p>
            }
        })
    };
    view! {
        <div class="flex flex-col gap-2">
            <Label html_for="field-trunk">"Trunk"</Label>
            <select
                id="field-trunk"
                name="trunk"
                class=NATIVE_SELECT_CLASS
                aria-describedby="field-trunk-hint"
                on:change=move |event| selected.set(event_target_value(&event))
            >
                {options}
            </select>
            <p id="field-trunk-hint" class="text-xs text-muted-foreground">
                "Il trunk da cui escono le chiamate prese da questa rotta."
            </p>
            {warning}
            {move || message().map(|message| view! { <p class="text-sm text-destructive" role="alert">{message}</p> })}
        </div>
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

/// Campi del modulo di una rotta in uscita, con la descrizione del
/// pattern, la trasformazione e l'anteprima che si aggiornano mentre si
/// scrive.
#[component]
fn OutboundFields(
    values: RouteValues,
    trunks: Option<Vec<TrunkOption>>,
    editing: bool,
    tenant: String,
    error: Signal<Option<ManageError>>,
) -> impl IntoView {
    let pattern = RwSignal::new(values.pattern.clone());
    let strip = RwSignal::new(values.strip.to_string());
    let prepend = RwSignal::new(values.prepend.clone());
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
        {name}
        <div class="flex flex-col gap-2">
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
            <p data-name="PatternDescription" class="text-sm">
                {description}
            </p>
            <PatternHelp />
        </div>
        <div class="grid gap-5 sm:grid-cols-2">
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
        </div>
        <p data-name="Transformation" class="text-sm font-medium">
            {transformation}
        </p>
        <RoutePreview pattern=pattern.into() strip=strip.into() prepend=prepend.into() />
        <TrunkField trunks=trunks initial=values.trunk tenant=tenant error=error />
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

/// Creazione (`Routes: Scrittura`); riuscita, porta al dettaglio.
#[component]
pub fn OutboundRouteNewPage() -> impl IntoView {
    let tenant = path_param("tenant");
    let options = {
        let tenant = tenant.clone();
        Resource::new(|| (), move |_| outbound_route_options(tenant.clone()))
    };
    let list_href = format!("/{tenant}/admin/outbound-routes");
    let form_list_href = list_href.clone();
    view! {
        <TenantShell>
            <div class="flex max-w-2xl flex-col gap-6">
                <BackLink href=list_href label="Rotte in uscita" />
                <PageHeader title="Nuova rotta in uscita" />
                <NoScriptNotice />
                <Suspense fallback=Loading>
                    {move || {
                        let tenant = tenant.clone();
                        let list_href = form_list_href.clone();
                        Suspend::new(async move {
                            match options.await {
                                Ok(options) => {
                                    view! { <OutboundCreateForm options=options tenant=tenant list_href=list_href /> }
                                        .into_any()
                                }
                                Err(error) => view! { <ErrorAlert error=error tenant=tenant /> }.into_any(),
                            }
                        })
                    }}
                </Suspense>
            </div>
        </TenantShell>
    }
    .into_any()
}

#[component]
fn OutboundCreateForm(
    options: OutboundFormOptions,
    tenant: String,
    list_href: String,
) -> impl IntoView {
    let create = ServerAction::<OutboundRouteCreate>::new();
    let hydrated = use_hydrated();
    let pending = create.pending();
    let error = Signal::derive(move || create.value().get().and_then(Result::err));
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
    view! {
        <Card>
            <CardHeader>
                <CardTitle>"Dati della rotta"</CardTitle>
                <CardDescription>
                    "La nuova rotta va in fondo all'elenco: le rotte prima di lei restano provate prima."
                </CardDescription>
            </CardHeader>
            <CardContent>
                <ActionForm action=create>
                    <div class="flex flex-col gap-5">
                        <input type="hidden" name="tenant" value=tenant.clone() />
                        {move || {
                            general_error(error.get(), FIELDS)
                                .map(|error| view! { <ErrorAlert error=error tenant=alert_tenant.clone() /> })
                        }}
                        <OutboundFields values=values trunks=options.trunks editing=false tenant=tenant error=error />
                        <div class="flex flex-wrap gap-2">
                            <Button attr:r#type="submit" attr:disabled=move || !hydrated.get() || pending.get()>
                                {move || if pending.get() { "Creazione…" } else { "Crea rotta" }}
                            </Button>
                            <Button variant=ButtonVariant::Outline href=list_href attr:rel="external">
                                "Annulla"
                            </Button>
                        </div>
                    </div>
                </ActionForm>
            </CardContent>
        </Card>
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
    let list_href = format!("/{tenant}/admin/outbound-routes");
    view! {
        <TenantShell>
            <div class="flex max-w-3xl flex-col gap-6">
                <BackLink href=list_href label="Rotte in uscita" />
                <PageHeader title=title />
                {notice.map(|message| view! { <SuccessNotice message=message /> })}
                <Suspense fallback=Loading>
                    {move || {
                        let tenant = tenant.clone();
                        let name = name.clone();
                        Suspend::new(async move {
                            let detail = detail.await;
                            let options = match options {
                                Some(options) => Some(options.await),
                                None => None,
                            };
                            match detail {
                                Ok(Some(detail)) => {
                                    view! { <OutboundDetailView detail=detail options=options tenant=tenant /> }
                                        .into_any()
                                }
                                Ok(None) => {
                                    view! {
                                        <EmptyState
                                            title="Rotta inesistente"
                                            description=format!(
                                                "La rotta {name} non esiste: potrebbe essere stata eliminata.",
                                            )
                                        />
                                    }
                                        .into_any()
                                }
                                Err(error) => view! { <ErrorAlert error=error tenant=tenant /> }.into_any(),
                            }
                        })
                    }}
                </Suspense>
            </div>
        </TenantShell>
    }
    .into_any()
}

#[component]
fn OutboundDetailView(
    detail: OutboundRouteDetail,
    /// Opzioni del modulo: `Some` solo con `Scrittura`.
    options: Option<Result<OutboundFormOptions, ManageError>>,
    tenant: String,
) -> impl IntoView {
    let route = detail.route.clone();
    let position = format!(
        "Posizione {} di {} nell'ordine di valutazione (priorità {}).",
        detail.position, detail.total, route.priority
    );
    let can_write = options.is_some();
    let editor = match options {
        Some(Ok(options)) => {
            view! { <OutboundEditCard route=route.clone() trunks=options.trunks tenant=tenant.clone() /> }
                .into_any()
        }
        Some(Err(error)) => view! {
            <ErrorAlert error=error tenant=tenant.clone() />
            <OutboundReadCard route=route.clone() />
        }
        .into_any(),
        None => view! { <OutboundReadCard route=route.clone() /> }.into_any(),
    };
    view! {
        <p class="-mt-4 text-sm text-muted-foreground">{position}</p>
        <TrunkWarning state=route.trunk_state trunk=route.trunk.clone() />
        {editor}
        {can_write
            .then(|| {
                view! { <OutboundDeleteCard name=route.name.clone() tenant=tenant.clone() /> }
            })}
    }
    .into_any()
}

/// Rotta in sola lettura, con l'anteprima.
#[component]
fn OutboundReadCard(route: OutboundRouteRow) -> impl IntoView {
    let description = describe_pattern(&route.pattern).unwrap_or_default();
    let pattern = Signal::stored(route.pattern.clone());
    let strip = Signal::stored(route.strip.to_string());
    let prepend = Signal::stored(route.prepend.clone());
    view! {
        <Card>
            <CardHeader>
                <CardTitle>"Dati della rotta"</CardTitle>
            </CardHeader>
            <CardContent>
                <div class="flex flex-col gap-5">
                    <dl class="grid gap-4 sm:grid-cols-2">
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
                    <RoutePreview pattern=pattern strip=strip prepend=prepend />
                </div>
            </CardContent>
        </Card>
    }
    .into_any()
}

/// Modulo di modifica; riuscita, ricarica il dettaglio.
#[component]
fn OutboundEditCard(
    route: OutboundRouteRow,
    trunks: Option<Vec<TrunkOption>>,
    tenant: String,
) -> impl IntoView {
    let update = ServerAction::<OutboundRouteUpdate>::new();
    let hydrated = use_hydrated();
    let pending = update.pending();
    let error = Signal::derive(move || update.value().get().and_then(Result::err));
    let alert_tenant = tenant.clone();
    let values = RouteValues {
        name: route.name.clone(),
        priority: route.priority,
        pattern: route.pattern.clone(),
        strip: route.strip,
        prepend: route.prepend.clone(),
        trunk: route.trunk.clone(),
        caller_id: route.caller_id.clone().unwrap_or_default(),
    };
    view! {
        <Card>
            <CardHeader>
                <CardTitle>"Dati della rotta"</CardTitle>
                <CardDescription>"Le modifiche valgono dalla prossima chiamata."</CardDescription>
            </CardHeader>
            <CardContent>
                <ActionForm action=update>
                    <div class="flex flex-col gap-5">
                        <input type="hidden" name="tenant" value=tenant.clone() />
                        {move || {
                            general_error(error.get(), FIELDS)
                                .map(|error| view! { <ErrorAlert error=error tenant=alert_tenant.clone() /> })
                        }}
                        <OutboundFields values=values trunks=trunks editing=true tenant=tenant error=error />
                        <NoScriptNotice />
                        <Button attr:r#type="submit" attr:disabled=move || !hydrated.get() || pending.get()>
                            {move || if pending.get() { "Salvataggio…" } else { "Salva modifiche" }}
                        </Button>
                    </div>
                </ActionForm>
            </CardContent>
        </Card>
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
