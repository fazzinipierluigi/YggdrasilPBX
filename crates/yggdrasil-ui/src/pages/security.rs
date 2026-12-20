//! Pagina «Sicurezza» della piattaforma (`/platform/admin/security`, Fase 2,
//! pezzo 7): cinque schede.
//! - **Reti**: l'accesso dei tre servizi («solo fidate» chiede conferma), le
//!   reti fidate e bloccate con aggiunta e rimozione, le zone implicite in
//!   sola lettura.
//! - **Database degli script** (Fase 5, pezzo 6, P12): gli indirizzi non
//!   pubblici ammessi per i database degli script, subito dopo le Reti
//!   (dove stanno le reti dei webhook).
//! - **Blocchi**: i blocchi attivi con sblocco (un clic, con conferma), il
//!   blocco manuale, lo storico dei 30 giorni e le impostazioni del
//!   rilevamento.
//! - **Eventi**: gli ultimi eventi in memoria, mai con gli account.
//! - **Controllo**: l'esito dell'hardening e «Ricontrolla».
//!
//! Le azioni di modifica sono moduli (`ActionForm`): funzionano anche senza
//! JavaScript, tranne le conferme, che sono dialoghi renderizzati dal
//! server con la pagina (modalità `Async`). Dopo un'azione riuscita la
//! pagina si ricarica con l'avviso dell'esito (`?esito=…`) sulla scheda
//! dell'azione (`?scheda=…`).

use crate::components::ui::alert::{Alert, AlertDescription, AlertTitle};
use crate::components::ui::alert_dialog::{
    AlertDialog, AlertDialogBody, AlertDialogClose, AlertDialogContent, AlertDialogDescription,
    AlertDialogFooter, AlertDialogHeader, AlertDialogTitle, AlertDialogTrigger,
};
use crate::components::ui::badge::{Badge, BadgeVariant};
use crate::components::ui::button::{Button, ButtonSize, ButtonVariant};
use crate::components::ui::card::{Card, CardSize};
use crate::components::ui::dialog::use_dialog_trigger_id;
use crate::components::ui::empty::{Empty, EmptyDescription, EmptyHeader, EmptyTitle};
use crate::components::ui::input::InputType;
use crate::components::ui::tabs::{Tabs, TabsContent, TabsList, TabsTrigger, TabsVariant};
use crate::pages::dashboard::format_restart;
use crate::pages::manage::{
    self, CheckField, ErrorAlert, GridColumn, ListGrid, Loading, NoScriptNotice, SectionCard,
    SelectField, SuccessNotice, TextField, general_error, link_button_class, notice, use_hydrated,
};
use crate::pages::{PageHeader, PlatformShell};
use crate::security::{
    ACCESS, BAN_BASE_LABEL, BAN_MAX_LABEL, CHECK_LEVELS, CONFIRM_TRUSTED_ONLY, MANUAL_BAN_MAX_S,
    MANUAL_BAN_MIN_S, OUTCOMES, RECIDIVE_LABEL, RULES, SCOPES, SERVICES, THRESHOLD_LABEL,
    WINDOW_LABEL, ZONES, duration_label, label_of,
};
use crate::server::{
    BanRow, BansView, CheckRow, DetectionSettings, EventView, ImplicitRow, ManageError, NetworkRow,
    NetworksView, PlatformSecurityAccessSet, PlatformSecurityBanAdd, PlatformSecurityBanRemove,
    PlatformSecurityNetworkAdd, PlatformSecurityNetworkRemove, PlatformSecuritySettingsSave,
    platform_security_bans, platform_security_check, platform_security_events,
    platform_security_networks,
};
use leptos::form::ActionForm;
use leptos::prelude::*;
use leptos_router::hooks::use_query_map;
use std::sync::Arc;

/// Tenant per il collegamento «Accedi di nuovo» degli avvisi:
/// `/platform/login`.
const LOGIN: &str = "platform";

/// Pagina di destinazione dopo un'azione riuscita, con la scheda e l'esito.
pub fn done_path(tab: &str, outcome: &str) -> String {
    format!("/platform/admin/security?scheda={tab}&esito={outcome}")
}

/// Le schede della pagina: valore dell'URL ed etichetta.
pub const TABS: [(&str, &str); 5] = [
    ("reti", "Reti"),
    ("database", crate::webhooks::DB_NETWORKS_TAB),
    ("blocchi", "Blocchi"),
    ("eventi", "Eventi"),
    ("controllo", "Controllo"),
];

/// Avviso dell'esito dall'URL (`?esito=…`): solo valori noti, il testo è
/// fisso, perché l'URL lo può scrivere chiunque.
pub fn security_notice(outcome: Option<String>) -> Option<&'static str> {
    notice(
        outcome,
        &[
            (
                "rete_aggiunta",
                "Rete aggiunta: la configurazione è già stata aggiornata.",
            ),
            (
                "rete_tolta",
                "Rete tolta: la configurazione è già stata aggiornata.",
            ),
            ("accesso_cambiato", "Accesso al servizio cambiato."),
            ("blocco_messo", "IP bloccato."),
            ("blocco_tolto", "Blocco tolto: l'IP può di nuovo accedere."),
            (
                "impostazioni_salvate",
                "Impostazioni del rilevamento salvate.",
            ),
            ("reti_webhook", crate::webhooks::NETWORKS_SAVED),
            ("reti_database", crate::webhooks::DB_NETWORKS_SAVED),
        ],
    )
}

/// La scheda scelta dall'URL (`?scheda=…`); le Reti se manca o non è nota.
pub fn tab_of(value: Option<String>) -> &'static str {
    manage::tab_of(&TABS, value.as_deref(), |_| true)
}

/// Sicurezza della piattaforma (sessione di piattaforma).
#[component]
pub fn SecurityPage() -> impl IntoView {
    let query = use_query_map().read_untracked();
    let notice = security_notice(query.get("esito"));
    let tab = tab_of(query.get("scheda"));
    let networks = OnceResource::new(platform_security_networks());
    let bans = OnceResource::new(platform_security_bans());
    let events = OnceResource::new(platform_security_events());
    let check = OnceResource::new(platform_security_check());
    view! {
        <PlatformShell>
            <div class="flex flex-col gap-3">
                <PageHeader
                    title="Sicurezza"
                    description="Chi può raggiungere il centralino: reti fidate e bloccate, blocchi degli indirizzi che sbagliano troppo, eventi del rilevamento e controllo dell'hardening."
                />
                {notice.map(|message| view! { <SuccessNotice message=message /> })}
                <NoScriptNotice />
                <Suspense fallback=Loading>
                    {move || {
                        Suspend::new(async move {
                            let networks = networks.await;
                            let bans = bans.await;
                            let events = events.await;
                            let check = check.await;
                            view! {
                                <SecurityTabs
                                    tab=tab
                                    networks=networks
                                    bans=bans
                                    events=events
                                    check=check
                                    networks_extra=Arc::new(|| {
                                        crate::pages::webhooks::WebhookNetworksSection().into_any()
                                    }) as ChildrenFn
                                    database_extra=Arc::new(|| {
                                        crate::pages::webhooks::ScriptDbNetworksSection().into_any()
                                    }) as ChildrenFn
                                />
                            }
                        })
                    }}
                </Suspense>
            </div>
        </PlatformShell>
    }
    .into_any()
}

/// Errore dell'ultima azione dei dialoghi (accesso, rimozioni), mostrato
/// sopra le schede.
#[derive(Clone, Copy)]
struct ActionError(RwSignal<Option<ManageError>>);

/// Riporta nell'avviso della pagina l'errore di `action`.
fn report_errors<A>(action: ServerAction<A>)
where
    A: leptos::server_fn::ServerFn<Output = (), Error = ManageError>
        + Send
        + Sync
        + Clone
        + 'static,
    A::Output: Send + Sync,
{
    let Some(ActionError(error)) = use_context::<ActionError>() else {
        return;
    };
    Effect::new(move |_| {
        if let Some(Err(failure)) = action.value().get() {
            error.set(Some(failure));
        }
    });
}

/// Le quattro schede, ognuna con i suoi dati o con l'errore di lettura.
#[component]
pub fn SecurityTabs(
    tab: &'static str,
    networks: Result<NetworksView, ManageError>,
    bans: Result<BansView, ManageError>,
    events: Result<Vec<EventView>, ManageError>,
    check: Result<Vec<CheckRow>, ManageError>,
    // Sezioni che si leggono dal server da sole (le reti dei webhook): la
    // pagina le passa, le prove di resa con dati già pronti no.
    #[prop(optional)] networks_extra: Option<ChildrenFn>,
    // La scheda dei database degli script (pezzo 6): anche lei si legge dal
    // server da sola.
    #[prop(optional)] database_extra: Option<ChildrenFn>,
) -> impl IntoView {
    let error = RwSignal::new(None::<ManageError>);
    provide_context(ActionError(error));
    let networks = match networks {
        Ok(view) => view! { <NetworksTab view=view extra=networks_extra /> }.into_any(),
        Err(error) => view! { <ErrorAlert error=error tenant=LOGIN /> }.into_any(),
    };
    let bans = match bans {
        Ok(view) => view! { <BansTab view=view /> }.into_any(),
        Err(error) => view! { <ErrorAlert error=error tenant=LOGIN /> }.into_any(),
    };
    let events = match events {
        Ok(rows) => view! { <EventsTab rows=rows /> }.into_any(),
        Err(error) => view! { <ErrorAlert error=error tenant=LOGIN /> }.into_any(),
    };
    let check = view! { <CheckTab result=check /> }.into_any();
    view! {
        {move || error.get().map(|error| view! { <ErrorAlert error=error tenant=LOGIN /> })}
        <Tabs default_value=tab class="w-full gap-3">
            <TabsList variant=TabsVariant::Line class="w-full flex-wrap justify-start">
                {TABS
                    .iter()
                    .map(|(value, label)| view! { <TabsTrigger value=*value>{*label}</TabsTrigger> })
                    .collect_view()}
            </TabsList>
            <TabsContent value="reti" class="w-full">
                {networks}
            </TabsContent>
            <TabsContent value="database" class="w-full">
                {database_extra.map(|section| section())}
            </TabsContent>
            <TabsContent value="blocchi" class="w-full">
                {bans}
            </TabsContent>
            <TabsContent value="eventi" class="w-full">
                {events}
            </TabsContent>
            <TabsContent value="controllo" class="w-full">
                {check}
            </TabsContent>
        </Tabs>
    }
    .into_any()
}

/// Tono di un'etichetta: solo le varianti del registro che il tema colora
/// (`Default`, `Secondary`, `Outline`), con il colore del testo per l'allarme.
#[derive(Clone, Copy)]
enum Tone {
    Good,
    Warn,
    Bad,
    Plain,
}

fn tone(tone: Tone) -> (BadgeVariant, &'static str) {
    match tone {
        Tone::Good => (BadgeVariant::Default, ""),
        Tone::Warn => (
            BadgeVariant::Outline,
            "border-amber-500 text-amber-700 dark:text-amber-400",
        ),
        Tone::Bad => (BadgeVariant::Outline, "border-destructive text-destructive"),
        Tone::Plain => (BadgeVariant::Secondary, ""),
    }
}

/// Titolo e descrizione di una sezione.
#[component]
fn SectionTitle(
    title: &'static str,
    description: &'static str,
    count: Option<usize>,
) -> impl IntoView {
    view! {
        <div class="flex flex-wrap items-baseline gap-x-3 gap-y-1">
            <h2 class="flex items-center gap-2 text-base font-semibold">
                {title}
                {count.map(|count| view! { <Badge variant=BadgeVariant::Secondary>{count.to_string()}</Badge> })}
            </h2>
            <p class="text-sm text-muted-foreground">{description}</p>
        </div>
    }
}

/// Stato vuoto su una riga.
#[component]
fn EmptyLine(title: &'static str, description: &'static str) -> impl IntoView {
    view! {
        <Empty class="items-start gap-0 p-3 text-left">
            <EmptyHeader class="items-start gap-1">
                <EmptyTitle class="text-sm">{title}</EmptyTitle>
                <EmptyDescription class="text-xs">{description}</EmptyDescription>
            </EmptyHeader>
        </Empty>
    }
}

/// Dialogo di conferma di un'azione: `form` costruisce il modulo (campi
/// nascosti e pulsante di invio) dentro il dialogo, dove
/// `use_dialog_trigger_id` vale.
#[component]
fn ConfirmDialog(
    trigger: &'static str,
    trigger_variant: ButtonVariant,
    #[prop(into)] title: String,
    #[prop(into)] description: String,
    #[prop(optional, into)] pending: Option<Signal<bool>>,
    form: ChildrenFn,
) -> impl IntoView {
    view! {
        <AlertDialog>
            <AlertDialogTrigger variant=trigger_variant size=ButtonSize::Sm>
                {move || if pending.is_some_and(|pending| pending.get()) { "In corso…" } else { trigger }}
            </AlertDialogTrigger>
            <AlertDialogContent class="max-w-lg">
                <AlertDialogBody>
                    <AlertDialogHeader>
                        <AlertDialogTitle>{title}</AlertDialogTitle>
                        <AlertDialogDescription>{description}</AlertDialogDescription>
                    </AlertDialogHeader>
                    <AlertDialogFooter>
                        <AlertDialogClose>"Annulla"</AlertDialogClose>
                        {form()}
                    </AlertDialogFooter>
                </AlertDialogBody>
            </AlertDialogContent>
        </AlertDialog>
    }
    .into_any()
}

// --- Reti -------------------------------------------------------------------

/// Un servizio con il suo accesso, per la griglia dell'accesso.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct AccessRow {
    service: &'static str,
    label: &'static str,
    access: String,
}

fn access_rows(view: &NetworksView) -> Vec<AccessRow> {
    SERVICES
        .iter()
        .map(|(service, label)| AccessRow {
            service,
            label,
            access: match *service {
                "sip" => view.access.sip.clone(),
                "web_tenant" => view.access.web_tenant.clone(),
                "provisioning" => view.access.provisioning.clone(),
                _ => view.access.web_piattaforma.clone(),
            },
        })
        .collect()
}

/// Scheda «Reti».
#[component]
fn NetworksTab(view: NetworksView, extra: Option<ChildrenFn>) -> impl IntoView {
    let access = access_rows(&view);
    view! {
        <div class="flex flex-col gap-6" data-name="NetworksTab">
            <AccessSection rows=access />
            <NetworkSection entries=view.entries />
            <ImplicitSection rows=view.implicit />
            {extra.map(|extra| extra())}
        </div>
    }
    .into_any()
}

/// Accesso dei servizi: «solo fidate» chiede conferma con l'avviso.
#[component]
fn AccessSection(rows: Vec<AccessRow>) -> impl IntoView {
    let columns = vec![
        GridColumn::new("service", "Servizio", 280).class("font-medium"),
        GridColumn::new("access", "Accesso", 150).grow(),
    ];
    let cell = Arc::new(|row: &AccessRow, column: &'static str| match column {
        "service" => row.label.to_string().into_any(),
        _ => {
            let (variant, class) = if row.access == "solo_fidate" {
                tone(Tone::Warn)
            } else {
                tone(Tone::Plain)
            };
            let label = label_of(&ACCESS, &row.access);
            view! { <Badge variant=variant class=class>{label}</Badge> }.into_any()
        }
    });
    let actions = Arc::new(|row: &AccessRow| view! { <AccessToggle row=row.clone() /> }.into_any());
    view! {
        <section aria-label="Accesso ai servizi" class="flex flex-col gap-2">
            <SectionTitle
                title="Accesso ai servizi"
                description="Con «solo fidate» un servizio risponde soltanto alle reti fidate dell'elenco qui sotto."
                count=None
            />
            <ListGrid
                label="Accesso ai servizi"
                columns=columns
                rows=Signal::stored(rows)
                row_key=Arc::new(|row: &AccessRow| row.service.to_string())
                cell=cell
                row_href=Arc::new(|_: &AccessRow| None)
                actions=actions
                actions_width=150
                empty=|| "Nessun servizio."
                unbounded=true
            />
        </section>
    }
    .into_any()
}

/// «Limita alle reti fidate…» (con conferma e avviso) o «Apri a tutti».
#[component]
fn AccessToggle(row: AccessRow) -> impl IntoView {
    let set = ServerAction::<PlatformSecurityAccessSet>::new();
    let hydrated = use_hydrated();
    let pending = set.pending();
    report_errors(set);
    let service = row.service;
    if row.access == "solo_fidate" {
        view! {
            <ActionForm action=set>
                <input type="hidden" name="service" value=service />
                <input type="hidden" name="access" value="tutti" />
                <Button
                    variant=ButtonVariant::Outline
                    size=ButtonSize::Sm
                    attr:r#type="submit"
                    attr:disabled=move || pending.get()
                >
                    {move || if pending.get() { "Apertura…" } else { "Apri a tutti" }}
                </Button>
            </ActionForm>
        }
        .into_any()
    } else {
        let title = format!("Limitare «{}» alle reti fidate?", row.label);
        let form: ChildrenFn = Arc::new(move || {
            view! {
                <ActionForm action=set>
                    <input type="hidden" name="service" value=service />
                    <input type="hidden" name="access" value="solo_fidate" />
                    <Button
                        attr:r#type="submit"
                        attr:data-dialog-close=use_dialog_trigger_id()
                        attr:disabled=move || !hydrated.get() || pending.get()
                    >
                        "Limita alle reti fidate"
                    </Button>
                </ActionForm>
            }
            .into_any()
        });
        view! {
            <ConfirmDialog
                trigger="Solo fidate…"
                trigger_variant=ButtonVariant::Outline
                title=title
                description=CONFIRM_TRUSTED_ONLY
                pending=Signal::from(pending)
                form=form
            />
        }
        .into_any()
    }
}

/// Reti dell'elenco, con il modulo per aggiungerne una.
#[component]
fn NetworkSection(entries: Vec<NetworkRow>) -> impl IntoView {
    let total = entries.len();
    let add = ServerAction::<PlatformSecurityNetworkAdd>::new();
    let error = Signal::derive(move || add.value().get().and_then(Result::err));
    let pending = add.pending();
    let columns = vec![
        GridColumn::new("network", "Rete", 190).class("font-mono font-medium"),
        GridColumn::new("zone", "Zona", 125),
        GridColumn::new("note", "Nota", 260).grow(),
    ];
    let cell = Arc::new(|row: &NetworkRow, column: &'static str| match column {
        "network" => row.network.clone().into_any(),
        "zone" => {
            let (variant, class) = if row.zone == "fidata" {
                tone(Tone::Good)
            } else {
                tone(Tone::Bad)
            };
            let label = label_of(&ZONES, &row.zone);
            view! { <Badge variant=variant class=class>{label}</Badge> }.into_any()
        }
        _ => {
            if row.note.is_empty() {
                view! { <span class="text-muted-foreground">"Nessuna nota"</span> }.into_any()
            } else {
                let title = row.note.clone();
                view! { <span class="truncate" title=title>{row.note.clone()}</span> }.into_any()
            }
        }
    });
    let actions =
        Arc::new(|row: &NetworkRow| view! { <RemoveNetwork row=row.clone() /> }.into_any());
    let zones: Vec<(String, String)> = ZONES
        .iter()
        .map(|(value, label)| (value.to_string(), label.to_string()))
        .collect();
    let list = if total == 0 {
        view! {
            <EmptyLine
                title="Nessuna rete nell'elenco"
                description="Aggiungi le reti del tuo ufficio come fidate prima di limitare un servizio."
            />
        }
        .into_any()
    } else {
        view! {
            <ListGrid
                label="Reti"
                columns=columns
                rows=Signal::stored(entries)
                row_key=Arc::new(|row: &NetworkRow| row.network.clone())
                cell=cell
                row_href=Arc::new(|_: &NetworkRow| None)
                actions=actions
                actions_width=100
                empty=|| "Nessuna rete."
                unbounded=true
            />
        }
        .into_any()
    };
    view! {
        <section aria-label="Reti" class="flex flex-col gap-2">
            <SectionTitle
                title="Reti"
                description="Una rete fidata non si blocca mai da sola; una bloccata non entra. Se due reti si sovrappongono vince la più specifica, a parità vince la fidata."
                count=Some(total)
            />
            <SectionCard title="Aggiungi una rete">
                <ActionForm action=add>
                    <div class="flex flex-col gap-3">
                        {move || {
                            general_error(error.get(), &["network", "zone", "note"])
                                .map(|error| view! { <ErrorAlert error=error tenant=LOGIN /> })
                        }}
                        <div class="grid gap-4 md:grid-cols-2 xl:grid-cols-[1fr_12rem_1fr_auto] xl:items-start">
                            <TextField
                                name="network"
                                label="Rete o indirizzo"
                                required=true
                                placeholder="192.168.1.0/24"
                                hint="Un indirizzo IP o una rete CIDR, IPv4 o IPv6."
                                error=error
                            />
                            <SelectField name="zone" label="Zona" options=zones selected="fidata" />
                            <TextField
                                name="note"
                                label="Nota"
                                maxlength=200
                                hint="Al massimo 200 caratteri."
                                error=error
                            />
                            <Button class="xl:mt-7" attr:r#type="submit" attr:disabled=move || pending.get()>
                                {move || if pending.get() { "Aggiunta…" } else { "Aggiungi rete" }}
                            </Button>
                        </div>
                    </div>
                </ActionForm>
            </SectionCard>
            {list}
        </section>
    }
    .into_any()
}

/// «Togli» una rete, con conferma.
#[component]
fn RemoveNetwork(row: NetworkRow) -> impl IntoView {
    let remove = ServerAction::<PlatformSecurityNetworkRemove>::new();
    let hydrated = use_hydrated();
    let pending = remove.pending();
    report_errors(remove);
    let title = format!("Togliere la rete {}?", row.network);
    let description = if row.zone == "fidata" {
        "La rete non sarà più fidata: i suoi indirizzi tornano a essere contati dal rilevamento e, con un servizio «solo fidate», non ci arrivano più."
    } else {
        "La rete non sarà più bloccata: i suoi indirizzi tornano a poter accedere."
    };
    let network = row.network;
    let form: ChildrenFn = Arc::new(move || {
        let network = network.clone();
        view! {
            <ActionForm action=remove>
                <input type="hidden" name="network" value=network />
                <Button
                    variant=ButtonVariant::Destructive
                    attr:r#type="submit"
                    attr:data-dialog-close=use_dialog_trigger_id()
                    attr:disabled=move || !hydrated.get() || pending.get()
                >
                    "Togli rete"
                </Button>
            </ActionForm>
        }
        .into_any()
    });
    view! {
        <ConfirmDialog
            trigger="Togli"
            trigger_variant=ButtonVariant::Destructive
            title=title
            description=description
            pending=Signal::from(pending)
            form=form
        />
    }
    .into_any()
}

/// Zone implicite, in sola lettura, con il motivo.
#[component]
fn ImplicitSection(rows: Vec<ImplicitRow>) -> impl IntoView {
    let total = rows.len();
    let columns = vec![
        GridColumn::new("network", "Rete", 220).class("font-mono font-medium"),
        GridColumn::new("reason", "Motivo", 420).grow(),
    ];
    let cell = Arc::new(|row: &ImplicitRow, column: &'static str| match column {
        "network" => row.network.clone().into_any(),
        _ => row.reason.clone().into_any(),
    });
    let list = if total == 0 {
        view! { <EmptyLine title="Nessuna zona implicita" description="Compaiono qui il loopback e gli host dei trunk approvati." /> }
            .into_any()
    } else {
        view! {
            <ListGrid
                label="Zone implicite"
                columns=columns
                rows=Signal::stored(rows)
                row_key=Arc::new(|row: &ImplicitRow| row.network.clone())
                cell=cell
                row_href=Arc::new(|_: &ImplicitRow| None)
                empty=|| "Nessuna zona implicita."
                unbounded=true
            />
        }
        .into_any()
    };
    view! {
        <section aria-label="Zone implicite" data-name="ImplicitZones" class="flex flex-col gap-2">
            <SectionTitle
                title="Zone implicite"
                description="Sempre fidate per il rilevamento e non modificabili: il loopback e gli host dei trunk approvati."
                count=Some(total)
            />
            {list}
        </section>
    }
    .into_any()
}

// --- Blocchi ----------------------------------------------------------------

/// Durate proposte per un blocco manuale, in secondi.
const BAN_CHOICES: [u64; 4] = [3600, 86_400, 604_800, 2_592_000];

/// Scheda «Blocchi».
#[component]
fn BansTab(view: BansView) -> impl IntoView {
    view! {
        <div class="flex flex-col gap-6" data-name="BansTab">
            <ActiveBans rows=view.active />
            <ManualBan />
            <BanHistory rows=view.history />
            <DetectionForm settings=view.settings />
        </div>
    }
    .into_any()
}

/// Fine o scadenza di un blocco, in parole.
fn ban_columns(with_action: bool) -> Vec<GridColumn> {
    let mut columns = vec![
        GridColumn::new("ip", "Indirizzo", 150).class("font-mono font-medium"),
        GridColumn::new("rule", "Regola", 160),
        GridColumn::new("scope", "Ambito", 130),
        GridColumn::new("end", "Fino a", 245).class("tabular-nums"),
        GridColumn::new("recidive", "Recidive", 90).class("tabular-nums"),
        GridColumn::new("by", "Messo da", 120).grow(),
    ];
    if !with_action {
        columns.insert(
            4,
            GridColumn::new("start", "Dal", 245).class("tabular-nums"),
        );
    }
    columns
}

fn ban_cell(row: &BanRow, column: &'static str) -> AnyView {
    match column {
        "ip" => row.ip.clone().into_any(),
        "rule" => label_of(&RULES, &row.rule).into_any(),
        "scope" => label_of(&SCOPES, &row.scope).into_any(),
        "start" => format_restart(row.start_unix).into_any(),
        "end" => format_restart(row.end_unix).into_any(),
        "recidive" => row.recidive.to_string().into_any(),
        _ => match row.by.clone() {
            // L'identificativo dell'amministratore non serve a chi legge.
            Some(_) => "Amministratore".into_any(),
            None => view! { <span class="text-muted-foreground">"Automatico"</span> }.into_any(),
        },
    }
}

/// Blocchi attivi, con sblocco.
#[component]
fn ActiveBans(rows: Vec<BanRow>) -> impl IntoView {
    let total = rows.len();
    let list = if total == 0 {
        view! {
            <EmptyLine
                title="Nessun blocco attivo"
                description="Gli indirizzi che superano le soglie del rilevamento compaiono qui, con la scadenza."
            />
        }
        .into_any()
    } else {
        let actions = Arc::new(|row: &BanRow| view! { <Unban row=row.clone() /> }.into_any());
        view! {
            <ListGrid
                label="Blocchi attivi"
                columns=ban_columns(true)
                rows=Signal::stored(rows)
                row_key=Arc::new(|row: &BanRow| row.id.clone())
                cell=Arc::new(ban_cell)
                row_href=Arc::new(|_: &BanRow| None)
                actions=actions
                actions_width=100
                empty=|| "Nessun blocco."
                unbounded=true
            />
        }
        .into_any()
    };
    view! {
        <section aria-label="Blocchi attivi" class="flex flex-col gap-2">
            <SectionTitle
                title="Blocchi attivi"
                description="Un blocco automatico vale solo per la famiglia che l'ha generato (telefoni o web) e scade da solo."
                count=Some(total)
            />
            {list}
        </section>
    }
    .into_any()
}

/// «Sblocca»: un clic con conferma.
#[component]
fn Unban(row: BanRow) -> impl IntoView {
    let remove = ServerAction::<PlatformSecurityBanRemove>::new();
    let hydrated = use_hydrated();
    let pending = remove.pending();
    report_errors(remove);
    let title = format!("Sbloccare {}?", row.ip);
    let id = row.id;
    let form: ChildrenFn = Arc::new(move || {
        let id = id.clone();
        view! {
            <ActionForm action=remove>
                <input type="hidden" name="id" value=id />
                <Button
                    attr:r#type="submit"
                    attr:data-dialog-close=use_dialog_trigger_id()
                    attr:disabled=move || !hydrated.get() || pending.get()
                >
                    "Sblocca"
                </Button>
            </ActionForm>
        }
        .into_any()
    });
    view! {
        <ConfirmDialog
            trigger="Sblocca"
            trigger_variant=ButtonVariant::Outline
            title=title
            description="L'indirizzo può subito riprovare. Se sbaglia ancora, il rilevamento lo bloccherà di nuovo e con una durata più lunga."
            pending=Signal::from(pending)
            form=form
        />
    }
    .into_any()
}

/// Modulo del blocco manuale.
#[component]
fn ManualBan() -> impl IntoView {
    let add = ServerAction::<PlatformSecurityBanAdd>::new();
    let error = Signal::derive(move || add.value().get().and_then(Result::err));
    let pending = add.pending();
    let durations: Vec<(String, String)> = BAN_CHOICES
        .iter()
        .filter(|seconds| (MANUAL_BAN_MIN_S..=MANUAL_BAN_MAX_S).contains(*seconds))
        .map(|seconds| (seconds.to_string(), duration_label(*seconds)))
        .collect();
    let scopes: Vec<(String, String)> = SCOPES
        .iter()
        .rev()
        .map(|(value, label)| (value.to_string(), label.to_string()))
        .collect();
    view! {
        <section aria-label="Blocca un indirizzo" class="flex flex-col gap-2">
            <SectionCard
                title="Blocca un indirizzo"
                description="Un blocco manuale non tocca gli indirizzi fidati. Non puoi bloccare l'indirizzo da cui stai lavorando."
            >
                <ActionForm action=add>
                    <div class="flex flex-col gap-3">
                        {move || {
                            general_error(error.get(), &["ip", "duration_s", "scope"])
                                .map(|error| view! { <ErrorAlert error=error tenant=LOGIN /> })
                        }}
                        <div class="grid gap-4 md:grid-cols-2 xl:grid-cols-[1fr_12rem_12rem_auto] xl:items-start">
                            <TextField
                                name="ip"
                                label="Indirizzo IP"
                                required=true
                                placeholder="203.0.113.9"
                                hint="Un solo indirizzo, IPv4 o IPv6."
                                error=error
                            />
                            <SelectField name="duration_s" label="Durata" options=durations selected="86400" />
                            <SelectField name="scope" label="Vale per" options=scopes selected="tutti" />
                            <Button class="xl:mt-7" attr:r#type="submit" attr:disabled=move || pending.get()>
                                {move || if pending.get() { "Blocco…" } else { "Blocca" }}
                            </Button>
                        </div>
                    </div>
                </ActionForm>
            </SectionCard>
        </section>
    }
    .into_any()
}

/// Storico dei 30 giorni, anche dei blocchi finiti.
#[component]
fn BanHistory(rows: Vec<BanRow>) -> impl IntoView {
    let total = rows.len();
    let list = if total == 0 {
        view! { <EmptyLine title="Nessun blocco negli ultimi 30 giorni" description="I blocchi finiti restano qui per 30 giorni." /> }
            .into_any()
    } else {
        view! {
            <ListGrid
                label="Storico dei blocchi"
                columns=ban_columns(false)
                rows=Signal::stored(rows)
                row_key=Arc::new(|row: &BanRow| row.id.clone())
                cell=Arc::new(ban_cell)
                row_href=Arc::new(|_: &BanRow| None)
                empty=|| "Nessun blocco."
                unbounded=true
            />
        }
        .into_any()
    };
    view! {
        <section aria-label="Storico dei blocchi" data-name="BanHistory" class="flex flex-col gap-2">
            <SectionTitle
                title="Storico dei 30 giorni"
                description="Tutti i blocchi degli ultimi 30 giorni, anche quelli finiti."
                count=Some(total)
            />
            {list}
        </section>
    }
    .into_any()
}

/// Campi di una regola: attivazione, soglia e finestra.
#[component]
fn RuleFields(
    prefix: &'static str,
    label: &'static str,
    enabled: bool,
    threshold: u32,
    window: u32,
    description: &'static str,
    error: Signal<Option<ManageError>>,
) -> impl IntoView {
    // I nomi dei campi sono `<regola>_enabled`, `_threshold` e `_window`.
    let (enabled_name, threshold_name, window_name) = match prefix {
        "sip_password" => (
            "sip_password_enabled",
            "sip_password_threshold",
            "sip_password_window",
        ),
        "sip_scan" => ("sip_scan_enabled", "sip_scan_threshold", "sip_scan_window"),
        "prov_scan" => (
            "prov_scan_enabled",
            "prov_scan_threshold",
            "prov_scan_window",
        ),
        _ => (
            "web_login_enabled",
            "web_login_threshold",
            "web_login_window",
        ),
    };
    view! {
        <div data-name="RuleFields">
            <Card size=CardSize::Sm class="gap-3 rounded-md p-3 shadow-none">
                <CheckField name=enabled_name label=label description=description checked=enabled />
                <div class="mt-auto grid gap-4 sm:grid-cols-2">
                    <TextField
                        name=threshold_name
                        label=THRESHOLD_LABEL
                        value=threshold.to_string()
                        required=true
                        input_type=InputType::Number
                        min="1"
                        max="1000"
                        hint="Eventi che fanno scattare il blocco, da 1 a 1000."
                        error=error
                    />
                    <TextField
                        name=window_name
                        label=WINDOW_LABEL
                        value=window.to_string()
                        required=true
                        input_type=InputType::Number
                        min="1"
                        max="1440"
                        hint="Per quanti minuti si contano, da 1 a 1440."
                        error=error
                    />
                </div>
            </Card>
        </div>
    }
    .into_any()
}

/// Impostazioni del rilevamento: regole, durate dei blocchi e memoria delle
/// recidive.
#[component]
fn DetectionForm(settings: DetectionSettings) -> impl IntoView {
    let save = ServerAction::<PlatformSecuritySettingsSave>::new();
    let error = Signal::derive(move || save.value().get().and_then(Result::err));
    let pending = save.pending();
    view! {
        <section aria-label="Rilevamento delle intrusioni" data-name="DetectionSettings" class="flex flex-col gap-2">
            <SectionCard
                title="Rilevamento delle intrusioni"
                description="Quando un indirizzo supera la soglia di una regola nella sua finestra, viene bloccato. Le durate crescono a ogni recidiva, fino al massimo."
            >
                <ActionForm action=save>
                    <div class="flex flex-col gap-4">
                        {move || {
                            general_error(
                                error.get(),
                                &[
                                    "sip_password_threshold",
                                    "sip_password_window",
                                    "sip_scan_threshold",
                                    "sip_scan_window",
                                    "web_login_threshold",
                                    "web_login_window",
                                    "prov_scan_threshold",
                                    "prov_scan_window",
                                    "ban_base_min",
                                    "ban_max_min",
                                    "recidive_min",
                                ],
                            )
                            .map(|error| view! { <ErrorAlert error=error tenant=LOGIN /> })
                        }}
                        <div class="grid gap-4 lg:grid-cols-2 2xl:grid-cols-4">
                            <RuleFields
                                prefix="sip_password"
                                label=RULES[0].1
                                enabled=settings.sip_password.enabled
                                threshold=settings.sip_password.threshold
                                window=settings.sip_password.window_min
                                description="Password sbagliate o reti non ammesse di un interno. Con almeno un accesso riuscito nelle ultime 24 ore la soglia è quadruplicata."
                                error=error
                            />
                            <RuleFields
                                prefix="sip_scan"
                                label=RULES[1].1
                                enabled=settings.sip_scan.enabled
                                threshold=settings.sip_scan.threshold
                                window=settings.sip_scan.window_min
                                description="Tentativi su interni che non esistono: chi cerca account da indovinare."
                                error=error
                            />
                            <RuleFields
                                prefix="web_login"
                                label=RULES[2].1
                                enabled=settings.web_login.enabled
                                threshold=settings.web_login.threshold
                                window=settings.web_login.window_min
                                description="Accessi falliti al pannello, dei tenant e della piattaforma."
                                error=error
                            />
                            <RuleFields
                                prefix="prov_scan"
                                label=RULES[3].1
                                enabled=settings.prov_scan.enabled
                                threshold=settings.prov_scan.threshold
                                window=settings.prov_scan.window_min
                                description="Richieste di provisioning con un token o un file che non esistono: chi cerca le configurazioni dei telefoni."
                                error=error
                            />
                        </div>
                        <div class="grid gap-4 md:grid-cols-3">
                            <TextField
                                name="ban_base_min"
                                label=BAN_BASE_LABEL
                                value=(settings.ban_base_s / 60).to_string()
                                required=true
                                input_type=InputType::Number
                                min="1"
                                max="10080"
                                hint="Da 1 minuto a 7 giorni (10080 minuti)."
                                error=error
                            />
                            <TextField
                                name="ban_max_min"
                                label=BAN_MAX_LABEL
                                value=(settings.ban_max_s / 60).to_string()
                                required=true
                                input_type=InputType::Number
                                min="60"
                                max="43200"
                                hint="Da 1 ora a 30 giorni (43200 minuti)."
                                error=error
                            />
                            <TextField
                                name="recidive_min"
                                label=RECIDIVE_LABEL
                                value=(settings.recidive_s / 60).to_string()
                                required=true
                                input_type=InputType::Number
                                min="60"
                                max="43200"
                                hint="Per quanto tempo un indirizzo già bloccato conta come recidivo, da 1 ora a 30 giorni."
                                error=error
                            />
                        </div>
                        <div>
                            <Button attr:r#type="submit" attr:disabled=move || pending.get()>
                                {move || if pending.get() { "Salvataggio…" } else { "Salva impostazioni" }}
                            </Button>
                        </div>
                    </div>
                </ActionForm>
            </SectionCard>
        </section>
    }
    .into_any()
}

// --- Eventi -----------------------------------------------------------------

/// Scheda «Eventi».
#[component]
fn EventsTab(rows: Vec<EventView>) -> impl IntoView {
    let total = rows.len();
    let columns = vec![
        GridColumn::new("at", "Ora", 230).class("tabular-nums"),
        GridColumn::new("source", "Fonte", 110),
        GridColumn::new("rule", "Regola", 230),
        GridColumn::new("ip", "Indirizzo", 190).class("font-mono"),
        GridColumn::new("outcome", "Esito", 260).grow(),
    ];
    let cell = Arc::new(|row: &EventView, column: &'static str| match column {
        "at" => format_restart(row.at_unix).into_any(),
        "source" => if row.source == "sip" {
            "Telefoni"
        } else if row.source == crate::security::API_SOURCE {
            crate::security::API_SOURCE_LABEL
        } else {
            "Web"
        }
        .into_any(),
        "rule" => match &row.rule {
            Some(rule) => label_of(&RULES, rule).into_any(),
            None => {
                view! { <span class="text-muted-foreground">"Accesso riuscito"</span> }.into_any()
            }
        },
        "ip" => row.ip.clone().into_any(),
        _ => {
            let (variant, class) = match row.outcome.as_str() {
                "blocco" => tone(Tone::Bad),
                "contato" => tone(Tone::Warn),
                _ => tone(Tone::Plain),
            };
            let label = label_of(&OUTCOMES, &row.outcome);
            view! { <Badge variant=variant class=class>{label}</Badge> }.into_any()
        }
    });
    let list = if total == 0 {
        view! {
            <EmptyLine
                title="Nessun evento"
                description="Gli eventi del rilevamento compaiono qui man mano che arrivano."
            />
        }
        .into_any()
    } else {
        view! {
            <ListGrid
                label="Eventi"
                columns=columns
                rows=Signal::stored(rows)
                row_key=Arc::new(|row: &EventView| format!("{}-{}-{}", row.at_unix, row.ip, row.outcome))
                cell=cell
                row_href=Arc::new(|_: &EventView| None)
                empty=|| "Nessun evento."
                unbounded=true
            />
        }
        .into_any()
    };
    view! {
        <section aria-label="Eventi" data-name="EventsTab" class="flex flex-col gap-2">
            <SectionTitle
                title="Eventi del rilevamento"
                description="Gli ultimi 500 eventi, dal più recente. Stanno in memoria e si perdono al riavvio; non riportano mai gli account."
                count=Some(total)
            />
            {list}
        </section>
    }
    .into_any()
}

// --- Controllo --------------------------------------------------------------

/// Scheda «Controllo»: gli esiti e «Ricontrolla», che ricarica la pagina
/// sulla stessa scheda e rilegge il controllo.
#[component]
fn CheckTab(result: Result<Vec<CheckRow>, ManageError>) -> impl IntoView {
    let recheck = link_button_class(ButtonVariant::Outline);
    let content = match result {
        Ok(rows) => {
            let errors = rows.iter().filter(|row| row.level == "errore").count();
            let warnings = rows.iter().filter(|row| row.level == "avviso").count();
            let summary = format!(
                "{} {}, {} {}.",
                errors,
                if errors == 1 { "errore" } else { "errori" },
                warnings,
                if warnings == 1 { "avviso" } else { "avvisi" },
            );
            let items = rows
                .into_iter()
                .map(|row| view! { <CheckItem row=row /> })
                .collect_view();
            view! {
                <p data-name="CheckSummary" class="text-sm text-muted-foreground">{summary}</p>
                <ul class="flex flex-col gap-2">{items}</ul>
            }
            .into_any()
        }
        Err(error) => view! { <ErrorAlert error=error tenant=LOGIN /> }.into_any(),
    };
    view! {
        <section aria-label="Controllo" data-name="CheckTab" class="flex flex-col gap-3">
            <div class="flex flex-wrap items-center justify-between gap-2">
                <SectionTitle
                    title="Controllo dell'hardening"
                    description="Le stesse verifiche del comando check-security. Le verifiche non cambiano nulla."
                    count=None
                />
                <a
                    data-name="RecheckButton"
                    href="/platform/admin/security?scheda=controllo"
                    rel="external"
                    class=recheck
                >
                    "Ricontrolla"
                </a>
            </div>
            {content}
        </section>
    }
    .into_any()
}

/// Un controllo: esito, titolo e, se non è ok, come rimediare.
#[component]
fn CheckItem(row: CheckRow) -> impl IntoView {
    let (tone_of, class) = match row.level.as_str() {
        "errore" => (Tone::Bad, "border-destructive/50"),
        "avviso" => (Tone::Warn, "border-amber-500/50"),
        _ => (Tone::Good, ""),
    };
    let (variant, badge_class) = tone(tone_of);
    let level = label_of(&CHECK_LEVELS, &row.level);
    let remedy = (!row.remedy.is_empty()).then(|| {
        view! { <AlertDescription>{row.remedy.clone()}</AlertDescription> }
    });
    view! {
        <li data-name="CheckItem" data-level=row.level.clone()>
            <Alert class=class>
                <AlertTitle class="flex flex-wrap items-center gap-2">
                    <Badge variant=variant class=badge_class>{level}</Badge>
                    {row.title}
                </AlertTitle>
                {remedy}
            </Alert>
        </li>
    }
    .into_any()
}
