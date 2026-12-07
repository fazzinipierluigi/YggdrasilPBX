//! Pagina «Backup» della piattaforma (`/platform/admin/backup`, Fase 2,
//! pezzo 8, §8.3 della spec), in tre parti:
//! - scheda **Stato**: ultimo esito, prossimo backup pianificato, avviso
//!   «chiave di recupero non salvata», «Esegui ora» e «Mostra chiave di
//!   recupero» (con conferma);
//! - scheda **Pianificazione**: i campi del §6.1;
//! - tabella **Backup**, sotto le schede: data, tipo, dimensione, tenant e
//!   le azioni Scarica (la rotta REST con la sessione del pannello),
//!   Ripristina un tenant (scelta del tenant e slug digitato) e Cancella.
//!
//! Testi, etichette e validazioni sono quelli di `crate::backup`, condivisi
//! con la TUI. Le azioni sono moduli (`ActionForm`); dopo un'azione riuscita
//! la pagina si ricarica con l'avviso e il toast dell'esito (`?esito=…`).
//! La chiave di recupero arriva solo dalla risposta della server function,
//! dopo la conferma: non è mai nell'HTML della pagina.

use crate::backup::{
    ACTIONS, CANCEL, COLUMN_DATE, COLUMN_KIND, COLUMN_NAME, COLUMN_SIZE, COLUMN_TENANTS,
    CONFIRM_RUN, CONFIRM_SHOW_KEY, DELETE, DISABLED_NOTICE, DOWNLOAD, DURATION_LABEL, ERROR_LABEL,
    KEEP_HINT, KEEP_LABEL, KEEP_MAX, KEEP_MIN, KEY_MARKED_SAVED, KEY_NOT_SAVED, KEY_SAVED_BUTTON,
    KEY_SHOWN_HINT, LAST_OUTCOME_LABEL, LOADING, NEXT_LABEL, NO_BACKUPS, NO_NEXT, NO_OUTCOME,
    OUTCOME_FAILED, OUTCOME_OK, PAGE_DESCRIPTION, PAGE_TITLE, RECOVERY_KEY_LABEL,
    RESTORE_SLUG_LABEL, RESTORE_TENANT, RESTORE_TENANT_LABEL, RUN_NOW, SAVE_SETTINGS, SAVING,
    SCHEDULED_LABEL, SETTINGS_SAVED, SHOW_KEY, TAB_SCHEDULE, TAB_STATUS, TABLE_DESCRIPTION,
    TABLE_TITLE, TIME_LABEL, VOICEMAIL_LABEL, confirm_delete, confirm_restore, duration_label,
    is_backup_name, kind_label, restore_confirmed, restored, run_started, safety_backup,
    size_label, tenants_label,
};
use crate::components::ui::alert::{Alert, AlertDescription, AlertTitle};
use crate::components::ui::alert_dialog::{
    AlertDialog, AlertDialogBody, AlertDialogClose, AlertDialogContent, AlertDialogDescription,
    AlertDialogFooter, AlertDialogHeader, AlertDialogTitle, AlertDialogTrigger,
};
use crate::components::ui::badge::{Badge, BadgeVariant};
use crate::components::ui::button::{Button, ButtonClass, ButtonSize, ButtonVariant};
use crate::components::ui::dialog::use_dialog_trigger_id;
use crate::components::ui::empty::{Empty, EmptyDescription, EmptyHeader, EmptyTitle};
use crate::components::ui::field::{Field, FieldDescription, FieldLabel};
use crate::components::ui::input::{Input, InputType};
use crate::components::ui::select_native::SelectNative;
use crate::components::ui::table::{
    Table, TableBody, TableCell, TableHead, TableHeader, TableRow, TableWrapper,
};
use crate::components::ui::tabs::{Tabs, TabsContent, TabsList, TabsTrigger, TabsVariant};
use crate::pages::dashboard::format_restart;
use crate::pages::manage::{
    CheckField, CopyField, ErrorAlert, Loading, NoScriptNotice, SectionCard, SuccessNotice,
    TextField, general_error, use_hydrated,
};
use crate::pages::{PageHeader, PlatformShell};
use crate::server::{
    BackupFileRow, BackupOutcomeView, BackupSettingsView, BackupStatusView, ManageError,
    PlatformBackupDelete, PlatformBackupKeySaved, PlatformBackupRestore, PlatformBackupRevealKey,
    PlatformBackupRun, PlatformBackupSettingsSave, REVEAL_CONFIRMATION, platform_backup_status,
};
use icons::{ArchiveRestore, Download, Trash2};
use leptos::form::ActionForm;
use leptos::prelude::*;
use leptos_router::hooks::use_query_map;
use std::sync::Arc;
use tw_merge::IntoTailwindClass;

/// Tenant per il collegamento «Accedi di nuovo» degli avvisi:
/// `/platform/login`.
const LOGIN: &str = "platform";
/// Percorso della pagina.
pub const PAGE_PATH: &str = "/platform/admin/backup";

/// Le schede: valore dell'URL ed etichetta.
pub const TABS: [(&str, &str); 2] = [("stato", TAB_STATUS), ("pianificazione", TAB_SCHEDULE)];

/// Pagina dopo un'azione riuscita: scheda, esito e, se servono al testo,
/// il nome di un backup e lo slug di un tenant.
pub fn done_path(tab: &str, outcome: &str, file: Option<&str>, tenant: Option<&str>) -> String {
    let mut path = format!("{PAGE_PATH}?scheda={tab}&esito={outcome}");
    if let Some(file) = file.filter(|file| is_backup_name(file)) {
        path.push_str("&file=");
        path.push_str(file);
    }
    if let Some(tenant) = tenant.filter(|tenant| is_slug(tenant)) {
        path.push_str("&tenant=");
        path.push_str(tenant);
    }
    path
}

/// Uno slug di tenant (minuscole, cifre, `-` e `_`, al massimo 63
/// caratteri): solo così entra nell'avviso.
fn is_slug(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= 63
        && text
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
}

/// Avviso dell'esito dall'URL: solo esiti noti, nomi di backup e slug
/// controllati, perché l'URL lo può scrivere chiunque.
pub fn backup_notice(
    outcome: Option<&str>,
    file: Option<&str>,
    tenant: Option<&str>,
) -> Option<String> {
    let file = file.filter(|file| is_backup_name(file));
    let tenant = tenant.filter(|tenant| is_slug(tenant));
    let text = match outcome? {
        "impostazioni_salvate" => SETTINGS_SAVED.to_string(),
        "backup_avviato" => run_started(file?),
        "backup_cancellato" => crate::backup::DELETED.to_string(),
        "chiave_salvata" => KEY_MARKED_SAVED.to_string(),
        outcome @ ("tenant_ripristinato" | crate::backup::RESTORE_WARNING_OUTCOME) => {
            let mut text = restored(tenant?);
            if let Some(file) = file {
                text.push_str(". ");
                text.push_str(&safety_backup(file));
            }
            if outcome == crate::backup::RESTORE_WARNING_OUTCOME {
                text.push_str(". Attenzione: ");
                text.push_str(crate::backup::RESTORE_TLS_OFF_WARNING);
            }
            text
        }
        _ => return None,
    };
    Some(text)
}

/// La scheda dall'URL; «Stato» se manca o non è nota.
pub fn tab_of(value: Option<&str>) -> &'static str {
    value
        .and_then(|value| TABS.iter().find(|(tab, _)| *tab == value))
        .map_or(TABS[0].0, |(tab, _)| *tab)
}

/// Backup della piattaforma (sessione di piattaforma).
#[component]
pub fn BackupPage() -> impl IntoView {
    let query = use_query_map().read_untracked();
    let notice = backup_notice(
        query.get("esito").as_deref(),
        query.get("file").as_deref(),
        query.get("tenant").as_deref(),
    );
    let tab = tab_of(query.get("scheda").as_deref());
    let status = Resource::new(|| (), |_| platform_backup_status());
    view! {
        <PlatformShell>
            <div class="flex flex-col gap-3">
                <PageHeader title=PAGE_TITLE description=PAGE_DESCRIPTION />
                {notice.map(|message| view! { <SuccessNotice message=message /> })}
                <NoScriptNotice />
                <Suspense fallback=Loading>
                    {move || {
                        Suspend::new(async move {
                            match status.await {
                                Ok(view) => view! { <BackupView tab=tab status=view /> }.into_any(),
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

/// Errore dell'ultima azione dei dialoghi, mostrato sopra le schede.
#[derive(Clone, Copy)]
struct ActionError(RwSignal<Option<ManageError>>);

/// Riporta nell'avviso della pagina l'errore di `action`.
fn report_errors<A, T>(action: ServerAction<A>)
where
    A: leptos::server_fn::ServerFn<Output = T, Error = ManageError> + Send + Sync + Clone + 'static,
    T: Send + Sync + Clone + 'static,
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

/// Schede «Stato» e «Pianificazione» e, sotto, la tabella dei backup.
#[component]
pub fn BackupView(tab: &'static str, status: BackupStatusView) -> impl IntoView {
    let error = RwSignal::new(None::<ManageError>);
    provide_context(ActionError(error));
    let BackupStatusView {
        impostazioni,
        chiave_salvata,
        ultimo_esito,
        prossimo_unix,
        file,
        disabled,
    } = status;
    view! {
        {move || error.get().map(|error| view! { <ErrorAlert error=error tenant=LOGIN /> })}
        <Tabs default_value=tab class="w-full gap-3">
            <TabsList variant=TabsVariant::Line class="w-full flex-wrap justify-start">
                {TABS
                    .iter()
                    .map(|(value, label)| view! { <TabsTrigger value=*value>{*label}</TabsTrigger> })
                    .collect_view()}
            </TabsList>
            <TabsContent value="stato" class="w-full">
                <StatusTab outcome=ultimo_esito next=prossimo_unix key_saved=chiave_salvata disabled=disabled />
            </TabsContent>
            <TabsContent value="pianificazione" class="w-full">
                <ScheduleTab settings=impostazioni />
            </TabsContent>
        </Tabs>
        <BackupTable rows=file />
    }
    .into_any()
}

/// Dialogo di conferma: `form` costruisce il modulo (campi nascosti e
/// invio) dentro il dialogo, dove `use_dialog_trigger_id` vale.
#[component]
fn ConfirmDialog(
    trigger: &'static str,
    trigger_variant: ButtonVariant,
    #[prop(into)] title: String,
    #[prop(into)] description: String,
    #[prop(optional, into)] pending: Option<Signal<bool>>,
    /// Pulsante a icona (righe della tabella): `trigger` resta il nome per
    /// i lettori di schermo e il suggerimento.
    #[prop(optional)]
    icon: Option<ViewFn>,
    form: ChildrenFn,
) -> impl IntoView {
    // Il pulsante si costruisce dentro `AlertDialog`, dove c'è il suo
    // contesto.
    view! {
        <AlertDialog>
            <DialogTriggerButton
                trigger=trigger
                trigger_variant=trigger_variant
                pending=pending
                icon=icon
            />
            <AlertDialogContent class="max-w-lg">
                <AlertDialogBody>
                    <AlertDialogHeader>
                        <AlertDialogTitle>{title}</AlertDialogTitle>
                        <AlertDialogDescription>{description}</AlertDialogDescription>
                    </AlertDialogHeader>
                    <AlertDialogFooter>
                        <AlertDialogClose>{CANCEL}</AlertDialogClose>
                        {form()}
                    </AlertDialogFooter>
                </AlertDialogBody>
            </AlertDialogContent>
        </AlertDialog>
    }
    .into_any()
}

/// Pulsante che apre un [`ConfirmDialog`]: testo, o icona con il testo per i
/// lettori di schermo.
#[component]
fn DialogTriggerButton(
    trigger: &'static str,
    trigger_variant: ButtonVariant,
    pending: Option<Signal<bool>>,
    icon: Option<ViewFn>,
) -> impl IntoView {
    match icon {
        Some(icon) => view! {
            <AlertDialogTrigger variant=trigger_variant size=ButtonSize::IconSm attr:title=trigger>
                {icon.run()}
                <span class="sr-only">{trigger}</span>
            </AlertDialogTrigger>
        }
        .into_any(),
        None => view! {
            <AlertDialogTrigger variant=trigger_variant size=ButtonSize::Sm>
                {move || if pending.is_some_and(|pending| pending.get()) { LOADING } else { trigger }}
            </AlertDialogTrigger>
        }
        .into_any(),
    }
}

/// Titolo e descrizione di una sezione.
#[component]
fn SectionTitle(
    title: &'static str,
    #[prop(into)] description: String,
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

// --- Stato -------------------------------------------------------------------

/// Una voce dello stato: etichetta e valore.
#[component]
fn StatusItem(label: &'static str, children: Children) -> impl IntoView {
    view! {
        <div class="flex min-w-0 flex-col gap-1">
            <dt class="text-xs text-muted-foreground">{label}</dt>
            <dd class="min-w-0 break-words text-sm">{children()}</dd>
        </div>
    }
}

/// Scheda «Stato».
#[component]
fn StatusTab(
    outcome: Option<BackupOutcomeView>,
    next: Option<i64>,
    key_saved: bool,
    /// Backup interni disattivati: al posto dell'avviso sulla chiave,
    /// `DISABLED_NOTICE` (§8.3 della spec).
    disabled: bool,
) -> impl IntoView {
    let last = match outcome {
        None => view! { <span class="text-muted-foreground">{NO_OUTCOME}</span> }.into_any(),
        Some(outcome) => view! { <OutcomeSummary outcome=outcome /> }.into_any(),
    };
    let next = next.map_or_else(|| NO_NEXT.to_string(), format_restart);
    view! {
        <div class="flex flex-col gap-4" data-name="BackupStatus">
            {if disabled {
                Some(view! { <DisabledNotice /> }.into_any())
            } else {
                (!key_saved).then(|| view! { <KeyWarning /> }.into_any())
            }}
            <SectionCard title=LAST_OUTCOME_LABEL>
                <div class="flex flex-col gap-4">
                    {last}
                    <dl class="grid gap-3 sm:grid-cols-2">
                        <StatusItem label=NEXT_LABEL>{next}</StatusItem>
                    </dl>
                    <div class="flex flex-wrap items-center gap-2">
                        <RunNow />
                        <RevealKey />
                    </div>
                </div>
            </SectionCard>
        </div>
    }
    .into_any()
}

/// Esito dell'ultimo backup.
#[component]
fn OutcomeSummary(outcome: BackupOutcomeView) -> impl IntoView {
    let (variant, class, label) = if outcome.riuscito {
        (BadgeVariant::Default, "", OUTCOME_OK)
    } else {
        (
            BadgeVariant::Outline,
            "border-destructive text-destructive",
            OUTCOME_FAILED,
        )
    };
    let size = outcome.dimensione.map(size_label);
    view! {
        <div class="flex flex-col gap-3" data-name="LastOutcome" data-ok=outcome.riuscito.to_string()>
            <div class="flex flex-wrap items-center gap-2 text-sm">
                <Badge variant=variant class=class>{label}</Badge>
                <span>{format_restart(outcome.at_unix)}</span>
            </div>
            <dl class="grid gap-3 sm:grid-cols-2 xl:grid-cols-4">
                <StatusItem label=DURATION_LABEL>{duration_label(outcome.durata_ms)}</StatusItem>
                {size.map(|size| view! { <StatusItem label=COLUMN_SIZE>{size}</StatusItem> })}
                {outcome
                    .file
                    .map(|file| {
                        view! {
                            <StatusItem label=COLUMN_NAME>
                                <span class="break-all font-mono text-xs">{file}</span>
                            </StatusItem>
                        }
                    })}
            </dl>
            {outcome
                .errore
                .map(|error| {
                    view! {
                        <Alert class="border-destructive/50 text-destructive">
                            <AlertTitle>{ERROR_LABEL}</AlertTitle>
                            <AlertDescription>{error}</AlertDescription>
                        </Alert>
                    }
                })}
        </div>
    }
    .into_any()
}

/// Avviso dei backup interni disattivati (pianificati spenti e nessun
/// backup): si può usare un sistema esterno.
#[component]
fn DisabledNotice() -> impl IntoView {
    view! {
        <Alert attr:role="status" attr:data-name="BackupsDisabled">
            <AlertDescription>{DISABLED_NOTICE}</AlertDescription>
        </Alert>
    }
    .into_any()
}

/// Avviso «chiave non salvata» con «Ho salvato la chiave».
#[component]
fn KeyWarning() -> impl IntoView {
    let saved = ServerAction::<PlatformBackupKeySaved>::new();
    let pending = saved.pending();
    report_errors(saved);
    view! {
        <Alert class="border-amber-500/60 text-amber-800 dark:text-amber-300" attr:role="alert" attr:data-name="KeyNotSaved">
            <AlertDescription>
                <div class="flex flex-col gap-3">
                    <p>{KEY_NOT_SAVED}</p>
                    <ActionForm action=saved>
                        <input type="hidden" name="salvata" value="true" />
                        <Button
                            variant=ButtonVariant::Outline
                            size=ButtonSize::Sm
                            attr:r#type="submit"
                            attr:disabled=move || pending.get()
                        >
                            {KEY_SAVED_BUTTON}
                        </Button>
                    </ActionForm>
                </div>
            </AlertDescription>
        </Alert>
    }
    .into_any()
}

/// «Esegui ora», con conferma.
#[component]
fn RunNow() -> impl IntoView {
    let run = ServerAction::<PlatformBackupRun>::new();
    let hydrated = use_hydrated();
    let pending = run.pending();
    report_errors(run);
    let form: ChildrenFn = Arc::new(move || {
        view! {
            <ActionForm action=run>
                <Button
                    attr:r#type="submit"
                    attr:data-dialog-close=use_dialog_trigger_id()
                    attr:disabled=move || !hydrated.get() || pending.get()
                >
                    {RUN_NOW}
                </Button>
            </ActionForm>
        }
        .into_any()
    });
    view! {
        <ConfirmDialog
            trigger=RUN_NOW
            trigger_variant=ButtonVariant::Default
            title="Eseguire un backup adesso?"
            description=CONFIRM_RUN
            pending=Signal::from(pending)
            form=form
        />
    }
    .into_any()
}

/// «Mostra chiave di recupero»: dopo la conferma la chiave arriva dalla
/// server function e si mostra qui, solo nel client.
#[component]
fn RevealKey() -> impl IntoView {
    let reveal = ServerAction::<PlatformBackupRevealKey>::new();
    let hydrated = use_hydrated();
    let pending = reveal.pending();
    report_errors(reveal);
    let form: ChildrenFn = Arc::new(move || {
        view! {
            <ActionForm action=reveal>
                <input type="hidden" name="conferma" value=REVEAL_CONFIRMATION />
                <Button
                    attr:r#type="submit"
                    attr:data-dialog-close=use_dialog_trigger_id()
                    attr:disabled=move || !hydrated.get() || pending.get()
                >
                    {SHOW_KEY}
                </Button>
            </ActionForm>
        }
        .into_any()
    });
    let key = move || {
        reveal.value().get().and_then(Result::ok).map(|key| {
            view! {
                <div class="flex w-full flex-col gap-3" data-name="RecoveryKey">
                    <Alert class="border-amber-500/60 text-amber-800 dark:text-amber-300" attr:role="alert">
                        <AlertTitle>{SHOW_KEY}</AlertTitle>
                        <AlertDescription>{KEY_SHOWN_HINT}</AlertDescription>
                    </Alert>
                    <CopyField label=RECOVERY_KEY_LABEL id="recovery-key" value=key.chiave />
                </div>
            }
        })
    };
    view! {
        <ConfirmDialog
            trigger=SHOW_KEY
            trigger_variant=ButtonVariant::Outline
            title="Mostrare la chiave di recupero?"
            description=CONFIRM_SHOW_KEY
            pending=Signal::from(pending)
            form=form
        />
        {key}
    }
    .into_any()
}

// --- Pianificazione ----------------------------------------------------------

/// Scheda «Pianificazione»: i campi del §6.1.
#[component]
fn ScheduleTab(settings: BackupSettingsView) -> impl IntoView {
    let save = ServerAction::<PlatformBackupSettingsSave>::new();
    let error = Signal::derive(move || save.value().get().and_then(Result::err));
    let pending = save.pending();
    view! {
        <section aria-label=TAB_SCHEDULE data-name="BackupSchedule" class="flex flex-col gap-2">
            <SectionCard
                title=TAB_SCHEDULE
                description="Il backup pianificato parte ogni giorno all'ora scelta, nell'ora locale del server."
            >
                <ActionForm action=save>
                    <div class="flex flex-col gap-4">
                        {move || {
                            general_error(error.get(), &["ora", "conserva"])
                                .map(|error| view! { <ErrorAlert error=error tenant=LOGIN /> })
                        }}
                        <div class="grid gap-4 md:grid-cols-2">
                            <CheckField
                                name="pianificato"
                                label=SCHEDULED_LABEL
                                description="Spento, si fanno solo i backup manuali."
                                checked=settings.pianificato
                            />
                            <CheckField
                                name="includi_segreterie"
                                label=VOICEMAIL_LABEL
                                description="I messaggi delle caselle vocali possono occupare molto spazio."
                                checked=settings.includi_segreterie
                            />
                            <TextField
                                name="ora"
                                label=TIME_LABEL
                                value=settings.ora.clone()
                                required=true
                                pattern="[0-2][0-9]:[0-5][0-9]"
                                maxlength=5
                                placeholder="02:30"
                                hint="Per esempio 02:30."
                                error=error
                            />
                            <TextField
                                name="conserva"
                                label=KEEP_LABEL
                                value=settings.conserva.to_string()
                                required=true
                                input_type=InputType::Number
                                min=KEEP_MIN_TEXT
                                max=KEEP_MAX_TEXT
                                hint=KEEP_HINT
                                error=error
                            />
                        </div>
                        <div>
                            <Button attr:r#type="submit" attr:disabled=move || pending.get()>
                                {move || if pending.get() { SAVING } else { SAVE_SETTINGS }}
                            </Button>
                        </div>
                    </div>
                </ActionForm>
            </SectionCard>
        </section>
    }
    .into_any()
}

/// Limiti di `conserva` come testo degli attributi del campo.
const KEEP_MIN_TEXT: &str = "1";
const KEEP_MAX_TEXT: &str = "90";
const _: () = assert!(KEEP_MIN == 1 && KEEP_MAX == 90);

// --- Tabella -----------------------------------------------------------------

/// La tabella dei backup, dal più recente.
#[component]
fn BackupTable(rows: Vec<BackupFileRow>) -> impl IntoView {
    let total = rows.len();
    let list = if total == 0 {
        view! {
            <Empty class="items-start gap-0 p-3 text-left">
                <EmptyHeader class="items-start gap-1">
                    <EmptyTitle class="text-sm">{NO_BACKUPS}</EmptyTitle>
                    <EmptyDescription class="text-xs">"Con «Esegui ora» ne fai uno subito."</EmptyDescription>
                </EmptyHeader>
            </Empty>
        }
        .into_any()
    } else {
        // `Table` del registro e non `ListGrid`: i dialoghi delle righe
        // (ripristino, cancellazione) stanno nelle celle, e la colonna
        // fissa delle azioni della griglia li metterebbe sotto
        // l'intestazione. Su schermi stretti la tabella scorre dentro il
        // suo riquadro.
        let body = rows
            .into_iter()
            .map(|row| view! { <BackupRow row=row /> })
            .collect_view();
        view! {
            <TableWrapper class="max-h-none">
                <Table class="max-w-none">
                    <TableHeader>
                        <TableRow>
                            <TableHead>{COLUMN_DATE}</TableHead>
                            <TableHead>{COLUMN_KIND}</TableHead>
                            <TableHead class="text-right">{COLUMN_SIZE}</TableHead>
                            <TableHead>{COLUMN_TENANTS}</TableHead>
                            <TableHead class="text-right">
                                <span class="sr-only">{ACTIONS}</span>
                            </TableHead>
                        </TableRow>
                    </TableHeader>
                    <TableBody>{body}</TableBody>
                </Table>
            </TableWrapper>
        }
        .into_any()
    };
    view! {
        <section aria-label=TABLE_TITLE data-name="BackupTable" class="mt-3 flex flex-col gap-2">
            <SectionTitle
                title=TABLE_TITLE
                description=TABLE_DESCRIPTION
                count=Some(total)
            />
            {list}
        </section>
    }
    .into_any()
}

/// Una riga della tabella: data (con il nome del file sotto), tipo,
/// dimensione, tenant e azioni.
#[component]
fn BackupRow(row: BackupFileRow) -> impl IntoView {
    let date = row
        .creato_unix
        .map_or_else(|| "—".to_string(), format_restart);
    let (variant, class) = if row.leggibile && row.tipo.is_some() {
        (BadgeVariant::Secondary, "")
    } else {
        (BadgeVariant::Outline, "border-destructive text-destructive")
    };
    let kind = kind_label(row.tipo.as_deref());
    let size = size_label(row.dimensione);
    let tenants = tenants_label(&row.tenants);
    let name = row.nome.clone();
    let key = row.nome.clone();
    view! {
        <TableRow attr:data-name="BackupRow" attr:data-key=key>
            <TableCell class="px-2 py-3">
                <div class="flex flex-col gap-0.5">
                    <span class="whitespace-nowrap">{date}</span>
                    <span class="font-mono text-xs break-all text-muted-foreground">{name}</span>
                </div>
            </TableCell>
            <TableCell class="px-2 py-3">
                <Badge variant=variant class=class>{kind}</Badge>
            </TableCell>
            <TableCell class="px-2 py-3 text-right whitespace-nowrap tabular-nums">{size}</TableCell>
            <TableCell class="px-2 py-3">{tenants}</TableCell>
            <TableCell class="px-2 py-3">
                <RowActions row=row />
            </TableCell>
        </TableRow>
    }
    .into_any()
}

/// Scarica, Ripristina un tenant e Cancella.
#[component]
fn RowActions(row: BackupFileRow) -> impl IntoView {
    let href = format!("/platform/backup/file/{}", row.nome);
    let download = ButtonClass {
        variant: ButtonVariant::Outline,
        size: ButtonSize::IconSm,
    }
    .to_class();
    let restorable = row.leggibile && !row.tenants.is_empty();
    view! {
        <div class="flex flex-nowrap items-center justify-end gap-1">
            <a href=href rel="external" download=row.nome.clone() class=download title=DOWNLOAD data-name="DownloadBackup">
                <Download />
                <span class="sr-only">{DOWNLOAD}</span>
            </a>
            {restorable.then(|| view! { <RestoreTenant row=row.clone() /> })}
            <DeleteBackup name=row.nome.clone() />
        </div>
    }
    .into_any()
}

/// «Cancella», con conferma.
#[component]
fn DeleteBackup(name: String) -> impl IntoView {
    let delete = ServerAction::<PlatformBackupDelete>::new();
    let hydrated = use_hydrated();
    let pending = delete.pending();
    report_errors(delete);
    let description = confirm_delete(&name);
    let form: ChildrenFn = Arc::new(move || {
        let name = name.clone();
        view! {
            <ActionForm action=delete>
                <input type="hidden" name="nome" value=name />
                <Button
                    variant=ButtonVariant::Destructive
                    attr:r#type="submit"
                    attr:data-dialog-close=use_dialog_trigger_id()
                    attr:disabled=move || !hydrated.get() || pending.get()
                >
                    {DELETE}
                </Button>
            </ActionForm>
        }
        .into_any()
    });
    view! {
        <ConfirmDialog
            trigger=DELETE
            trigger_variant=ButtonVariant::Destructive
            title="Cancellare il backup?"
            description=description
            pending=Signal::from(pending)
            icon=ViewFn::from(|| view! { <Trash2 /> })
            form=form
        />
    }
    .into_any()
}

/// «Ripristina un tenant»: scelta del tenant, avviso sulle chiamate e slug
/// da digitare; l'invio si abilita solo con lo slug uguale (il server lo
/// controlla di nuovo).
#[component]
fn RestoreTenant(row: BackupFileRow) -> impl IntoView {
    let restore = ServerAction::<PlatformBackupRestore>::new();
    let hydrated = use_hydrated();
    let pending = restore.pending();
    report_errors(restore);
    let first = row.tenants.first().cloned().unwrap_or_default();
    let chosen = RwSignal::new(first.clone());
    let typed = RwSignal::new(String::new());
    // Id unici per riga: il nome del file è unico e senza spazi.
    let key = row.nome.replace('.', "-");
    let select_id = format!("restore-tenant-{key}");
    let slug_id = format!("restore-slug-{key}");
    let options = row
        .tenants
        .iter()
        .map(|tenant| {
            let selected = *tenant == first;
            view! { <option value=tenant.clone() selected=selected>{tenant.clone()}</option> }
        })
        .collect_view();
    let on_change = Callback::new(move |event: leptos::ev::Event| {
        chosen.set(event_target_value(&event));
    });
    let name = row.nome.clone();
    let title = format!("{RESTORE_TENANT} da {}", row.nome);
    view! {
        <AlertDialog>
            <AlertDialogTrigger variant=ButtonVariant::Outline size=ButtonSize::IconSm attr:title=RESTORE_TENANT>
                <ArchiveRestore />
                <span class="sr-only">{RESTORE_TENANT}</span>
            </AlertDialogTrigger>
            <AlertDialogContent class="max-w-lg">
                <AlertDialogBody>
                    <ActionForm action=restore>
                        <div class="flex flex-col gap-4">
                            <AlertDialogHeader>
                                <AlertDialogTitle class="break-all">{title}</AlertDialogTitle>
                                <AlertDialogDescription>{move || confirm_restore(&chosen.get())}</AlertDialogDescription>
                            </AlertDialogHeader>
                            <input type="hidden" name="nome" value=name />
                            <Field class="gap-2">
                                <FieldLabel html_for=select_id.clone()>{RESTORE_TENANT_LABEL}</FieldLabel>
                                <SelectNative id=select_id name="tenant" value=chosen.read_only() on_change=on_change>
                                    {options}
                                </SelectNative>
                            </Field>
                            <Field class="gap-2">
                                <FieldLabel html_for=slug_id.clone()>{RESTORE_SLUG_LABEL}</FieldLabel>
                                <Input
                                    id=slug_id
                                    name="conferma"
                                    autocomplete="off"
                                    attr:required=true
                                    on:input=move |event| typed.set(event_target_value(&event))
                                />
                                <FieldDescription class="text-xs">
                                    {move || format!("Scrivi «{}».", chosen.get())}
                                </FieldDescription>
                            </Field>
                            <AlertDialogFooter>
                                <AlertDialogClose>{CANCEL}</AlertDialogClose>
                                <Button
                                    variant=ButtonVariant::Destructive
                                    attr:r#type="submit"
                                    attr:data-dialog-close=use_dialog_trigger_id()
                                    attr:disabled=move || {
                                        !hydrated.get() || pending.get()
                                            || !restore_confirmed(&chosen.get(), &typed.get())
                                    }
                                >
                                    {RESTORE_TENANT}
                                </Button>
                            </AlertDialogFooter>
                        </div>
                    </ActionForm>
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
    fn notices_accept_only_known_values() {
        let file = "yggdrasil-20261203-101500-manuale.yggbak";
        assert_eq!(
            backup_notice(Some("backup_avviato"), Some(file), None).as_deref(),
            Some("Backup avviato: yggdrasil-20261203-101500-manuale.yggbak")
        );
        assert_eq!(
            backup_notice(Some("backup_avviato"), Some("<b>"), None),
            None
        );
        assert_eq!(
            backup_notice(Some("tenant_ripristinato"), None, Some("acme")).as_deref(),
            Some("Tenant acme ripristinato")
        );
        assert_eq!(
            backup_notice(Some("tenant_ripristinato"), None, Some("<script>")),
            None
        );
        assert_eq!(backup_notice(Some("altro"), None, None), None);
        assert_eq!(backup_notice(None, None, None), None);
    }

    #[test]
    fn done_path_drops_unsafe_values() {
        assert_eq!(
            done_path("stato", "tenant_ripristinato", Some("x&y"), Some("acme")),
            "/platform/admin/backup?scheda=stato&esito=tenant_ripristinato&tenant=acme"
        );
        assert_eq!(tab_of(Some("pianificazione")), "pianificazione");
        assert_eq!(tab_of(Some("altro")), "stato");
        assert_eq!(tab_of(None), "stato");
    }
}
