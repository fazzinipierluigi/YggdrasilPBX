//! Approvazioni degli script (Fase 5, pezzo 4b, spec degli script §16.3,
//! piano P10, P19): `/platform/admin/script-approvals`, per la sola sessione
//! della piattaforma. Un elenco a schede («In attesa», «Approvate»,
//! «Rifiutate», con le revocate) delle richieste dei tenant a lanciare un
//! programma; il clic su «Apri» mostra in un pannello laterale il codice
//! completo dello script (solo se è ancora quello della richiesta), la
//! richiesta, i controlli sul file e le impronte dell'approvazione e di
//! adesso, affiancate, solo per informazione.
//!
//! Le decisioni (approva, rifiuta, revoca) passano da un dialogo di
//! conferma che ripete percorso e argomenti. I tre dialoghi stanno nella
//! pagina del server, fuori dal pannello (i componenti con script non si
//! creano nel client): i pulsanti del pannello premono il loro pulsante
//! nascosto. «Approva» è spenta se un controllo sul file è rosso o il
//! codice non è più corrente; «Rifiuta» vuole la nota.

use crate::components::ui::alert::{AlertDescription, AlertTitle};
use crate::components::ui::alert_dialog::{
    AlertDialog, AlertDialogBody, AlertDialogClose, AlertDialogContent, AlertDialogDescription,
    AlertDialogFooter, AlertDialogHeader, AlertDialogTitle, AlertDialogTrigger,
};
use crate::components::ui::badge::{Badge, BadgeVariant};
use crate::components::ui::button::{Button, ButtonSize, ButtonVariant};
use crate::components::ui::empty::{Empty, EmptyDescription, EmptyHeader, EmptyTitle};
use crate::components::ui::field::{Field, FieldDescription, FieldLabel};
use crate::components::ui::sheet::{
    Sheet, SheetBody, SheetContent, SheetDescription, SheetHeader, SheetTitle, SheetTrigger,
};
use crate::components::ui::tabs::{Tabs, TabsContent, TabsList, TabsTrigger, TabsVariant};
use crate::components::ui::textarea::Textarea;
use crate::pages::dashboard::format_restart;
use crate::pages::manage::{
    DestructiveAlert, ErrorAlert, GridColumn, ListGrid, Loading, NoScriptNotice, SearchBox,
    SuccessNotice, WarningAlert, encode_query, link_button_class, matches_search, shown_label,
    use_hydrated,
};
use crate::pages::{ActionError, PageHeader, PlatformShell, go};
use crate::platform_scripts as texts;
use crate::server::{
    ApprovalRow, ApprovalsPage, ExecApprovalDetail, ManageError, platform_script_approval,
    platform_script_approvals, platform_script_approve, platform_script_refuse,
    platform_script_revoke,
};
use leptos::prelude::*;
use leptos_router::hooks::use_query_map;
use std::sync::Arc;
use yggdrasil_wire::scripts::ApprovalStatus;

/// Tenant per il collegamento «Accedi di nuovo» degli avvisi:
/// `/platform/login`.
const LOGIN: &str = "platform";

fn tab_href(tab: &str) -> String {
    format!("{}?scheda={tab}", texts::PATH)
}

fn next_href(tab: &str, cursor: &str) -> String {
    format!("{}&dopo={}", tab_href(tab), encode_query(cursor))
}

/// Dove va il browser dopo una decisione riuscita.
fn done_href(kind: &str, tab: &str) -> String {
    let outcome = match kind {
        "approve" => "approvata",
        "refuse" => "rifiutata",
        _ => "revocata",
    };
    format!("{}&esito={outcome}", tab_href(tab))
}

fn row_matches(row: &ApprovalRow, query: &str) -> bool {
    matches_search(
        query,
        &[
            &row.tenant,
            &row.script_name,
            &row.exec_name,
            &row.path,
            &row.reason,
        ],
    )
}

/// Pagina «Approvazioni degli script».
#[component]
pub fn PlatformScriptApprovalsPage() -> impl IntoView {
    let query = use_query_map().read_untracked();
    let tab = texts::tab_value(query.get("scheda").as_deref());
    let notice = texts::decision_notice(query.get("esito"));
    let after = query.get("dopo").unwrap_or_default();
    let search = RwSignal::new(query.get("q").unwrap_or_default());
    let data = OnceResource::new(platform_script_approvals(tab.to_string(), after));
    view! {
        <PlatformShell>
            <div class="flex w-full min-w-0 flex-col gap-3">
                <Suspense fallback=Loading>
                    {move || {
                        Suspend::new(async move {
                            match data.await {
                                Ok(page) => {
                                    view! {
                                        <ApprovalsBody page=page tab=tab notice=notice search=search />
                                    }
                                        .into_any()
                                }
                                Err(error) => {
                                    view! {
                                        <PageHeader title=texts::TITLE description=texts::DESCRIPTION />
                                        <ErrorAlert error=error tenant=LOGIN />
                                    }
                                        .into_any()
                                }
                            }
                        })
                    }}
                </Suspense>
            </div>
        </PlatformShell>
    }
    .into_any()
}

/// La richiesta aperta nel pannello, la nota da scrivere e l'esito delle
/// decisioni: condivisi fra la griglia, il pannello e i dialoghi.
#[derive(Clone, Copy)]
struct Review {
    detail: RwSignal<Option<Result<ExecApprovalDetail, ManageError>>>,
    note: RwSignal<String>,
    holder: NodeRef<leptos::html::Div>,
}

impl Review {
    /// Preme il pulsante nascosto del dialogo `kind`.
    fn confirm(&self, kind: &'static str) {
        use wasm_bindgen::JsCast;
        if let Some(trigger) = self
            .holder
            .get_untracked()
            .and_then(|holder| {
                holder
                    .query_selector(&format!("[data-decision=\"{kind}\"]"))
                    .ok()
                    .flatten()
            })
            .and_then(|trigger| trigger.dyn_into::<web_sys::HtmlElement>().ok())
        {
            trigger.click();
        }
    }
}

#[component]
fn ApprovalsBody(
    page: ApprovalsPage,
    tab: &'static str,
    notice: Option<&'static str>,
    search: RwSignal<String>,
) -> impl IntoView {
    let hydrated = use_hydrated();
    let ApprovalsPage {
        items,
        next_after,
        pending,
    } = page;
    let review = Review {
        detail: RwSignal::new(None),
        note: RwSignal::new(String::new()),
        holder: NodeRef::new(),
    };
    let open = Action::new(move |id: &String| platform_script_approval(id.clone()));
    Effect::new(move |_| {
        if let Some(result) = open.value().get() {
            review.detail.set(Some(result));
        }
    });
    // Un pulsante nascosto apre il pannello (lo script del `Sheet` sta nella
    // pagina del server): «Apri» lo preme.
    let sheet = NodeRef::<leptos::html::Div>::new();
    let show = Callback::new(move |id: String| {
        use wasm_bindgen::JsCast;
        review.detail.set(None);
        review.note.set(String::new());
        open.dispatch(id);
        if let Some(trigger) = sheet
            .get_untracked()
            .and_then(|holder| holder.query_selector("[data-sheet-trigger]").ok().flatten())
            .and_then(|trigger| trigger.dyn_into::<web_sys::HtmlElement>().ok())
        {
            trigger.click();
        }
    });
    let decide = Action::new(move |(kind, id, note): &(&'static str, String, String)| {
        let (kind, id, note) = (*kind, id.clone(), note.clone());
        async move {
            match kind {
                "approve" => platform_script_approve(id, note).await,
                "refuse" => platform_script_refuse(id, note).await,
                _ => platform_script_revoke(id, note).await,
            }
        }
    });
    Effect::new(move |_| {
        if let (Some(Ok(())), Some((kind, ..))) =
            (decide.value().get(), decide.input().get_untracked())
        {
            go(&done_href(kind, tab));
        }
    });
    let badge = view! {
        <Badge variant=BadgeVariant::Secondary attr:data-name="PendingBadge">
            {texts::pending_badge(pending)}
        </Badge>
    }
    .into_any();
    view! {
        <PageHeader title=texts::TITLE description=texts::DESCRIPTION actions=Some(badge) />
        {notice.map(|message| view! { <SuccessNotice message=message /> })}
        <NoScriptNotice />
        <SearchBox search=search placeholder=texts::SEARCH_PLACEHOLDER />
        <div class="flex flex-col gap-3" data-name="ScriptApprovals">
            <Tabs default_value=tab class="w-full gap-3">
                <TabsList variant=TabsVariant::Line class="w-full flex-wrap justify-start">
                    {texts::TABS
                        .iter()
                        .map(|(value, label)| {
                            let value = *value;
                            view! {
                                <TabsTrigger
                                    value=value
                                    attr:data-tab=value
                                    on:click=move |_| {
                                        if value != tab {
                                            go(&tab_href(value));
                                        }
                                    }
                                >
                                    {*label}
                                </TabsTrigger>
                            }
                        })
                        .collect_view()}
                </TabsList>
                {texts::TABS
                    .iter()
                    .map(|(value, _)| {
                        let content = (*value == tab)
                            .then(|| {
                                view! {
                                    <ApprovalsList
                                        tab=tab
                                        items=items.clone()
                                        next_after=next_after.clone()
                                        search=search
                                        show=show
                                    />
                                }
                            });
                        view! {
                            <TabsContent value=*value class="w-full">
                                {content}
                            </TabsContent>
                        }
                    })
                    .collect_view()}
            </Tabs>
        </div>
        <div node_ref=sheet data-name="ApprovalSheet">
            <Sheet>
                <SheetTrigger class="hidden" attr:tabindex="-1" attr:aria-hidden="true">
                    ""
                </SheetTrigger>
                <SheetContent class="w-full overflow-y-auto sm:w-[48rem] sm:max-w-full">
                    <SheetBody>
                        <SheetHeader class="p-0 pr-8">
                            <SheetTitle class="text-xl">{texts::DETAIL_TITLE}</SheetTitle>
                            <SheetDescription>{texts::DESCRIPTION}</SheetDescription>
                        </SheetHeader>
                        {move || match review.detail.get() {
                            None => view! { <Loading /> }.into_any(),
                            Some(Err(error)) => {
                                view! { <ErrorAlert error=error tenant=LOGIN /> }.into_any()
                            }
                            Some(Ok(detail)) => {
                                view! { <DetailBody detail=detail review=review hydrated=hydrated /> }
                                    .into_any()
                            }
                        }}
                    </SheetBody>
                </SheetContent>
            </Sheet>
        </div>
        <div node_ref=review.holder data-name="DecisionDialogs">
            <DecisionDialog kind="approve" review=review decide=decide />
            <DecisionDialog kind="refuse" review=review decide=decide />
            <DecisionDialog kind="revoke" review=review decide=decide />
        </div>
    }
    .into_any()
}

/// La griglia di una scheda, con «Carica altre».
#[component]
fn ApprovalsList(
    tab: &'static str,
    items: Vec<ApprovalRow>,
    next_after: Option<String>,
    search: RwSignal<String>,
    show: Callback<String>,
) -> impl IntoView {
    if items.is_empty() {
        let description = match tab {
            "approved" => texts::EMPTY_APPROVED,
            "refused" => texts::EMPTY_REFUSED,
            _ => texts::EMPTY_PENDING,
        };
        return view! {
            <Empty>
                <EmptyHeader>
                    <EmptyTitle>{texts::EMPTY_TITLE}</EmptyTitle>
                    <EmptyDescription>{description}</EmptyDescription>
                </EmptyHeader>
            </Empty>
        }
        .into_any();
    }
    let total = items.len();
    let stored = StoredValue::new(items.clone());
    let count = move || {
        let query = search.get();
        let shown =
            stored.with_value(|rows| rows.iter().filter(|row| row_matches(row, &query)).count());
        shown_label(shown, total, "richiesta", "richieste")
    };
    let mut columns = vec![
        GridColumn::new("tenant", texts::COL_TENANT, 130).class("font-mono"),
        GridColumn::new("script", texts::COL_SCRIPT, 160).class("font-mono"),
        GridColumn::new("name", texts::COL_NAME, 150)
            .class("font-mono font-medium")
            .primary(),
        GridColumn::new("path", texts::COL_PATH, 240).class("font-mono text-xs"),
        GridColumn::new("reason", texts::COL_REASON, 260).grow(),
        GridColumn::new("date", texts::COL_DATE, 200).class("tabular-nums"),
    ];
    if tab == "refused" {
        columns.insert(3, GridColumn::new("status", texts::COL_STATUS, 110));
    }
    let cell = Arc::new(|row: &ApprovalRow, column: &'static str| match column {
        "tenant" => row.tenant.clone().into_any(),
        "script" => row.script_name.clone().into_any(),
        "name" => row.exec_name.clone().into_any(),
        "path" => {
            let title = format!("{} {}", row.path, row.args);
            view! { <span class="truncate" title=title>{row.path.clone()}</span> }.into_any()
        }
        "status" => {
            let variant = if row.status == ApprovalStatus::Revoked {
                BadgeVariant::Outline
            } else {
                BadgeVariant::Destructive
            };
            let label = texts::status_label(row.status);
            view! { <Badge variant=variant>{label}</Badge> }.into_any()
        }
        "reason" => {
            let title = row.reason.clone();
            view! { <span class="truncate" title=title>{row.reason.clone()}</span> }.into_any()
        }
        _ => format_restart(row.requested_unix).into_any(),
    });
    let actions = Arc::new(move |row: &ApprovalRow| {
        let id = row.id.clone();
        view! {
            <Button
                variant=ButtonVariant::Outline
                size=ButtonSize::Sm
                attr:r#type="button"
                attr:data-approval-action="show"
                on:click=move |_| show.run(id.clone())
            >
                {texts::SHOW}
            </Button>
        }
        .into_any()
    });
    let more = next_after.map(|cursor| {
        view! {
            <div>
                <a href=next_href(tab, &cursor) rel="external" class=link_button_class(ButtonVariant::Outline)>
                    {texts::LOAD_MORE}
                </a>
            </div>
        }
    });
    view! {
        <div class="flex flex-col gap-3">
            <ListGrid
                label=texts::TITLE
                columns=columns
                rows=Signal::stored(items)
                row_key=Arc::new(|row: &ApprovalRow| row.id.clone())
                cell=cell
                row_href=Arc::new(|_: &ApprovalRow| None)
                actions=actions
                actions_width=96
                row_hidden=Arc::new(move |row: &ApprovalRow| !row_matches(row, &search.get()))
                toolbar=move || view! { <span data-name="ListCount" class="text-sm text-muted-foreground">{count}</span> }
                empty=move || format!("Nessuna richiesta corrisponde a «{}».", search.get().trim())
                unbounded=true
            />
            {more}
        </div>
    }
    .into_any()
}

/// Una riga «etichetta: valore» di sola lettura.
fn fact(label: &'static str, value: String) -> impl IntoView {
    view! {
        <p class="text-sm">
            <span class="text-muted-foreground">{format!("{label}: ")}</span>
            <span class="break-all">{value}</span>
        </p>
    }
}

/// Dettaglio di una richiesta: richiesta, codice (o l'avviso che non è più
/// corrente), controlli sul file, impronte affiancate, nota e pulsanti.
#[component]
fn DetailBody(
    detail: ExecApprovalDetail,
    review: Review,
    hydrated: ReadSignal<bool>,
) -> impl IntoView {
    let approve_ok = texts::approve_enabled(&detail);
    let approval = detail.approval.clone();
    let request = approval.request.clone();
    let (at_approval, current) = texts::hash_pair(&detail);
    let language = texts::language_label(&detail);
    let code = if let Some(code) = detail.code.clone().filter(|_| detail.code_current) {
        let code = RwSignal::new(code);
        view! {
            <Field class="gap-2">
                <FieldLabel html_for="approval-code">
                    {texts::SECTION_CODE}
                    {language.map(|language| {
                        view! {
                            <Badge variant=BadgeVariant::Outline attr:data-name="ApprovalLanguage">
                                {language}
                            </Badge>
                        }
                    })}
                </FieldLabel>
                <Textarea
                    id="approval-code"
                    rows=16u32
                    readonly=true
                    class="min-h-64 font-mono text-xs"
                    bind_value=code
                    attr:spellcheck="false"
                />
            </Field>
        }
        .into_any()
    } else {
        view! {
            <WarningAlert attr:role="status" attr:data-name="CodeStale">
                <AlertTitle>{texts::CODE_STALE_TITLE}</AlertTitle>
                <AlertDescription>{texts::CODE_STALE}</AlertDescription>
            </WarningAlert>
        }
        .into_any()
    };
    let checks = detail
        .checks
        .iter()
        .map(|check| {
            let variant = if check.ok {
                BadgeVariant::Success
            } else {
                BadgeVariant::Destructive
            };
            let text = match &check.detail {
                Some(detail) => format!("{}: {detail}", texts::check_label(check.name)),
                None => texts::check_label(check.name).to_string(),
            };
            let (ok, verdict) = (
                check.ok.to_string(),
                if check.ok { "Superato" } else { "Fallito" },
            );
            view! {
                <li class="flex items-center gap-2" data-check-ok=ok>
                    <Badge variant=variant>{verdict}</Badge>
                    <span class="text-sm">{text}</span>
                </li>
            }
        })
        .collect_view();
    let args = crate::platform_scripts::args_label(&request.args);
    let read_paths = if request.read_paths.is_empty() {
        texts::NO_READ_PATHS.to_string()
    } else {
        request.read_paths.join(", ")
    };
    let hash = |label: &'static str, value: Option<String>, missing: &'static str| {
        view! {
            <p class="text-sm">
                <span class="text-muted-foreground">{format!("{label}: ")}</span>
                <span class="break-all font-mono text-xs">
                    {value.unwrap_or_else(|| missing.to_string())}
                </span>
            </p>
        }
    };
    let status = approval.status;
    let decided = approval
        .decided_by
        .clone()
        .map(|by| fact(texts::FIELD_DECIDED_BY, by));
    let note_shown = approval
        .note
        .clone()
        .map(|note| fact(texts::NOTE_LABEL, note));
    let pending = status == ApprovalStatus::Pending;
    let approved = status == ApprovalStatus::Approved;
    let approve_button = pending.then(|| {
        view! {
            <Button
                attr:r#type="button"
                attr:data-name="ApproveButton"
                attr:disabled=move || !hydrated.get() || !approve_ok
                on:click=move |_| review.confirm("approve")
            >
                {texts::APPROVE}
            </Button>
        }
    });
    let refuse_button = pending.then(|| {
        view! {
            <Button
                variant=ButtonVariant::Destructive
                attr:r#type="button"
                attr:data-name="RefuseButton"
                attr:disabled=move || !hydrated.get() || !texts::refuse_note_ok(&review.note.get())
                on:click=move |_| review.confirm("refuse")
            >
                {texts::REFUSE}
            </Button>
        }
    });
    let revoke_button = approved.then(|| {
        view! {
            <Button
                variant=ButtonVariant::Destructive
                attr:r#type="button"
                attr:data-name="RevokeButton"
                attr:disabled=move || !hydrated.get()
                on:click=move |_| review.confirm("revoke")
            >
                {texts::REVOKE}
            </Button>
        }
    });
    let blocked = (pending && !approve_ok).then(|| {
        view! {
            <DestructiveAlert attr:role="alert" attr:data-name="ApproveBlocked">
                <AlertDescription>{texts::APPROVE_DISABLED}</AlertDescription>
            </DestructiveAlert>
        }
    });
    let decisions = (pending || approved).then(|| {
        view! {
            <Field class="gap-2">
                <FieldLabel html_for="approval-note">{texts::NOTE_LABEL}</FieldLabel>
                <Textarea
                    id="approval-note"
                    rows=3u32
                    bind_value=review.note
                    attr:maxlength=texts::MAX_NOTE_CHARS.to_string()
                />
                <FieldDescription class="text-xs">{texts::NOTE_HINT}</FieldDescription>
            </Field>
            {blocked}
            <div class="flex flex-wrap justify-end gap-2">
                {approve_button}
                {refuse_button}
                {revoke_button}
            </div>
        }
    });
    view! {
        <div class="flex flex-col gap-4" data-name="ApprovalDetail">
            <div class="flex flex-wrap items-center gap-2">
                <Badge variant=BadgeVariant::Secondary>{texts::status_label(status)}</Badge>
                <span class="font-mono text-sm font-medium">{approval.exec_name.clone()}</span>
            </div>
            <section class="flex flex-col gap-1" aria-label=texts::SECTION_REQUEST>
                <h3 class="text-sm font-semibold">{texts::SECTION_REQUEST}</h3>
                {fact(texts::FIELD_TENANT, approval.tenant.clone())}
                {fact(texts::FIELD_SCRIPT, approval.script_name.clone())}
                {fact(texts::FIELD_PATH, request.path.clone())}
                {fact(texts::FIELD_ARGS, args)}
                {fact(texts::FIELD_READ_PATHS, read_paths)}
                {fact(texts::FIELD_REASON, request.reason.clone())}
                {fact(texts::FIELD_REQUESTED_BY, approval.requested_by.clone())}
                {decided}
                {note_shown}
            </section>
            {code}
            <section class="flex flex-col gap-2" aria-label=texts::SECTION_CHECKS>
                <h3 class="text-sm font-semibold">{texts::SECTION_CHECKS}</h3>
                <ul class="flex flex-col gap-1.5" data-name="FileChecks">{checks}</ul>
            </section>
            <section class="flex flex-col gap-1" aria-label=texts::SECTION_HASHES data-name="Hashes">
                <h3 class="text-sm font-semibold">{texts::SECTION_HASHES}</h3>
                {hash(texts::HASH_AT_APPROVAL, at_approval, texts::HASH_NONE)}
                {hash(texts::HASH_NOW, current, texts::HASH_UNKNOWN)}
                <p class="text-xs text-muted-foreground">{texts::HASH_NOTE}</p>
            </section>
            {decisions}
        </div>
    }
    .into_any()
}

/// Il dialogo di conferma di una decisione: ripete percorso e argomenti
/// della richiesta aperta e la nota. Il suo pulsante di apertura è
/// nascosto: lo preme il pulsante del pannello.
#[component]
fn DecisionDialog(
    kind: &'static str,
    review: Review,
    decide: Action<(&'static str, String, String), Result<(), ManageError>>,
) -> impl IntoView {
    let hydrated = use_hydrated();
    let pending = decide.pending();
    let error = Signal::derive(move || decide.value().get().and_then(Result::err));
    let (label, variant, text) = match kind {
        "approve" => (texts::APPROVE, ButtonVariant::Default, texts::APPROVE_TEXT),
        "refuse" => (
            texts::REFUSE,
            ButtonVariant::Destructive,
            texts::REFUSE_TEXT,
        ),
        _ => (
            texts::REVOKE,
            ButtonVariant::Destructive,
            texts::REVOKE_TEXT,
        ),
    };
    let current = move || review.detail.get().and_then(Result::ok);
    let question = move || {
        current()
            .map(|detail| {
                let view = &detail.approval;
                match kind {
                    "approve" => {
                        texts::approve_question(&view.tenant, &view.script_name, &view.exec_name)
                    }
                    "refuse" => {
                        texts::refuse_question(&view.tenant, &view.script_name, &view.exec_name)
                    }
                    _ => texts::revoke_question(&view.tenant, &view.script_name, &view.exec_name),
                }
            })
            .unwrap_or_default()
    };
    let request_line = move || {
        current()
            .map(|detail| texts::request_line(&detail.approval.request))
            .unwrap_or_default()
    };
    let allowed = move || match (kind, current()) {
        ("approve", Some(detail)) => texts::approve_enabled(&detail),
        ("refuse", Some(_)) => texts::refuse_note_ok(&review.note.get()),
        (_, Some(_)) => true,
        _ => false,
    };
    view! {
        <AlertDialog>
            <AlertDialogTrigger class="hidden" attr:data-decision=kind attr:tabindex="-1" attr:aria-hidden="true">
                ""
            </AlertDialogTrigger>
            <AlertDialogContent class="max-w-lg">
                <AlertDialogBody>
                    <AlertDialogHeader>
                        <AlertDialogTitle>{question}</AlertDialogTitle>
                        <AlertDialogDescription>{text}</AlertDialogDescription>
                    </AlertDialogHeader>
                    <p class="break-all rounded-md border bg-muted/40 p-2 font-mono text-xs" data-name="RequestLine">
                        {request_line}
                    </p>
                    <p class="text-sm" data-name="DecisionNote">
                        {move || {
                            let note = review.note.get();
                            let note = note.trim();
                            if note.is_empty() {
                                String::new()
                            } else {
                                format!("{}: {note}", texts::NOTE_LABEL)
                            }
                        }}
                    </p>
                    <ActionError error=error tenant=LOGIN.to_string() />
                    <AlertDialogFooter>
                        <AlertDialogClose>{texts::CANCEL}</AlertDialogClose>
                        <Button
                            variant=variant
                            attr:r#type="button"
                            attr:data-name="ConfirmDecision"
                            attr:disabled=move || !hydrated.get() || pending.get() || !allowed()
                            on:click=move |_| {
                                if let Some(detail) = current() {
                                    decide.dispatch((kind, detail.approval.id, review.note.get_untracked()));
                                }
                            }
                        >
                            {label}
                        </Button>
                    </AlertDialogFooter>
                </AlertDialogBody>
            </AlertDialogContent>
        </AlertDialog>
    }
    .into_any()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_and_outcomes() {
        assert_eq!(
            tab_href("approved"),
            "/platform/admin/script-approvals?scheda=approved"
        );
        assert_eq!(
            done_href("refuse", "pending"),
            "/platform/admin/script-approvals?scheda=pending&esito=rifiutata"
        );
        assert_eq!(
            next_href("pending", "a b"),
            "/platform/admin/script-approvals?scheda=pending&dopo=a%20b"
        );
    }
}
