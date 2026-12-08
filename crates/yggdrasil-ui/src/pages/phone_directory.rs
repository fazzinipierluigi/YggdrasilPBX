//! Rubrica sui telefoni (Fase 3, pezzo 8) nelle pagine dei telefoni:
//! - **card «Rubrica sui telefoni»** della scheda Impostazioni: interruttore,
//!   tre elenchi, voci al massimo, aggiornamento e prefisso per l'esterno
//!   (modulo con `Phones: Scrittura`, valori in sola lettura con `Lettura`),
//!   Alert del tbook Snom e dell'URL pubblico in HTTP, tabella degli URL
//!   d'esempio per produttore (token mascherato senza `Scrittura`);
//! - **riquadro «Rubrica»** della pagina del telefono: ultimo scaricamento
//!   con i Badge e gli URL serviti al telefono. Mai i contatti personali:
//!   il server non li manda alle pagine dei telefoni.

use crate::components::ui::alert::{Alert, AlertDescription, AlertTitle};
use crate::components::ui::badge::{Badge, BadgeVariant};
use crate::components::ui::button::{Button, ButtonSize};
use crate::components::ui::input::InputType;
use crate::components::ui::table::{
    Table, TableBody, TableCell, TableHead, TableHeader, TableRow, TableWrapper,
};
use crate::pages::dashboard::format_restart;
use crate::pages::manage::{
    CheckField, CopyButton, DetailItem, ErrorAlert, FORM_GRID, SectionCard, TextField,
    general_error, use_hydrated,
};
use crate::phones::{
    COPY, DIRECTORY_CARD, DIRECTORY_CARD_DESCRIPTION, DIRECTORY_ENABLE, DIRECTORY_ENABLE_HINT,
    DIRECTORY_ENTRIES, DIRECTORY_FANVIL_NOTE, DIRECTORY_FORMAT_LABEL, DIRECTORY_FORMAT_NAMES,
    DIRECTORY_FORMAT_URL, DIRECTORY_FORMAT_VENDOR, DIRECTORY_FORMATS, DIRECTORY_FORMATS_HINT,
    DIRECTORY_LAST, DIRECTORY_LIST_EXTENSIONS, DIRECTORY_LIST_EXTENSIONS_HINT,
    DIRECTORY_LIST_PERSONAL, DIRECTORY_LIST_PERSONAL_HINT, DIRECTORY_LIST_SHARED,
    DIRECTORY_LIST_SHARED_HINT, DIRECTORY_LISTS, DIRECTORY_MAX_ENTRIES, DIRECTORY_MAX_ENTRIES_HINT,
    DIRECTORY_NEVER, DIRECTORY_OFF, DIRECTORY_OUTSIDE_PREFIX, DIRECTORY_OUTSIDE_PREFIX_HINT,
    DIRECTORY_PHONE_CARD, DIRECTORY_PHONE_URLS, DIRECTORY_PLAIN_HTTP_DETAIL,
    DIRECTORY_PLAIN_HTTP_WARNING, DIRECTORY_PROVISIONING_OFF, DIRECTORY_REFRESH,
    DIRECTORY_REFRESH_HINT, DIRECTORY_SEARCH, DIRECTORY_SNOM_TBOOK_WARNING, DIRECTORY_TOKEN_MASKED,
    DIRECTORY_TRUNCATED, DIRECTORY_UNCHANGED, DIRECTORY_UPDATED, SCHEMES, directory_vendor_label,
    label_of,
};
use crate::server::{
    DirectoryFetchRow, DirectoryFormatRow, DirectorySettingsSave, DirectorySettingsView,
    DirectoryUrlRow,
};
use leptos::form::ActionForm;
use leptos::prelude::*;

/// Campi del modulo con un errore mostrato sotto il campo; quello di
/// `enabled` («Scegli almeno un elenco») va nell'avviso in testa.
const FIELDS: &[&str] = &["max_entries", "refresh_min", "outside_prefix"];

/// Card «Rubrica sui telefoni» della scheda Impostazioni.
#[component]
pub fn DirectoryCard(
    view: DirectorySettingsView,
    tenant: String,
    can_write: bool,
) -> impl IntoView {
    let snom = view! {
        <Alert
            class="border-amber-500/60 text-amber-800 dark:text-amber-300"
            attr:role="status"
            attr:data-name="DirectorySnomWarning"
        >
            <AlertDescription>{DIRECTORY_SNOM_TBOOK_WARNING}</AlertDescription>
        </Alert>
    };
    let plain = view.plain_http.then(|| {
        view! {
            <Alert
                class="border-destructive/60 text-destructive"
                attr:role="alert"
                attr:data-name="DirectoryPlainHttp"
            >
                <AlertTitle>{DIRECTORY_PLAIN_HTTP_WARNING}</AlertTitle>
                <AlertDescription>{DIRECTORY_PLAIN_HTTP_DETAIL}</AlertDescription>
            </Alert>
        }
    });
    let body = if can_write {
        view! { <DirectoryForm view=view.clone() tenant=tenant /> }.into_any()
    } else {
        view! { <DirectoryRead view=view.clone() /> }.into_any()
    };
    let updated = view.updated_unix.map(|at| {
        view! {
            <p class="text-xs text-muted-foreground">
                {DIRECTORY_UPDATED} ": " {format_restart(at)}
            </p>
        }
    });
    view! {
        <SectionCard title=DIRECTORY_CARD description=DIRECTORY_CARD_DESCRIPTION class="w-full">
            <div class="flex w-full min-w-0 flex-col gap-4" data-name="DirectoryCard">
                {plain}
                {snom}
                {body}
                {updated}
                <DirectoryFormats formats=view.formats.clone() masked=view.url_masked />
            </div>
        </SectionCard>
    }
    .into_any()
}

/// Modulo della card (`Phones: Scrittura`).
#[component]
fn DirectoryForm(view: DirectorySettingsView, tenant: String) -> impl IntoView {
    let save = ServerAction::<DirectorySettingsSave>::new();
    let pending = save.pending();
    let hydrated = use_hydrated();
    let error = Signal::derive(move || save.value().get().and_then(Result::err));
    let alert_tenant = tenant.clone();
    view! {
        <ActionForm action=save>
            <input type="hidden" name="tenant" value=tenant.clone() />
            <div class="flex flex-col gap-4" data-name="DirectoryForm">
                {move || {
                    general_error(error.get(), FIELDS)
                        .map(|error| view! { <ErrorAlert error=error tenant=alert_tenant.clone() /> })
                }}
                <CheckField
                    name="enabled"
                    label=DIRECTORY_ENABLE
                    description=DIRECTORY_ENABLE_HINT
                    checked=view.enabled
                />
                <div class="flex flex-col gap-3" data-name="DirectoryLists">
                    <h3 class="text-sm font-medium">{DIRECTORY_LISTS}</h3>
                    <CheckField
                        name="extensions"
                        label=DIRECTORY_LIST_EXTENSIONS
                        description=DIRECTORY_LIST_EXTENSIONS_HINT
                        checked=view.extensions
                    />
                    <CheckField
                        name="shared"
                        label=DIRECTORY_LIST_SHARED
                        description=DIRECTORY_LIST_SHARED_HINT
                        checked=view.shared
                    />
                    <CheckField
                        name="personal"
                        label=DIRECTORY_LIST_PERSONAL
                        description=DIRECTORY_LIST_PERSONAL_HINT
                        checked=view.personal
                    />
                </div>
                <div class=FORM_GRID>
                    <TextField
                        name="max_entries"
                        label=DIRECTORY_MAX_ENTRIES
                        value=view.max_entries.to_string()
                        required=true
                        input_type=InputType::Number
                        min="50"
                        max="5000"
                        hint=DIRECTORY_MAX_ENTRIES_HINT
                        error=error
                    />
                    <TextField
                        name="refresh_min"
                        label=DIRECTORY_REFRESH
                        value=view.refresh_min.to_string()
                        required=true
                        input_type=InputType::Number
                        min="15"
                        max="1440"
                        hint=DIRECTORY_REFRESH_HINT
                        error=error
                    />
                    <TextField
                        name="outside_prefix"
                        label=DIRECTORY_OUTSIDE_PREFIX
                        value=view.outside_prefix.clone()
                        pattern="[0-9]*"
                        maxlength=4
                        hint=DIRECTORY_OUTSIDE_PREFIX_HINT
                        error=error
                    />
                </div>
                <div>
                    <Button
                        attr:r#type="submit"
                        size=ButtonSize::Sm
                        attr:disabled=move || !hydrated.get() || pending.get()
                    >
                        {move || if pending.get() { "Salvataggio…" } else { "Salva" }}
                    </Button>
                </div>
            </div>
        </ActionForm>
    }
    .into_any()
}

/// Badge «Accesa»/«Spenta» di un interruttore.
fn state_badge(on: bool) -> AnyView {
    if on {
        view! { <Badge variant=BadgeVariant::Success>"Accesa"</Badge> }.into_any()
    } else {
        view! { <Badge variant=BadgeVariant::Secondary>"Spenta"</Badge> }.into_any()
    }
}

/// Badge «Sì»/«No» di un elenco.
fn list_badge(on: bool) -> AnyView {
    if on {
        view! { <Badge variant=BadgeVariant::Success>"Sì"</Badge> }.into_any()
    } else {
        view! { <Badge variant=BadgeVariant::Secondary>"No"</Badge> }.into_any()
    }
}

/// Valori in sola lettura (`Phones: Lettura`).
#[component]
fn DirectoryRead(view: DirectorySettingsView) -> impl IntoView {
    let prefix = if view.outside_prefix.is_empty() {
        "—".to_string()
    } else {
        view.outside_prefix.clone()
    };
    view! {
        <dl class="grid gap-3 sm:grid-cols-2 xl:grid-cols-4" data-name="DirectoryRead">
            <DetailItem label=DIRECTORY_ENABLE>{state_badge(view.enabled)}</DetailItem>
            <DetailItem label=DIRECTORY_LIST_EXTENSIONS>{list_badge(view.extensions)}</DetailItem>
            <DetailItem label=DIRECTORY_LIST_SHARED>{list_badge(view.shared)}</DetailItem>
            <DetailItem label=DIRECTORY_LIST_PERSONAL>{list_badge(view.personal)}</DetailItem>
            <DetailItem label=DIRECTORY_MAX_ENTRIES>{view.max_entries.to_string()}</DetailItem>
            <DetailItem label=DIRECTORY_REFRESH>{view.refresh_min.to_string()}</DetailItem>
            <DetailItem label=DIRECTORY_OUTSIDE_PREFIX>
                <span class="font-mono">{prefix}</span>
            </DetailItem>
        </dl>
    }
    .into_any()
}

/// Tabella degli URL d'esempio per produttore, con «Copia» solo con il
/// token intero; senza provisioning la nota.
#[component]
fn DirectoryFormats(formats: Vec<DirectoryFormatRow>, masked: bool) -> impl IntoView {
    if formats.is_empty() {
        return view! {
            <p class="text-sm text-muted-foreground" data-name="DirectoryFormats">
                {DIRECTORY_PROVISIONING_OFF}
            </p>
        }
        .into_any();
    }
    let rows = formats
        .into_iter()
        .enumerate()
        .map(|(index, row)| {
            let id = format!("directory-url-{index}");
            let button = (!masked).then(|| view! { <CopyButton target=id.clone() label=COPY /> });
            view! {
                <TableRow attr:data-name="DirectoryFormatRow">
                    <TableCell class="align-top font-medium whitespace-nowrap">
                        {directory_vendor_label(row.vendor.as_deref())}
                    </TableCell>
                    <TableCell class="align-top">
                        <code id=id class="block break-all font-mono text-xs">{row.url.clone()}</code>
                    </TableCell>
                    <TableCell class="align-top text-right">{button}</TableCell>
                </TableRow>
            }
        })
        .collect_view();
    let masked_note = masked
        .then(|| view! { <p class="text-xs text-muted-foreground">{DIRECTORY_TOKEN_MASKED}</p> });
    view! {
        <div class="flex min-w-0 flex-col gap-2" data-name="DirectoryFormats">
            <h3 class="text-sm font-medium">{DIRECTORY_FORMATS}</h3>
            <p class="text-xs text-muted-foreground">{DIRECTORY_FORMATS_HINT}</p>
            <TableWrapper class="max-h-none">
                <Table class="max-w-none">
                    <TableHeader>
                        <TableRow>
                            <TableHead>{DIRECTORY_FORMAT_VENDOR}</TableHead>
                            <TableHead>{DIRECTORY_FORMAT_URL}</TableHead>
                            <TableHead class="text-right">
                                <span class="sr-only">{COPY}</span>
                            </TableHead>
                        </TableRow>
                    </TableHeader>
                    <TableBody>{rows}</TableBody>
                </Table>
            </TableWrapper>
            <p class="text-xs text-muted-foreground">{DIRECTORY_FANVIL_NOTE}</p>
            {masked_note}
        </div>
    }
    .into_any()
}

/// Riquadro «Rubrica» della pagina del telefono: ultimo scaricamento con i
/// Badge (tagliata, ricerca, invariata) e gli URL serviti al telefono;
/// `urls` `None`: rubrica spenta o modello senza rubrica remota.
#[component]
pub fn DirectoryPhoneCard(
    last: Option<DirectoryFetchRow>,
    urls: Option<Vec<DirectoryUrlRow>>,
) -> impl IntoView {
    let fetch = match last {
        Some(last) => {
            let badges = [
                (last.truncated, DIRECTORY_TRUNCATED, BadgeVariant::Warning),
                (last.search, DIRECTORY_SEARCH, BadgeVariant::Info),
                (last.unchanged, DIRECTORY_UNCHANGED, BadgeVariant::Muted),
            ]
            .into_iter()
            .filter(|(on, _, _)| *on)
            .map(|(_, text, variant)| view! { <Badge variant=variant>{text}</Badge> })
            .collect_view();
            view! {
                <dl class="grid gap-3 sm:grid-cols-2" data-name="DirectoryLast">
                    <DetailItem label="Quando">{format_restart(last.at_unix)}</DetailItem>
                    <DetailItem label="Da">
                        <span class="font-mono">{last.ip}</span>
                        " "
                        <Badge variant=BadgeVariant::Secondary>{label_of(&SCHEMES, &last.scheme)}</Badge>
                    </DetailItem>
                    <DetailItem label=DIRECTORY_FORMAT_LABEL>
                        {label_of(&DIRECTORY_FORMAT_NAMES, &last.format)}
                    </DetailItem>
                    <DetailItem label=DIRECTORY_ENTRIES>
                        <span class="flex flex-wrap items-center gap-2">
                            <span class="tabular-nums">{last.entries.to_string()}</span>
                            {badges}
                        </span>
                    </DetailItem>
                </dl>
            }
            .into_any()
        }
        None if urls.is_some() => {
            view! { <p class="text-sm text-muted-foreground">{DIRECTORY_NEVER}</p> }.into_any()
        }
        None => ().into_any(),
    };
    let urls = match urls {
        Some(urls) => {
            let items = urls
                .into_iter()
                .map(|row| {
                    view! {
                        <li class="flex flex-col gap-0.5">
                            <span class="text-xs text-muted-foreground">{row.name}</span>
                            <code class="block break-all font-mono text-xs">{row.url}</code>
                        </li>
                    }
                })
                .collect_view();
            view! {
                <div class="flex min-w-0 flex-col gap-2" data-name="DirectoryPhoneUrls">
                    <h3 class="text-sm font-medium">{DIRECTORY_PHONE_URLS}</h3>
                    <ul class="flex flex-col gap-2">{items}</ul>
                </div>
            }
            .into_any()
        }
        None => view! { <p class="text-sm text-muted-foreground">{DIRECTORY_OFF}</p> }.into_any(),
    };
    view! {
        <SectionCard title=DIRECTORY_PHONE_CARD description=DIRECTORY_LAST>
            <div class="flex min-w-0 flex-col gap-3" data-name="DirectoryPhoneCard">
                {fetch}
                {urls}
            </div>
        </SectionCard>
    }
    .into_any()
}
