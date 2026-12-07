//! Pagina di piattaforma «Provisioning» (`/platform/admin/provisioning`,
//! Fase 3, pezzo 1): URL pubblico, host SIP e HTTP in chiaro. Attivare
//! l'HTTP in chiaro passa da un dialogo di conferma con l'avviso rosso;
//! spegnerlo è un clic. Dopo un salvataggio riuscito la pagina si ricarica
//! con l'avviso e il toast (`?esito=salvato`).

use crate::components::ui::alert::{Alert, AlertDescription, AlertTitle};
use crate::components::ui::alert_dialog::{
    AlertDialog, AlertDialogBody, AlertDialogClose, AlertDialogContent, AlertDialogDescription,
    AlertDialogFooter, AlertDialogHeader, AlertDialogTitle, AlertDialogTrigger,
};
use crate::components::ui::badge::{Badge, BadgeVariant};
use crate::components::ui::button::{Button, ButtonSize, ButtonVariant};
use crate::components::ui::dialog::use_dialog_trigger_id;
use crate::components::ui::tabs::{Tabs, TabsContent, TabsList, TabsTrigger, TabsVariant};
use crate::pages::dashboard::format_restart;
use crate::pages::manage::{
    CheckField, DetailItem, ErrorAlert, FORM_GRID, Loading, NoScriptNotice, SectionCard,
    SuccessNotice, TextField, general_error, use_hydrated,
};
use crate::pages::{PageHeader, PlatformShell};
use crate::phones::{
    MULTI_ADDRESS_NOTE, NOT_CONFIGURED, PLAIN_HTTP_LABEL, PLAIN_HTTP_WARNING, PLATFORM_SAVED,
    PLATFORM_TITLE, PORT_69_TITLE, PUBLIC_URL_LABEL, SIP_HOST_LABEL, TAB_PLATFORM_SETTINGS,
    TAB_TFTP, TFTP_DESCRIPTION, TFTP_ENABLE_LABEL, TFTP_ERROR_TITLE, TFTP_NO_ENCRYPTED_NOTE,
    TFTP_PORT_HINT, TFTP_PORT_LABEL, TFTP_REFUSED_LABEL, TFTP_SAVED, TFTP_SINCE_LABEL,
    TFTP_STATE_LABEL, TFTP_TITLE, TFTP_TRANSFERS_LABEL, TOKEN_IN_LAN_NOTE, listener_label,
    port_69_help,
};
use crate::server::{
    ManageError, PlatformProvisioningSave, PlatformProvisioningView, PlatformTftpSave,
    TftpSettingsView, platform_provisioning, platform_tftp,
};
use leptos::form::ActionForm;
use leptos::prelude::*;
use leptos_router::hooks::use_query_map;

/// Tenant per il collegamento «Accedi di nuovo» degli avvisi.
const LOGIN: &str = "platform";

/// Campi del modulo.
const FIELDS: &[&str] = &["public_url", "sip_host", "allow_plain_http"];

/// Campi del modulo del TFTP.
const TFTP_FIELDS: &[&str] = &["enabled", "port"];

/// Schede della pagina: valore dell'URL (`?scheda=…`) ed etichetta.
const TABS: [(&str, &str); 2] = [("indirizzi", TAB_PLATFORM_SETTINGS), ("tftp", TAB_TFTP)];

/// Provisioning della piattaforma (sessione di piattaforma).
#[component]
pub fn ProvisioningPage() -> impl IntoView {
    let query = use_query_map();
    let query = query.read_untracked();
    let tab = TABS
        .iter()
        .find(|(value, _)| query.get("scheda").as_deref() == Some(*value))
        .map_or(TABS[0].0, |(value, _)| *value);
    let saved = query.get("esito").as_deref() == Some("salvato");
    let saved_message = if tab == "tftp" {
        TFTP_SAVED
    } else {
        PLATFORM_SAVED
    };
    let data = Resource::new(|| (), |_| platform_provisioning());
    let tftp = Resource::new(|| (), |_| platform_tftp());
    view! {
        <PlatformShell>
            <div class="flex flex-col gap-3">
                <PageHeader
                    title=PLATFORM_TITLE
                    description="Da dove i telefoni dei tenant scaricano la configurazione: l'indirizzo pubblico del centralino e l'host SIP predefinito."
                />
                {saved.then(|| view! { <SuccessNotice message=saved_message /> })}
                <NoScriptNotice />
                <Tabs default_value=tab class="w-full gap-3">
                    <TabsList variant=TabsVariant::Line class="w-full flex-wrap justify-start">
                        {TABS
                            .iter()
                            .map(|(value, label)| view! { <TabsTrigger value=*value>{*label}</TabsTrigger> })
                            .collect_view()}
                    </TabsList>
                    <TabsContent value="indirizzi" class="w-full">
                        <Suspense fallback=Loading>
                            {move || {
                                Suspend::new(async move {
                                    match data.await {
                                        Ok(view) => view! { <ProvisioningForms view=view /> }.into_any(),
                                        Err(error) => view! { <ErrorAlert error=error tenant=LOGIN /> }.into_any(),
                                    }
                                })
                            }}
                        </Suspense>
                    </TabsContent>
                    <TabsContent value="tftp" class="w-full">
                        <Suspense fallback=Loading>
                            {move || {
                                Suspend::new(async move {
                                    match tftp.await {
                                        Ok(view) => view! { <TftpTab view=view /> }.into_any(),
                                        Err(error) => view! { <ErrorAlert error=error tenant=LOGIN /> }.into_any(),
                                    }
                                })
                            }}
                        </Suspense>
                    </TabsContent>
                </Tabs>
            </div>
        </PlatformShell>
    }
    .into_any()
}

/// Modulo dei due indirizzi e scheda dell'HTTP in chiaro.
#[component]
pub fn ProvisioningForms(view: PlatformProvisioningView) -> impl IntoView {
    let save = ServerAction::<PlatformProvisioningSave>::new();
    let pending = save.pending();
    let hydrated = use_hydrated();
    let error = Signal::derive(move || save.value().get().and_then(Result::err));
    let plain = if view.allow_plain_http {
        "true"
    } else {
        "false"
    };
    let card = view! { <PlainHttpCard view=view.clone() /> };
    let status = view.public_url.is_empty().then(|| {
        view! {
            <Alert class="border-amber-500/60 text-amber-800 dark:text-amber-300" attr:role="status">
                <AlertDescription>{NOT_CONFIGURED}</AlertDescription>
            </Alert>
        }
    });
    view! {
        <div class="flex flex-col gap-3">
            {move || general_error(error.get(), FIELDS).map(|error| view! { <ErrorAlert error=error tenant=LOGIN /> })}
            {status}
            <SectionCard
                title="Indirizzi"
                description="L'URL pubblico vuoto spegne il provisioning per tutti i tenant."
            >
                <ActionForm action=save>
                    <input type="hidden" name="allow_plain_http" value=plain />
                    <div class="flex flex-col gap-4">
                        <div class=FORM_GRID>
                            <TextField
                                name="public_url"
                                label=PUBLIC_URL_LABEL
                                value=view.public_url.clone()
                                placeholder="https://pbx.example.it"
                                hint="https://host o https://host:porta, senza percorso: l'indirizzo con cui i telefoni raggiungono il centralino."
                                error=error
                            />
                            <TextField
                                name="sip_host"
                                label=SIP_HOST_LABEL
                                value=view.sip_host.clone()
                                placeholder="pbx.example.it"
                                hint="Il nome o l'IP a cui i telefoni si registrano, senza porta; ogni tenant può metterne uno suo."
                                error=error
                            />
                        </div>
                        <div>
                            <Button attr:r#type="submit" size=ButtonSize::Sm attr:disabled=move || !hydrated.get() || pending.get()>
                                {move || if pending.get() { "Salvataggio…" } else { "Salva" }}
                            </Button>
                        </div>
                    </div>
                </ActionForm>
            </SectionCard>
            {card}
        </div>
    }
    .into_any()
}

/// HTTP in chiaro: stato, avviso rosso, e il dialogo di conferma per
/// attivarlo (spegnerlo è un clic).
#[component]
fn PlainHttpCard(view: PlatformProvisioningView) -> impl IntoView {
    let save = ServerAction::<PlatformProvisioningSave>::new();
    let pending = save.pending();
    let hydrated = use_hydrated();
    let error = Signal::derive(move || save.value().get().and_then(Result::err));
    let (public_url, sip_host) = (view.public_url.clone(), view.sip_host.clone());
    let warning = view! {
        <Alert class="border-destructive/60 text-destructive" attr:role="alert" attr:data-name="PlainHttpWarning">
            <AlertTitle>"Password leggibili sulla rete"</AlertTitle>
            <AlertDescription>{PLAIN_HTTP_WARNING}</AlertDescription>
        </Alert>
    };
    let action = if view.allow_plain_http {
        view! {
            <ActionForm action=save>
                <input type="hidden" name="public_url" value=public_url.clone() />
                <input type="hidden" name="sip_host" value=sip_host.clone() />
                <input type="hidden" name="allow_plain_http" value="false" />
                <Button attr:r#type="submit" size=ButtonSize::Sm attr:disabled=move || !hydrated.get() || pending.get()>
                    "Spegni l'HTTP in chiaro"
                </Button>
            </ActionForm>
        }
        .into_any()
    } else {
        view! {
            <AlertDialog>
                <AlertDialogTrigger variant=ButtonVariant::Outline size=ButtonSize::Sm>
                    "Consenti l'HTTP in chiaro…"
                </AlertDialogTrigger>
                <AlertDialogContent class="max-w-lg">
                    <AlertDialogBody>
                        <AlertDialogHeader>
                            <AlertDialogTitle>"Consentire l'HTTP in chiaro?"</AlertDialogTitle>
                            <AlertDialogDescription>
                                "Vale solo per i telefoni nelle reti fidate della pagina Sicurezza; gli altri continuano a ricevere 403 in HTTP."
                            </AlertDialogDescription>
                        </AlertDialogHeader>
                        <Alert class="border-destructive/60 text-destructive" attr:role="alert">
                            <AlertDescription>{PLAIN_HTTP_WARNING}</AlertDescription>
                        </Alert>
                        <AlertDialogFooter>
                            <AlertDialogClose>"Annulla"</AlertDialogClose>
                            <ActionForm action=save>
                                <input type="hidden" name="public_url" value=public_url.clone() />
                                <input type="hidden" name="sip_host" value=sip_host.clone() />
                                <input type="hidden" name="allow_plain_http" value="true" />
                                <Button
                                    variant=ButtonVariant::Destructive
                                    attr:r#type="submit"
                                    attr:data-dialog-close=use_dialog_trigger_id()
                                    attr:disabled=move || !hydrated.get() || pending.get()
                                >
                                    "Consenti l'HTTP in chiaro"
                                </Button>
                            </ActionForm>
                        </AlertDialogFooter>
                    </AlertDialogBody>
                </AlertDialogContent>
            </AlertDialog>
        }
        .into_any()
    };
    let (variant, class, state) = if view.allow_plain_http {
        (
            BadgeVariant::Outline,
            "border-destructive text-destructive",
            "Consentito nelle reti fidate",
        )
    } else {
        (BadgeVariant::Secondary, "", "Spento: solo HTTPS")
    };
    view! {
        <SectionCard
            title=PLAIN_HTTP_LABEL
            description="Per le reti locali con telefoni vecchi che non accettano il certificato del centralino."
        >
            <div class="flex flex-col gap-3" data-name="PlainHttp">
                <div>
                    <Badge variant=variant class=class>{state}</Badge>
                </div>
                {warning}
                {move || error.get().map(|error: ManageError| view! { <ErrorAlert error=error tenant=LOGIN /> })}
                <div>{action}</div>
            </div>
        </SectionCard>
    }
    .into_any()
}

/// Scheda «TFTP»: stato, errore del bind, contatori, modulo di accensione e
/// porta, guida al reindirizzamento della 69 e note.
#[component]
pub fn TftpTab(view: TftpSettingsView) -> impl IntoView {
    let save = ServerAction::<PlatformTftpSave>::new();
    let pending = save.pending();
    let hydrated = use_hydrated();
    let error = Signal::derive(move || save.value().get().and_then(Result::err));
    let status = view.status.clone();
    let (variant, class) = if status.listening {
        (BadgeVariant::Success, "")
    } else if status.error.is_some() {
        (BadgeVariant::Destructive, "")
    } else {
        (BadgeVariant::Secondary, "")
    };
    let state = listener_label(&status);
    let since = status.since_unix.map(|since| {
        view! { <DetailItem label=TFTP_SINCE_LABEL>{format_restart(since)}</DetailItem> }
    });
    let bind_error = status.error.clone().map(|text| {
        view! {
            <Alert class="border-destructive/60 text-destructive" attr:role="alert" attr:data-name="TftpError">
                <AlertTitle>{TFTP_ERROR_TITLE}</AlertTitle>
                <AlertDescription>{text}</AlertDescription>
            </Alert>
        }
    });
    view! {
        <div class="flex flex-col gap-3" data-name="TftpTab">
            {move || general_error(error.get(), TFTP_FIELDS).map(|error| view! { <ErrorAlert error=error tenant=LOGIN /> })}
            <SectionCard title=TFTP_TITLE description=TFTP_DESCRIPTION>
                <div class="flex flex-col gap-4">
                    <div class="flex flex-wrap items-center gap-3" data-name="TftpState">
                        <Badge variant=variant class=class>{state}</Badge>
                    </div>
                    {bind_error}
                    <dl class="grid gap-3 sm:grid-cols-2 xl:grid-cols-4">
                        <DetailItem label=TFTP_STATE_LABEL>{state}</DetailItem>
                        {since}
                        <DetailItem label=TFTP_TRANSFERS_LABEL>
                            <span data-name="TftpTransfers">{status.transfers.to_string()}</span>
                        </DetailItem>
                        <DetailItem label=TFTP_REFUSED_LABEL>
                            <span data-name="TftpRefused">{status.refused_untrusted.to_string()}</span>
                        </DetailItem>
                    </dl>
                    <ActionForm action=save>
                        <div class="flex flex-col gap-4">
                            <CheckField
                                name="enabled"
                                label=TFTP_ENABLE_LABEL
                                description=TOKEN_IN_LAN_NOTE
                                checked=view.enabled
                            />
                            <div class=FORM_GRID>
                                <TextField
                                    name="port"
                                    label=TFTP_PORT_LABEL
                                    value=view.port.to_string()
                                    hint=TFTP_PORT_HINT
                                    required=true
                                    pattern="[0-9]*"
                                    maxlength=5
                                    error=error
                                />
                            </div>
                            <div>
                                <Button attr:r#type="submit" size=ButtonSize::Sm attr:disabled=move || !hydrated.get() || pending.get()>
                                    {move || if pending.get() { "Salvataggio…" } else { "Salva" }}
                                </Button>
                            </div>
                        </div>
                    </ActionForm>
                </div>
            </SectionCard>
            <SectionCard title=PORT_69_TITLE>
                <div class="flex flex-col gap-3">
                    <pre
                        data-name="Port69Help"
                        class="overflow-auto rounded-md border bg-muted/40 p-3 font-mono text-xs leading-relaxed whitespace-pre-wrap break-words"
                    >
                        {port_69_help(view.port)}
                    </pre>
                    <Alert attr:role="status" attr:data-name="TftpNotes">
                        <AlertDescription>
                            <div class="flex flex-col gap-2">
                                <p>{TOKEN_IN_LAN_NOTE}</p>
                                <p>{MULTI_ADDRESS_NOTE}</p>
                                <p>{TFTP_NO_ENCRYPTED_NOTE}</p>
                            </div>
                        </AlertDescription>
                    </Alert>
                </div>
            </SectionCard>
        </div>
    }
    .into_any()
}
