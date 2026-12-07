//! Pagina di piattaforma «SIP cifrato» (`/platform/admin/sip-tls`, Fase 3,
//! pezzo 4):
//! - stato (Badge «Attivo»/«Spento»), Switch per accendere e spegnere e
//!   «Ricarica ora»; lo spegnimento chiede la conferma in un AlertDialog
//!   perché riavvia Asterisk e le chiamate in corso cadono;
//! - senza fonte del certificato, un Alert con le istruzioni di
//!   `config.toml` e lo Switch disabilitato;
//! - certificato attivo (soggetto, emittente, nomi coperti, validità con i
//!   giorni rimasti, impronta breve) e ultimo errore;
//! - tenant che usano il SIP cifrato (Data Grid): finché ce ne sono lo
//!   spegnimento è rifiutato (409) e la pagina li mostra.
//!
//! Dopo un'azione riuscita la pagina si ricarica con l'avviso e il toast
//! (`?esito=…`). Mai la chiave né il PEM: la vista porta solo dati pubblici.

use crate::components::ui::alert::{Alert, AlertDescription, AlertTitle};
use crate::components::ui::alert_dialog::{
    AlertDialog, AlertDialogBody, AlertDialogClose, AlertDialogContent, AlertDialogDescription,
    AlertDialogFooter, AlertDialogHeader, AlertDialogTitle, AlertDialogTrigger,
};
use crate::components::ui::badge::{Badge, BadgeVariant};
use crate::components::ui::button::{Button, ButtonSize, ButtonVariant};
use crate::components::ui::dialog::use_dialog_trigger_id;
use crate::components::ui::switch::Switch;
use crate::pages::dashboard::format_restart;
use crate::pages::manage::{
    CellFn, DetailItem, EmptyState, ErrorAlert, GridColumn, ListGrid, Loading, NoScriptNotice,
    RowFn, SectionCard, SuccessNotice, general_error, use_hydrated,
};
use crate::pages::{PageHeader, PlatformShell};
use crate::phones::CANCEL;
use crate::security::{
    CA_BUNDLE_MISSING, CERT_TITLE, CONFIRM_DISABLE, CONFIRM_DISABLE_BUTTON, CONFIRM_RESTART,
    DISABLED_TOAST, ENABLED_TOAST, EXPIRY_WARN_DAYS, EXTENSIONS_LABEL, FINGERPRINT_LABEL,
    HANDSHAKE_LIMIT_NOTE, INSTALLED_LABEL, ISSUER_LABEL, LAST_ERROR_TITLE, MANDATORY_LIMIT_NOTE,
    NEXT_CHECK_LABEL, NO_CERT, NO_REFERENCES, NO_SOURCE_HELP, NO_SOURCE_TITLE, PHONES_LABEL,
    REFERENCES_NOTE, REFERENCES_TITLE, RELOAD_NOW, RELOADED_TOAST, RELOADING, RESTART_PENDING_TEXT,
    RESTART_PENDING_TITLE, SANS_LABEL, SIP_TLS_SUBTITLE, SIP_TLS_TITLE, SOURCE_LABEL, SOURCES,
    STATE_LABEL, STATE_OFF, STATE_ON, SUBJECT_LABEL, SWITCH_LABEL, TENANT_LABEL, TRUNKS_LABEL,
    VALIDITY_LABEL, expiry_label,
};
use crate::server::{
    ManageError, PlatformSipTlsReload, PlatformSipTlsSet, SipTlsCertView, SipTlsUseRow, SipTlsView,
    platform_sip_tls,
};
use icons::LockKeyhole;
use leptos::form::ActionForm;
use leptos::prelude::*;
use leptos_router::hooks::use_query_map;
use std::sync::Arc;

/// Tenant per il collegamento «Accedi di nuovo» degli avvisi.
const LOGIN: &str = "platform";

/// Pulsante «Accendi» mentre si applica.
const ENABLE_BUTTON: &str = "Accendi";
const DISABLE_BUTTON: &str = "Spegni…";
const APPLYING: &str = "Applicazione…";
/// Avviso della data di scadenza vicina.
const EXPIRES_LABEL: &str = "Scadenza";

/// Avviso dell'esito dall'URL (`?esito=…`): solo valori noti, testo fisso.
pub fn sip_tls_notice(outcome: Option<String>) -> Option<&'static str> {
    let text = match outcome.as_deref()? {
        "acceso" => ENABLED_TOAST,
        "spento" => DISABLED_TOAST,
        "ricaricato" => RELOADED_TOAST,
        _ => return None,
    };
    Some(text)
}

/// Pagina «SIP cifrato» (sessione di piattaforma).
#[component]
pub fn SipTlsPage() -> impl IntoView {
    let notice = sip_tls_notice(use_query_map().read_untracked().get("esito"));
    let data = Resource::new(|| (), |_| platform_sip_tls());
    view! {
        <PlatformShell>
            <div class="flex w-full min-w-0 flex-col gap-3">
                <PageHeader title=SIP_TLS_TITLE description=SIP_TLS_SUBTITLE />
                {notice.map(|message| view! { <SuccessNotice message=message /> })}
                <NoScriptNotice />
                <Suspense fallback=Loading>
                    {move || {
                        Suspend::new(async move {
                            match data.await {
                                Ok(view) => view! { <SipTlsSections view=view /> }.into_any(),
                                Err(error) => view! { <ErrorAlert error=error tenant=LOGIN /> }.into_any(),
                            }
                        })
                    }}
                </Suspense>
            </div>
        </PlatformShell>
    }
    .into_any()
}

/// Errore dell'ultima azione (accensione, spegnimento o ricarica).
fn action_error(
    set: ServerAction<PlatformSipTlsSet>,
    reload: ServerAction<PlatformSipTlsReload>,
) -> Signal<Option<ManageError>> {
    Signal::derive(move || {
        set.value()
            .get()
            .and_then(Result::err)
            .or_else(|| reload.value().get().and_then(Result::err))
    })
}

#[component]
fn SipTlsSections(view: SipTlsView) -> impl IntoView {
    let set = ServerAction::<PlatformSipTlsSet>::new();
    let reload = ServerAction::<PlatformSipTlsReload>::new();
    let error = action_error(set, reload);
    let no_source = view.source.is_none();
    let last_error = view.last_error.clone();
    view! {
        <div class="flex w-full min-w-0 flex-col gap-3" data-name="SipTls">
            {no_source
                .then(|| {
                    view! {
                        <Alert attr:role="status" attr:data-name="NoSourceHelp">
                            <LockKeyhole />
                            <AlertTitle>{NO_SOURCE_TITLE}</AlertTitle>
                            <AlertDescription>{NO_SOURCE_HELP}</AlertDescription>
                        </Alert>
                    }
                })}
            {(!view.ca_bundle)
                .then(|| {
                    view! {
                        <Alert attr:role="status" attr:data-name="CaBundleMissing">
                            <AlertDescription>{CA_BUNDLE_MISSING}</AlertDescription>
                        </Alert>
                    }
                })}
            {view
                .restart_pending
                .then(|| {
                    view! {
                        <Alert class="border-destructive/50 text-destructive" attr:role="alert" attr:data-name="RestartPending">
                            <AlertTitle>{RESTART_PENDING_TITLE}</AlertTitle>
                            <AlertDescription>{RESTART_PENDING_TEXT}</AlertDescription>
                        </Alert>
                    }
                })}
            {last_error
                .map(|last| {
                    view! {
                        <Alert class="border-destructive/50 text-destructive" attr:role="alert" attr:data-name="LastError">
                            <AlertTitle>{LAST_ERROR_TITLE}</AlertTitle>
                            <AlertDescription>
                                {format!("{} — {}", format_restart(last.at_unix), last.message)}
                            </AlertDescription>
                        </Alert>
                    }
                })}
            {move || {
                general_error(error.get(), &[])
                    .map(|error| view! { <ErrorAlert error=error tenant=LOGIN /> })
            }}
            <StateCard view=view.clone() set=set reload=reload />
            <CertCard active=view.active.clone() next_check=view.next_check_unix />
            <ReferencesCard rows=view.references.clone() />
            <p class="text-xs text-muted-foreground" data-name="SipTlsLimits">
                {MANDATORY_LIMIT_NOTE} " " {HANDSHAKE_LIMIT_NOTE}
            </p>
        </div>
    }
}

/// Stato, Switch e «Ricarica ora».
#[component]
fn StateCard(
    view: SipTlsView,
    set: ServerAction<PlatformSipTlsSet>,
    reload: ServerAction<PlatformSipTlsReload>,
) -> impl IntoView {
    let hydrated = use_hydrated();
    let set_pending = set.pending();
    let reload_pending = reload.pending();
    let enabled = view.enabled;
    let no_source = view.source.is_none();
    // Senza fonte non si accende; già acceso si può sempre spegnere.
    let locked = no_source && !enabled;
    let desired = RwSignal::new(enabled);
    let source = view
        .source
        .as_deref()
        .map(|value| crate::security::label_of(&SOURCES, value));
    let badge = if enabled {
        view! { <Badge variant=BadgeVariant::Success>{STATE_ON}</Badge> }.into_any()
    } else {
        view! { <Badge variant=BadgeVariant::Muted>{STATE_OFF}</Badge> }.into_any()
    };
    let switch = if locked {
        view! { <Switch id="sip-tls-switch" checked=false aria_label=SWITCH_LABEL attr:disabled=true /> }
            .into_any()
    } else {
        view! { <Switch id="sip-tls-switch" checked=enabled aria_label=SWITCH_LABEL /> }.into_any()
    };
    let apply = move || {
        if desired.get() == enabled {
            return ().into_any();
        }
        if desired.get() {
            view! {
                <ActionForm action=set>
                    <input type="hidden" name="enabled" value="true" />
                    <Button
                        attr:r#type="submit"
                        attr:disabled=move || !hydrated.get() || set_pending.get()
                    >
                        {move || if set_pending.get() { APPLYING } else { ENABLE_BUTTON }}
                    </Button>
                </ActionForm>
            }
            .into_any()
        } else {
            view! { <DisableDialog set=set /> }.into_any()
        }
    };
    view! {
        <SectionCard title=STATE_LABEL class="w-full">
            <div class="flex w-full min-w-0 flex-col gap-4" data-name="SipTlsState">
                <div class="flex flex-wrap items-center gap-3">
                    {badge}
                    <span
                        class="flex items-center gap-2"
                        on:click=move |_| {
                            if !locked {
                                desired.update(|value| *value = !*value);
                            }
                        }
                    >
                        {switch}
                        <label for="sip-tls-switch" class="text-sm font-medium">
                            {SWITCH_LABEL}
                        </label>
                    </span>
                    {apply}
                </div>
                <dl class="grid gap-3 md:grid-cols-2">
                    <DetailItem label=SOURCE_LABEL>
                        {source.unwrap_or_else(|| "—".to_string())}
                    </DetailItem>
                    <DetailItem label=NEXT_CHECK_LABEL>
                        {view
                            .next_check_unix
                            .map_or_else(|| "—".to_string(), format_restart)}
                    </DetailItem>
                </dl>
                <ActionForm action=reload>
                    <Button
                        variant=ButtonVariant::Outline
                        attr:r#type="submit"
                        attr:disabled=move || {
                            !hydrated.get() || reload_pending.get() || no_source
                        }
                    >
                        {move || if reload_pending.get() { RELOADING } else { RELOAD_NOW }}
                    </Button>
                </ActionForm>
            </div>
        </SectionCard>
    }
}

/// Conferma dello spegnimento: riavvia Asterisk.
#[component]
fn DisableDialog(set: ServerAction<PlatformSipTlsSet>) -> impl IntoView {
    let hydrated = use_hydrated();
    let pending = set.pending();
    view! {
        <AlertDialog>
            <AlertDialogTrigger variant=ButtonVariant::Destructive size=ButtonSize::Default>
                {DISABLE_BUTTON}
            </AlertDialogTrigger>
            <AlertDialogContent class="max-w-lg">
                <AlertDialogBody>
                    <ActionForm action=set>
                        <input type="hidden" name="enabled" value="false" />
                        <input type="hidden" name="restart" value="true" />
                        <div class="flex flex-col gap-4">
                            <AlertDialogHeader>
                                <AlertDialogTitle>{CONFIRM_DISABLE}</AlertDialogTitle>
                                <AlertDialogDescription>{CONFIRM_RESTART}</AlertDialogDescription>
                            </AlertDialogHeader>
                            <AlertDialogFooter>
                                <AlertDialogClose>{CANCEL}</AlertDialogClose>
                                <Button
                                    variant=ButtonVariant::Destructive
                                    attr:r#type="submit"
                                    attr:data-dialog-close=use_dialog_trigger_id()
                                    attr:disabled=move || !hydrated.get() || pending.get()
                                >
                                    {CONFIRM_DISABLE_BUTTON}
                                </Button>
                            </AlertDialogFooter>
                        </div>
                    </ActionForm>
                </AlertDialogBody>
            </AlertDialogContent>
        </AlertDialog>
    }
}

/// Certificato attivo.
#[component]
fn CertCard(active: Option<SipTlsCertView>, next_check: Option<i64>) -> impl IntoView {
    let _ = next_check;
    let Some(cert) = active else {
        return view! {
            <SectionCard title=CERT_TITLE class="w-full">
                <p class="text-sm text-muted-foreground" data-name="NoCert">{NO_CERT}</p>
            </SectionCard>
        }
        .into_any();
    };
    let warn = cert.days_left < EXPIRY_WARN_DAYS;
    let expiry = expiry_label(cert.days_left);
    let source = crate::security::label_of(&SOURCES, &cert.source);
    let sans = cert
        .sans
        .iter()
        .map(|san| view! { <li class="font-mono text-xs break-all">{san.clone()}</li> })
        .collect_view();
    view! {
        <SectionCard title=CERT_TITLE class="w-full">
            <dl class="grid w-full min-w-0 gap-3 md:grid-cols-2" data-name="SipTlsCert">
                <DetailItem label=SUBJECT_LABEL>
                    <span class="break-all">{cert.subject.clone()}</span>
                </DetailItem>
                <DetailItem label=ISSUER_LABEL>
                    <span class="break-all">{cert.issuer.clone()}</span>
                </DetailItem>
                <DetailItem label=SANS_LABEL>
                    <ul class="flex flex-col gap-1">{sans}</ul>
                </DetailItem>
                <DetailItem label=VALIDITY_LABEL>
                    {format!(
                        "dal {} al {}",
                        format_restart(cert.not_before_unix),
                        format_restart(cert.not_after_unix),
                    )}
                </DetailItem>
                <DetailItem label=EXPIRES_LABEL>
                    {if warn {
                        view! { <Badge variant=BadgeVariant::Warning>{expiry}</Badge> }.into_any()
                    } else {
                        view! { <Badge variant=BadgeVariant::Success>{expiry}</Badge> }.into_any()
                    }}
                </DetailItem>
                <DetailItem label=FINGERPRINT_LABEL>
                    <span class="font-mono text-xs">{cert.short.clone()}</span>
                </DetailItem>
                <DetailItem label=INSTALLED_LABEL>{format_restart(cert.installed_unix)}</DetailItem>
                <DetailItem label=SOURCE_LABEL>{source}</DetailItem>
            </dl>
        </SectionCard>
    }
    .into_any()
}

/// Tenant che usano il SIP cifrato.
#[component]
fn ReferencesCard(rows: Vec<SipTlsUseRow>) -> impl IntoView {
    if rows.is_empty() {
        return view! {
            <SectionCard title=REFERENCES_TITLE class="w-full">
                <div data-name="SipTlsReferences">
                    <EmptyState
                        title=REFERENCES_TITLE
                        description=NO_REFERENCES
                        icon=view! { <LockKeyhole /> }.into_any()
                    />
                </div>
            </SectionCard>
        }
        .into_any();
    }
    let columns = vec![
        GridColumn::new("tenant", TENANT_LABEL, 200)
            .primary()
            .grow(),
        GridColumn::new("extensions", EXTENSIONS_LABEL, 120).class("tabular-nums"),
        GridColumn::new("phones", PHONES_LABEL, 120).class("tabular-nums"),
        GridColumn::new("trunks", TRUNKS_LABEL, 120).class("tabular-nums"),
    ];
    let cell: CellFn<SipTlsUseRow> = Arc::new(|row: &SipTlsUseRow, column: &'static str| {
        match column {
            "tenant" => row.tenant.clone(),
            "extensions" => row.extensions.to_string(),
            "phones" => row.phones.to_string(),
            _ => row.trunks.to_string(),
        }
        .into_any()
    });
    let row_key: RowFn<SipTlsUseRow, String> = Arc::new(|row: &SipTlsUseRow| row.tenant.clone());
    let row_href: RowFn<SipTlsUseRow, Option<String>> = Arc::new(|_: &SipTlsUseRow| None);
    view! {
        <SectionCard title=REFERENCES_TITLE description=REFERENCES_NOTE class="w-full">
            <div data-name="SipTlsReferences" class="w-full min-w-0">
                <ListGrid
                    label=REFERENCES_TITLE
                    columns=columns
                    rows=Signal::stored(rows)
                    row_key=row_key
                    cell=cell
                    row_href=row_href
                    empty=|| NO_REFERENCES
                    unbounded=true
                />
            </div>
        </SectionCard>
    }
    .into_any()
}
