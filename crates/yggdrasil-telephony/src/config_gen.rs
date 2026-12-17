//! Generazione della configurazione Asterisk (`pjsip.conf`, `extensions.conf`,
//! `queues.conf`) per l'intera piattaforma: itera tutti i tenant attivi e
//! scrive, per ciascuno, sezioni qualificate `{tenant_slug}-{identificatore}`
//! e un context dialplan `tenant-{slug}`. Questo è il meccanismo di
//! isolamento multi-tenant su un Asterisk condiviso: due tenant con lo
//! stesso numero di interno producono sezioni PJSIP e dialplan distinte
//! (vedi i test in `tests/config_gen.rs`, in particolare
//! `generate_config_isolates_same_extension_number_across_tenants`).
//! Un numero usato sia da un interno sia da una coda produce un solo `exten`,
//! quello dell'interno, e un `warn` nel log.
//! Per le chiamate (Fase 1) si aggiungono:
//! - `[global]` con l'ordine di identificazione `line,username,ip`;
//! - il trasporto TCP e i codec `alaw,ulaw`;
//! - `line` sulle registrazioni dei trunk e `identify` solo per i trunk per
//!   IP con un host che nessun altro trunk della piattaforma usa;
//! - un context `tenant-{slug}-out_{priorità}` per rotta in uscita e un
//!   context `from-trunk-{slug}-{trunk}` per trunk;
//! - i marcatori del registro chiamate, `UserEvent(YggStep,kind: …)`
//!   all'ingresso di ogni rotta (in entrata e in uscita) e prima di ogni
//!   `Queue()`: ARI li consegna come `ChannelUserevent` al collettore del
//!   registro. I parametri sono solo nomi validati e il DID filtrato.
//!
//! Nomi generati e collisioni fra tenant: lo slug può contenere `-` ma non
//! `_`; gli identificatori (interni, trunk, code) possono contenere `_` ma
//! non `-`. Quindi `{slug}-{id}` e `from-trunk-{slug}-{trunk}` si
//! scompongono in modo univoco all'ultimo `-`, e `tenant-{slug}-out_{n}`
//! (l'unico nome con `_` fuori dall'identificatore) non coincide mai con
//! `tenant-{altro slug}`: con `-out-{n}` lo slug `acme-out-1` prendeva il
//! context della rotta 1 di `acme`.
//!
//! Solo i trunk `ip` approvati dalla piattaforma (`TrunkApproval::Approved`)
//! sono generati; quelli in attesa o rifiutati sono saltati con un `warn`.
//! I valori letti da MongoDB passano di nuovo dai validatori: trunk con host
//! non valido, rotte orfane (trunk o destinazione cancellati nel frattempo)
//! o con valori non validi sono saltati con un `warn`, i CallerID non validi
//! ignorati.
//!
//! Orari e regole delle rotte in entrata (Fase 2, pezzo 2): ogni orario è una
//! subroutine `tenant-{slug}-sch_{nome}` (vedi [`schedule_dialplan`]) e una
//! rotta in entrata con regole le chiama in ordine prima di «altrimenti».
//! `sch_` e `in_` seguono la regola di `out_`: lo slug non contiene `_`.
//! Le rotte in uscita valutano le loro regole in ordine (orario, chi chiama,
//! prefisso) e provano i trunk del gruppo che vince, con il failover e
//! l'ordine per costo calcolato qui (vedi [`outbound_route_context`]). Il
//! limite di canali di un trunk si conta con `GROUP` (vedi
//! [`channel_group`]).
//! Code, operatori, follow-me, musica d'attesa e codici del telefono (Fase 2,
//! pezzo 3) stanno in `config_gen_apps.rs`; `queues.conf` comincia con
//! `persistentmembers = yes` e le classi di musica dei tenant vanno in
//! [`TENANT_MOH_CONF`].
//! Caselle vocali, `voicemail.conf` e il ritorno nel database dei PIN
//! cambiati dal telefono (Fase 2, pezzo 5) stanno in
//! `config_gen_voicemail.rs`; parcheggio, paging, filtro segretaria, `*97`,
//! `*98` e sale di conferenza in `config_gen_services.rs`.
//! I file sono sostituiti in modo atomico (temporaneo + rename) e la generazione è serializzata nel processo; non c'è rollback tra i file.

#[path = "config_gen_apps.rs"]
mod apps;
#[path = "config_gen_dnd.rs"]
mod dnd;
#[path = "config_gen_recording.rs"]
mod rec;
#[path = "config_gen_security.rs"]
mod sec;
#[path = "config_gen_services.rs"]
mod services;
#[path = "config_gen_voicemail.rs"]
mod vm;

pub use crate::context_names::{c2c_ring_context, context_name, dial_leg_context};
pub use apps::{RECORD_APP, refused_exits_for_number, refused_external_identities};
pub use rec::{FEATURES_CONF, recordings_tenant_dir, render_features_conf};
pub use sec::{
    AclInput, AclStats, FIREWALL_ACL, HostCache, MAX_ACL_BANS, ResolvedHosts, endpoint_acl_lines,
    known_trunk_hosts, load_acl_input, render_firewall_acl, resolve_trunk_hosts, sip_ban_ips,
};
pub use services::{
    CONF_RECORDED_VAR, CONF_RECORDING_EXTEN, FILTER_CALLER_VAR, FILTER_EXIT_EXTEN,
    FILTER_INTERNAL_VAR, FILTER_PASS_EXTEN, FILTER_SCREEN_EXTEN, PAGE_LIMIT_MARGIN_S,
    PARK_FALLBACK_EXTEN, PARK_LIMIT_MARGIN_S, PARK_RETURN_EXTEN, PARK_RETURN_RING_S, PARK_STEP_VAR,
    PARK_TIMEOUT_EXTEN, PARKER_VAR, SERVICE_FALLBACK_VAR, SERVICES_APP, conference_context,
    filter_context, filter_key, park_context, slot_device,
};
pub use vm::{
    TenantVoicemail, VOICEMAIL_CONF, VOICEMAIL_RING_S, VoicemailEntry, VoicemailPins, changed_pins,
    import_voicemail_pins, parse_voicemail_pins, render_voicemail_conf, voicemail_context,
};

/// File delle classi di musica d'attesa dei tenant, nella cartella di
/// configurazione di Asterisk: lo include il `musiconhold.conf` del
/// supervisore, che ha la sua costante con lo stesso nome (la telefonia non
/// dipende dal supervisore; un test di `yggdrasil-server` le confronta).
pub const TENANT_MOH_CONF: &str = "musiconhold-tenants.conf";

// Chiamate degli interni in Stasis (Fase 4, pezzo 4, ADR-0005; spec
// `docs/superpowers/specs/2026-12-10-phase4-stasis-calls-design.md`, §7 e
// §15). Contratti condivisi fra il generatore del dialplan, il server
// (applicazione `yggdrasil-calls`) e il registro chiamate; valori provati su
// Asterisk 22.11 (`docs/progress/tasks/2026-12-10-prova-stasis-chiamate.md`).

/// Applicazione Stasis del server che crea i bridge delle chiamate e chiama
/// i destinatari. Argomenti: `dial,{slug}` per chi chiama, `leg,{slug}` per
/// la gamba.
pub const CALLS_APP: &str = "yggdrasil-calls";

/// Secondi di `TIMEOUT(absolute)` scritti prima di `Stasis()`: se il server
/// non li annulla, l'estensione `T` della subroutine fa il `Dial()` classico.
pub const DIAL_GUARD_S: u32 = 3;

/// Destinazioni del `Dial` (argomento 1 della subroutine), su chi chiama.
pub const SC_DIAL_VAR: &str = "YGG_SC_DIAL";
/// Timeout del `Dial` (argomento 2), su chi chiama.
pub const SC_TIMEOUT_VAR: &str = "YGG_SC_TIMEOUT";
/// Opzioni del `Dial` (argomento 3), su chi chiama.
pub const SC_OPTIONS_VAR: &str = "YGG_SC_OPTIONS";
/// `<context>,<exten>` d'origine (argomenti 4 e 5), su chi chiama: il
/// registro chiamate ne ricava l'interno composto.
pub const SC_ORIGIN_VAR: &str = "YGG_SC_ORIGIN";
/// `1` scritto dal server quando ha servito il `Dial`: la subroutine salta
/// il `Dial()` classico.
pub const SC_HANDLED_VAR: &str = "YGG_SC_HANDLED";
/// Esito della gamba, `<DIALSTATUS>,<HANGUPCAUSE>`, scritto dal `;2` con
/// `SHARED(…,<uniqueid di chi chiama>)` e letto dal server su chi chiama.
pub const SC_RESULT_VAR: &str = "YGG_SC_RESULT";
/// `uniqueid` di chi chiama, sulla gamba (exten di `sys_dleg`).
pub const SC_FROM_VAR: &str = "YGG_SC_FROM";
/// Causa del `Dial` letta dal dialplan dopo la subroutine, al posto di
/// `${HANGUPCAUSE}`: ARI non scrive la causa di un canale.
pub const DIAL_CAUSE_VAR: &str = "YGG_DIALCAUSE";
/// Nome del canale `;2` della gamba del server, che fa il `Dial` (ereditata
/// dai canali chiamati): i tasti (`DYNAMIC_FEATURES`) di chi chiama valgono
/// lì, non su `MASTER_CHANNEL`. Vuota con il `Dial()` classico.
pub const DIALER_VAR: &str = "YGG_DIALER";

/// Variabili ereditate (`__`) che la gamba importa da chi chiama: ogni
/// `Set(__X=` o `Set(_X=` del dialplan generato ha `X` in questo elenco.
pub const LEG_INHERITED_VARS: [&str; 11] = [
    "DYNAMIC_FEATURES",
    "TOUCH_MIXMONITOR",
    "TOUCH_MIXMONITOR_FORMAT",
    "TOUCH_MIXMONITOR_MESSAGE_START",
    "TOUCH_MIXMONITOR_MESSAGE_STOP",
    "TOUCH_MIXMONITOR_PREFIX",
    "YGG_FM_EXT",
    "YGG_FM_OUT",
    "YGG_REC",
    "YGG_REC_TRUNK",
    "YGG_XCLASS",
];

/// Subroutine `tenant-{slug}-sys_dial`, che sostituisce ogni `Dial()` del
/// tenant (spec §7.1).
pub fn dial_subroutine(slug: &str) -> String {
    format!("tenant-{slug}-sys_dial")
}

// Comandi sulle chiamate (Fase 4, pezzo 5, ADR-0006): context del
// click-to-call e delle chiamate fatte per conto di un interno, variabile del
// numero da chiamare e marcatori scritti dal server con un evento utente di
// ARI; valori provati su Asterisk 22.11
// (`docs/progress/tasks/2026-12-10-prova-comandi-chiamate.md`).

/// Context `tenant-{slug}-sys_cmd_{number}`: instradamento come l'interno
/// `number` (`include` delle sue rotte, spec §6.2).
pub fn cmd_context(slug: &str, number: &str) -> String {
    format!("tenant-{slug}-sys_cmd_{number}")
}

/// Context `tenant-{slug}-sys_cmdtr_{number}` del trasferimento cieco per
/// conto dell'interno `number` (spec §6.2).
pub fn cmdtr_context(slug: &str, number: &str) -> String {
    format!("tenant-{slug}-sys_cmdtr_{number}")
}

/// Context `tenant-{slug}-sys_cmdas_{number}`: chiamata come l'interno
/// `number`, con la sua identità e le sue registrazioni (spec §6.2).
pub fn cmdas_context(slug: &str, number: &str) -> String {
    format!("tenant-{slug}-sys_cmdas_{number}")
}

/// Numero da chiamare nel click-to-call, letto dal `;2` della gamba d'anello;
/// il server lo scrive come `_YGG_C2C_TO` (ereditato dal solo `;2`).
pub const C2C_TO_VAR: &str = "YGG_C2C_TO";

/// Secondi di squillo dell'interno nel click-to-call (`timeout`
/// dell'originate).
pub const C2C_RING_TIMEOUT_S: u32 = 30;

/// Nome dell'evento utente dei marcatori, del dialplan (`UserEvent`) e del
/// server (`POST /events/user/{eventName}` di ARI).
pub const STEP_EVENT: &str = "YggStep";

/// `kind` del marcatore del click-to-call (variabile `extension`).
pub const MARKER_CLICK_TO_CALL: &str = "click_to_call";
/// `kind` del marcatore dell'attesa dall'API (variabile `party`).
pub const MARKER_API_HOLD: &str = "api_hold";
/// `kind` del marcatore della ripresa dall'API (variabile `party`).
pub const MARKER_API_RESUME: &str = "api_resume";
/// `kind` del marcatore del trasferimento dall'API (variabili `from` e
/// `mode`).
pub const MARKER_API_TRANSFER: &str = "api_transfer";

// Contratti del non disturbare (Fase 4, pezzo 6): chiave AstDB, stato di
// device della spia, context, control context, eventi del dialplan, codici
// e marcatore dello storico; valori provati su Asterisk 22.11
// (`docs/progress/tasks/2026-12-10-prova-presenza-dnd.md`).

/// Chiave AstDB del non disturbare dell'interno `number` (`1` attivo, `0`
/// spento, assente = spento): la scrive solo il dialplan (spec §6.1).
pub fn dnd_key(slug: &str, number: &str) -> String {
    astdb::key(&astdb::family_dnd(slug), number)
}

/// Stato di device della spia del non disturbare di un interno o di una
/// postazione (`INUSE` / `NOT_INUSE`), sotto l'hint di `*76{number}`.
pub fn dnd_device(slug: &str, number: &str) -> String {
    format!("Custom:ygg-dnd-{slug}-{number}")
}

/// Stato di device del non disturbare di un interno per le code, nell'hint
/// di `sys_agent` (fix round 1 del Task 2 del pezzo 6): `INUSE` con il non
/// disturbare acceso, `UNAVAILABLE` spento, come `Custom:yggat-…` delle
/// postazioni. La spia [`dnd_device`] spenta vale `NOT_INUSE`, che
/// nell'unione degli stati batte l'`UNAVAILABLE` di un telefono non
/// registrato: la coda non vedrebbe più l'operatore irraggiungibile
/// (`joinempty`/`leavewhenempty` con `unavailable`). Provato su Asterisk
/// 22.11 (resoconto della prova, «Fix round 1»).
pub fn dnd_queue_device(slug: &str, number: &str) -> String {
    format!("Custom:ygg-dndq-{slug}-{number}")
}

/// Context `tenant-{slug}-sys_dnd` dei codici dal telefono (exten = interno,
/// variabile `YGG_DND_OP`, spec §6.3).
pub fn dnd_context(slug: &str) -> String {
    format!("tenant-{slug}-sys_dnd")
}

/// Subroutine `tenant-{slug}-sys_dndset` che scrive chiave e spie e manda
/// [`DND_EVENT`] (exten = interno; `ARG1` valore, `ARG2` origine, `ARG3`
/// `req`, spec §6.3).
pub fn dnd_set_context(slug: &str) -> String {
    format!("tenant-{slug}-sys_dndset")
}

/// Control context del non disturbare usato dal server (spec §6.4).
pub const DND_CONTROL_CONTEXT: &str = "ygg-dnd";
/// Evento utente di un cambio del non disturbare (e degli errori di
/// [`DND_CONTROL_CONTEXT`]).
pub const DND_EVENT: &str = "YggDnd";
/// Evento utente della risposta a `desk` e `clear` di [`DND_CONTROL_CONTEXT`].
pub const DND_DESK_EVENT: &str = "YggDndDesk";
/// Codice che inverte il non disturbare; con il numero dopo (`*76{n}`) è
/// anche l'exten dell'hint della spia.
pub const DND_TOGGLE_CODE: &str = "*76";
/// Codice che attiva il non disturbare.
pub const DND_ON_CODE: &str = "*78";
/// Codice che disattiva il non disturbare.
pub const DND_OFF_CODE: &str = "*79";
/// `kind` del marcatore di una chiamata arrivata a un interno in non
/// disturbare (variabile `extension`).
pub const MARKER_DND: &str = "dnd";

/// Chiusura dopo un `Dial` (Ruling V10 del Task 1, spec §7.3): con la causa
/// del `Dial` in [`DIAL_CAUSE_VAR`], perché sulla strada di Stasis il canale
/// di chi chiama non la ha (ARI non scrive la causa) e `Hangup()`
/// chiuderebbe con 16, che chan_pjsip manda come 603 al posto di 404 o 486.
/// Con il `Dial()` classico la variabile vale la causa che il canale ha già,
/// e vuota (nessun `Dial`) equivale a `Hangup()`. La scrivono tutti i
/// context del tenant tranne gli exten `h`, gli hangup handler (che
/// chiudono con `Return()`) e la gamba.
const DIAL_HANGUP: &str = "Hangup(${YGG_DIALCAUSE})";

/// Passo che sostituisce `Dial(destinations,timeout,options)` (spec §7.3):
/// il `Gosub` verso [`dial_subroutine`] con gli stessi argomenti, vuoti se
/// assenti, più il context e l'exten d'origine, valutati sul canale di chi
/// chiama prima del `Gosub`.
fn dial_step(slug: &str, destinations: &str, timeout: &str, options: &str) -> String {
    format!(
        "Gosub({},s,1({destinations},{timeout},{options},${{CONTEXT}},${{EXTEN}}))",
        dial_subroutine(slug)
    )
}

/// Context [`dial_subroutine`] (spec §7.1). La guardia `TIMEOUT(absolute)`
/// porta all'estensione `T` (il `Dial()` classico) se il server non la
/// annulla; un canale `Local` (gamba del server, membro di un ring group,
/// cellulare…) fa sempre il `Dial()` classico, così un solo bridge per
/// chiamata; `YGG_SC_HANDLED` e `SHARED(YGG_SC_RESULT)` si azzerano a ogni
/// ingresso, per i `Dial` in fila dello stesso canale.
fn dial_subroutine_text(slug: &str) -> String {
    let steps = [
        format!("Set({SC_HANDLED_VAR}=)"),
        // Seconda difesa contro l'esito di un `Dial` precedente: lo azzera
        // anche il server dopo la guardia, ma un server ripartito potrebbe
        // non averlo fatto.
        format!("Set(SHARED({SC_RESULT_VAR})=)"),
        "GotoIf($[\"${CHANNEL(channeltype)}\"=\"Local\"]?plain)".to_string(),
        format!("Set({SC_DIAL_VAR}=${{ARG1}})"),
        format!("Set({SC_TIMEOUT_VAR}=${{ARG2}})"),
        format!("Set({SC_OPTIONS_VAR}=${{ARG3}})"),
        format!("Set({SC_ORIGIN_VAR}=${{ARG4}},${{ARG5}})"),
        format!("Set(TIMEOUT(absolute)={DIAL_GUARD_S})"),
        format!("Stasis({CALLS_APP},dial,{slug})"),
        "Set(TIMEOUT(absolute)=0)".to_string(),
        format!("GotoIf($[\"${{{SC_HANDLED_VAR}}}\"=\"1\"]?done)"),
        "(plain)Dial(${ARG1},${ARG2},${ARG3})".to_string(),
        // Causa 0 (nessuna) → vuota: `Hangup(0)` scrive un avviso su
        // Asterisk 22.11, `Hangup()` no.
        format!("Set({DIAL_CAUSE_VAR}=${{IF($[\"${{HANGUPCAUSE}}\"=\"0\"]?:${{HANGUPCAUSE}})}})"),
        "(done)Return()".to_string(),
    ];
    let timeout = [
        "Set(TIMEOUT(absolute)=0)".to_string(),
        "Goto(s,plain)".to_string(),
    ];
    let mut out = format!("[{}]\n", dial_subroutine(slug));
    exten_block_into(&mut out, "s", &steps);
    exten_block_into(&mut out, "T", &timeout);
    out.push('\n');
    out
}

/// Context [`dial_leg_context`] (spec §7.2): la gamba `Local` del server,
/// con exten l'`uniqueid` di chi chiama, da cui importa CallerID, le
/// variabili ereditate ([`LEG_INHERITED_VARS`]) e gli argomenti del `Dial`;
/// l'esito torna a chi chiama con `SHARED`.
fn dial_leg_text(slug: &str) -> String {
    let import = |name: &str| format!("${{IMPORT(${{{SC_FROM_VAR}}},{name})}}");
    let mut steps = vec![
        format!("Set({SC_FROM_VAR}=${{FILTER(0-9.,${{EXTEN}})}})"),
        format!("Set(CALLERID(all)={})", import("CALLERID(all)")),
        format!("Set(CALLERID(pres)={})", import("CALLERID(pres)")),
    ];
    steps.extend(LEG_INHERITED_VARS.iter().map(|name| {
        let value = import(name);
        format!("ExecIf($[\"{value}\"!=\"\"]?Set(__{name}={value}))")
    }));
    steps.extend([
        format!("Set(__{DIALER_VAR}=${{CHANNEL(name)}})"),
        format!(
            "Dial({},{},{})",
            import(SC_DIAL_VAR),
            import(SC_TIMEOUT_VAR),
            import(SC_OPTIONS_VAR)
        ),
        format!("Set(SHARED({SC_RESULT_VAR},${{{SC_FROM_VAR}}})=${{DIALSTATUS}},${{HANGUPCAUSE}})"),
        "Hangup()".to_string(),
    ]);
    let mut out = format!("[{}]\n", dial_leg_context(slug));
    exten_block_into(&mut out, "_X.", &steps);
    out.push('\n');
    out
}

use crate::actuator::{Actuator, list_actuators};
use crate::astdb;
use crate::class_of_service::{ClassOfService, list_classes_of_service};
use crate::conference::{ConferenceRoom, list_rooms};
use crate::config_gen_contacts::{cnam_context, cnam_gosub};
use crate::contacts::{CallerNameMode, ContactStore, load_contacts_settings};
use crate::context_names::{MAX_CONTEXT_LEN, hashed_name};
use crate::dynamic_route::{DynamicRoute, list_dynamic_routes};
use crate::error::TelephonyError;
use crate::extension::{
    EXTENSIONS_COLLECTION, Extension, MAX_DEVICES_RANGE, MOBILE_DELAY_RANGE, MobileMode,
    is_numeric_number, list_extensions, web_active, web_allowed,
};
use crate::ivr::{Ivr, list_ivrs};
use crate::page_group::{PageGroup, list_page_groups};
use crate::parking::{ParkingLot, list_lots};
use crate::queue::{Queue, list_queues};
use crate::ring_group::{RingGroup, list_ring_groups};
use crate::route::validate_destination;
use crate::route::{
    Destination, DestinationKind, InboundRoute, OutboundRoute, OutboundRule, TrunkStrategy,
    list_inbound_routes, list_outbound_routes,
};
use crate::schedule::{
    Schedule, ScheduleRule, day_matches, list_schedules, parse_hhmm, reaches_cycle,
};
use crate::secretary_filter::{SecretaryFilter, list_filters};
use crate::settings::{DEFAULT_TIMEZONE, SystemLanguage, canonical_timezone, get_settings};
use crate::sip_tls::{
    ActiveCert, Encryption, SIP_TLS_PORT, TLS_DIR, TrunkTransport, cert_file_names, find_ca_bundle,
    load_sip_tls,
};
use crate::sound::{Sound, list_sounds};
use crate::trunk::{
    MAX_CHANNELS_RANGE, Trunk, TrunkApproval, TrunkAuthMode, list_trunks, order_by_cost,
};
use crate::validation::{
    validate_caller_id, validate_config_value, validate_did, validate_identifier,
    validate_mobile_number, validate_name, validate_number_prefix, validate_pattern,
    validate_prepend,
};
use crate::voicemail::{VoicemailBox, list_boxes};
use jiff::civil::{Date, Weekday};
use jiff::tz::TimeZone;
use jiff::{Span, Timestamp};
use std::collections::{HashMap, HashSet};
use std::fmt::Write;
use std::path::Path;
use yggdrasil_ari::web_endpoint;
use yggdrasil_db::{MongoContext, TenantSlug};

/// Scrive `contents` in `path` in modo atomico: scrive un file temporaneo
/// nella stessa directory (`.{nome}.tmp`), lo sincronizza su disco e lo
/// rinomina sul nome finale. Chi legge `path` vede sempre il file precedente
/// intero o quello nuovo intero, mai un file troncato; un crash a metà lascia
/// intatto il file precedente.
///
/// `mode`: se `Some`, il temporaneo nasce con quei permessi e, se esisteva già
/// (residuo di un crash) con permessi diversi, viene riportato a quei
/// permessi PRIMA di scriverci il contenuto. Usato a `0o600` per i file che
/// contengono segreti SIP: il file finale non è mai esposto con permessi più
/// ampi. Se `None`, valgono i permessi di default del processo.
///
/// In caso di errore il temporaneo viene rimosso e il file finale non cambia.
fn write_atomic(path: &Path, contents: &str, mode: Option<u32>) -> std::io::Result<()> {
    let tmp_path = write_temp(path, contents, mode)?;
    let result = std::fs::rename(&tmp_path, path);
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp_path);
    }
    result
}

/// Prima metà di [`write_atomic`]: scrive e sincronizza il temporaneo
/// `.{nome}.tmp` accanto a `path` e ne restituisce il percorso; la rinomina
/// la fa chi chiama (per `voicemail.conf`, dopo aver riletto il file). In
/// caso di errore il temporaneo viene rimosso.
fn write_temp(
    path: &Path,
    contents: &str,
    mode: Option<u32>,
) -> std::io::Result<std::path::PathBuf> {
    use std::io::Write;
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};

    let file_name = path.file_name().ok_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "percorso di configurazione senza nome di file",
        )
    })?;
    let tmp_path = path.with_file_name(format!(".{}.tmp", file_name.to_string_lossy()));

    let write = || -> std::io::Result<()> {
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create(true).truncate(true);
        if let Some(mode) = mode {
            options.mode(mode);
        }
        let mut file = options.open(&tmp_path)?;
        if let Some(mode) = mode {
            file.set_permissions(std::fs::Permissions::from_mode(mode))?;
        }
        file.write_all(contents.as_bytes())?;
        file.sync_all()
    };

    match write() {
        Ok(()) => Ok(tmp_path),
        Err(error) => {
            let _ = std::fs::remove_file(&tmp_path);
            Err(error)
        }
    }
}

/// Serializza `generate_config` nel processo. Tutti i tenant condividono la
/// stessa directory di configurazione e gli stessi tre file: senza lock due
/// rigenerazioni simultanee (richieste CRUD concorrenti) userebbero gli
/// stessi file temporanei e potrebbero scrivere dati letti prima di quelli di
/// un'altra. Il lock copre anche la lettura da MongoDB, così l'ultima
/// scrittura contiene sempre i dati più recenti.
static GENERATE_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Prende il lucchetto della generazione e lo tiene finché il guardiano
/// resta vivo: nessuna generazione né import dei PIN gira nel frattempo. Lo
/// usa il ripristino di un tenant mentre il tenant è sospeso, perché una
/// generazione lo toglierebbe dalla configurazione di Asterisk. Chi lo tiene
/// non deve chiamare [`generate_config`] (si bloccherebbe da solo).
pub async fn lock_generation() -> tokio::sync::MutexGuard<'static, ()> {
    GENERATE_LOCK.lock().await
}

/// Blocchi attivi rimasti fuori dall'ACL SIP nell'ultima generazione
/// (oltre [`MAX_ACL_BANS`]).
static LAST_ACL_BANS_DROPPED: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);

/// Blocchi attivi rimasti fuori dall'ACL SIP nell'ultima generazione: sopra
/// zero, l'ACL è stata troncata.
pub fn last_acl_bans_dropped() -> usize {
    LAST_ACL_BANS_DROPPED.load(std::sync::atomic::Ordering::Relaxed)
}

/// Degrado del SIP cifrato nell'ultima generazione (spec §9.4 e §12), per
/// il controllo 16 di `check-security`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TlsGenerationStats {
    /// Interni «obbligatoria» chiusi (senza `auth` né `aors`) perché il
    /// trasporto TLS non è scritto.
    pub required_closed: usize,
    /// Interni «preferita» scritti come «nessuna» per lo stesso motivo.
    pub preferred_downgraded: usize,
    /// Trunk saltati: `tls` con il TLS spento o senza archivio delle CA, o
    /// «obbligatoria» senza `tls`.
    pub trunks_skipped: usize,
}

static LAST_TLS_STATS: std::sync::Mutex<TlsGenerationStats> =
    std::sync::Mutex::new(TlsGenerationStats {
        required_closed: 0,
        preferred_downgraded: 0,
        trunks_skipped: 0,
    });

/// Degrado del SIP cifrato nell'ultima generazione: tutto a zero se nulla è
/// stato chiuso, declassato o saltato.
pub fn last_tls_stats() -> TlsGenerationStats {
    *LAST_TLS_STATS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Sezione `[transport-tls]` di `pjsip.conf` (spec §8.5, valori del Task 1):
/// `method = sslv23` (TLS 1.2 e 1.3, mai 1.0 o 1.1 secondo la build),
/// `verify_server = yes` sempre (una ricarica non lo cambierebbe più) e
/// `ca_list_file` solo con un archivio delle CA di sistema. I file portano
/// l'impronta corta nel nome: un certificato nuovo cambia il testo, e la
/// ricarica lo prende.
pub fn tls_transport(active: &ActiveCert, config_dir: &Path, ca_bundle: Option<&Path>) -> String {
    let dir = config_dir.join(TLS_DIR);
    let (cert, key) = cert_file_names(&active.short);
    let ca_line = ca_bundle
        .map(|path| format!("ca_list_file = {}\n", path.display()))
        .unwrap_or_default();
    format!(
        "[transport-tls]\n\
         type = transport\n\
         protocol = tls\n\
         bind = 0.0.0.0:{SIP_TLS_PORT}\n\
         cert_file = {cert}\n\
         priv_key_file = {key}\n\
         method = sslv23\n\
         verify_client = no\n\
         verify_server = yes\n\
         {ca_line}\
         allow_reload = yes\n\n",
        cert = dir.join(cert).display(),
        key = dir.join(key).display(),
    )
}

/// L'impronta corta entra nei percorsi di `pjsip.conf`: solo 16 cifre
/// esadecimali minuscole, inizio dell'impronta intera (un documento scritto
/// a mano non deve portare `\n`, `/` o `..` nella configurazione).
fn valid_short(active: &ActiveCert) -> bool {
    active.short.len() == 16
        && active
            .short
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        && active.fingerprint.starts_with(&active.short)
}

/// Stato del SIP cifrato per una generazione.
struct TlsState {
    /// Sezione `[transport-tls]`, se scritta: TLS acceso, coppia attiva e i
    /// due file presenti in `<config_dir>/tls/`.
    transport: Option<String>,
    /// I trunk `tls` si possono scrivere: trasporto scritto e archivio delle
    /// CA presente (`verify_server = yes` ne ha bisogno).
    trunks: bool,
}

impl TlsState {
    async fn load(
        mongo: &MongoContext,
        config_dir: &Path,
        ca_root: &Path,
    ) -> Result<Self, TelephonyError> {
        let config = load_sip_tls(&mongo.control()).await?;
        let ca_bundle = find_ca_bundle(ca_root);
        let transport = match (config.enabled, &config.active) {
            (true, Some(active)) if !valid_short(active) => {
                tracing::warn!(
                    "SIP cifrato acceso ma l'impronta corta del certificato installato non è valida: nessun trasporto TLS"
                );
                None
            }
            (true, Some(active)) => {
                let dir = config_dir.join(TLS_DIR);
                let (cert, key) = cert_file_names(&active.short);
                if dir.join(&cert).is_file() && dir.join(&key).is_file() {
                    Some(tls_transport(active, config_dir, ca_bundle.as_deref()))
                } else {
                    tracing::warn!(
                        "SIP cifrato acceso ma i file del certificato installato mancano in {}: nessun trasporto TLS",
                        dir.display()
                    );
                    None
                }
            }
            (true, None) => {
                tracing::warn!(
                    "SIP cifrato acceso senza un certificato installato: nessun trasporto TLS"
                );
                None
            }
            (false, _) => None,
        };
        if transport.is_some() && ca_bundle.is_none() {
            tracing::warn!(
                "nessun archivio delle CA di sistema: i trunk TLS sono saltati (installare ca-certificates)"
            );
        }
        Ok(TlsState {
            trunks: transport.is_some() && ca_bundle.is_some(),
            transport,
        })
    }

    fn on(&self) -> bool {
        self.transport.is_some()
    }
}

/// ACL di un endpoint chiuso: nega ogni indirizzo, nella forma delle «Reti
/// ammesse» (`endpoint_acl_lines`) senza nessun `permit`.
const DENY_ALL: &str = "deny = 0.0.0.0/0.0.0.0\ndeny = ::/0\n";

/// Come la generazione scrive la cifratura dell'endpoint di un interno.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EndpointSecurity {
    /// «nessuna», o «preferita» con il TLS spento: righe di sempre.
    Plain,
    /// «preferita»: SDES ottimistico.
    Preferred,
    /// «obbligatoria»: SDES, uscita su TLS e guardia del segnale.
    Required,
    /// «obbligatoria» con il TLS spento: nessun `auth` né `aors`, ogni
    /// indirizzo negato. Mai un interno «obbligatoria» in chiaro.
    Closed,
}

impl EndpointSecurity {
    fn of(encryption: Encryption, tls_on: bool) -> Self {
        match (encryption, tls_on) {
            (Encryption::Nessuna, _) | (Encryption::Preferita, false) => EndpointSecurity::Plain,
            (Encryption::Preferita, true) => EndpointSecurity::Preferred,
            (Encryption::Obbligatoria, true) => EndpointSecurity::Required,
            (Encryption::Obbligatoria, false) => EndpointSecurity::Closed,
        }
    }
}

/// Righe SRTP (SDES) dell'endpoint per una cifratura su TLS (spec §9.2):
/// senza `media_encryption_optimistic` un'offerta senza `a=crypto` riceve
/// 488 (Task 1).
fn media_encryption_lines(encryption: Encryption) -> &'static str {
    match encryption {
        Encryption::Nessuna => "",
        Encryption::Preferita => "media_encryption = sdes\nmedia_encryption_optimistic = yes\n",
        Encryption::Obbligatoria => "media_encryption = sdes\n",
    }
}

/// Context di guardia del segnale degli interni «obbligatoria» (Task 1:
/// Asterisk 22.11 non ha un'opzione dell'endpoint che rifiuti il trasporto in
/// chiaro). `sys_` come gli altri context di sistema: `tenant-{slug}-secure`
/// coinciderebbe con il context principale del tenant `{slug}-secure`.
pub fn secure_context(slug: &str) -> String {
    format!("tenant-{slug}-sys_secure")
}

/// Guardia (Task 1, vincolo 5): una sola riga di pattern che copre cifre,
/// `*`, `#` e `+` (non `_X.`, che perde una cifra e i simboli, né classi con
/// lettere, che prenderebbero `h`). Una chiamata non arrivata su TLS chiude
/// con la causa 58 (il telefono riceve 488); le altre proseguono nel context
/// di sempre (classe di servizio o postazione) in `YGG_SECURE_CTX`. Un canale
/// senza `YGG_SECURE_CTX` (arrivato qui per altre vie) chiude anch'esso:
/// `Goto` con un context vuoto tornerebbe nella guardia, in un ciclo.
fn secure_guard_context(slug: &str) -> String {
    format!(
        "[{context}]\n\
         exten => _[*#+0-9]!,1,GotoIf($[\"${{CHANNEL(pjsip,secure)}}\" = \"1\"]?ok)\n \
         same => n,Hangup(58)\n \
         same => n(ok),GotoIf($[\"${{YGG_SECURE_CTX}}\" = \"\"]?closed)\n \
         same => n,Goto(${{YGG_SECURE_CTX}},${{EXTEN}},1)\n \
         same => n(closed),Hangup(58)\n\n",
        context = secure_context(slug)
    )
}

/// Host dei trunk di tutti i tenant attivi che entrano nella configurazione
/// (gli stessi di cui la generazione risolve l'IP), senza doppioni.
pub async fn approved_trunk_hosts(mongo: &MongoContext) -> Result<Vec<String>, TelephonyError> {
    let mut hosts = std::collections::BTreeSet::new();
    for tenant in yggdrasil_db::list_active_tenants(mongo).await? {
        let db = mongo.tenant(&TenantSlug::parse(&tenant.slug)?);
        for trunk in list_trunks(&db).await? {
            if trunk_skip_reason(&trunk).is_none() {
                hosts.insert(trunk.host);
            }
        }
    }
    Ok(hosts.into_iter().collect())
}

/// Inizio di `pjsip.conf`. Ordine di identificazione delle richieste in
/// entrata:
/// - `line`: chiamate da un provider su cui ci si registra, riconosciute dal
///   parametro `line` del Contact registrato (uno per registrazione, quindi
///   distinto anche se più tenant usano lo stesso provider);
/// - `username`: telefoni degli interni (`identify_by = username`);
/// - `ip`: trunk per IP (`identify_by = ip` e una sezione `identify`).
///
/// Nessun endpoint `anonymous`: una richiesta non identificata riceve
/// 401/403 e non entra in nessun context. Trasporti UDP e TCP, più `ws` per
/// il telefono nel browser (spec 12 §9.2): usa il server HTTP di Asterisk
/// (`http.conf`, solo loopback, percorso `/ws`) e `bind` non apre porte; il
/// TLS lo fa `yggdrasil`.
fn pjsip_header() -> String {
    "[global]\n\
     type = global\n\
     endpoint_identifier_order = line,username,ip\n\n\
     [transport-udp]\n\
     type = transport\n\
     protocol = udp\n\
     bind = 0.0.0.0:5060\n\n\
     [transport-tcp]\n\
     type = transport\n\
     protocol = tcp\n\
     bind = 0.0.0.0:5060\n\n\
     [transport-ws]\n\
     type = transport\n\
     protocol = ws\n\
     bind = 127.0.0.1\n\n"
        .to_string()
}

/// Riga `callerid` di un interno. Il nome è testo libero non validato alla
/// scrittura: se contiene caratteri che spezzerebbero la riga o la sintassi
/// `"nome" <numero>` resta solo il numero.
fn extension_callerid(extension: &Extension) -> String {
    let name = extension.display_name.as_str();
    if validate_config_value(name).is_ok() && !name.contains(['"', '<', '>']) {
        format!("callerid = \"{name}\" <{}>\n", extension.number)
    } else {
        format!("callerid = <{}>\n", extension.number)
    }
}

/// Sezioni endpoint, auth e aor di un interno. `direct_media = no` (anche
/// sui trunk): l'RTP passa sempre da Asterisk, che altrimenti con una
/// re-INVITE a ciascun lato lo farebbe scorrere direttamente fra telefoni e
/// provider, su reti che fra loro non si raggiungono. Il CallerID in uscita
/// dell'interno, se c'è, diventa la variabile di canale `YGG_OUT_CID` letta
/// dai context delle rotte in uscita.
///
/// NAT dei telefoni: `rtp_symmetric` (l'RTP torna all'indirizzo da cui
/// arriva), `force_rport` (le risposte SIP alla porta sorgente) e
/// `rewrite_contact` (il Contact registrato diventa l'indirizzo visto da
/// Asterisk, non quello privato del telefono).
///
/// `rtp_timeout = 120` e `rtp_timeout_hold = 600` (anche sui trunk): un
/// telefono o un provider spariti senza BYE non lasciano il canale aperto
/// per sempre.
///
/// `context` e `max_contacts` vengono dal piano dell'interno
/// ([`ExtensionPlan`]): la classe di servizio o la postazione, e i
/// dispositivi registrabili insieme. `remove_existing = yes`: un telefono
/// che si registra con un Contact nuovo (dopo un riavvio) prende il posto
/// del contatto più vecchio invece di essere rifiutato; con
/// `max_contacts` > 1 Asterisk 22 toglie solo quello.
///
/// Con una casella vocale attiva (`mailbox`) l'endpoint ha
/// `mailboxes = {interno}@tenant-{slug}`: la spia MWI del telefono segue
/// `app_voicemail`.
///
/// `recording_vars`: le righe `set_var` delle registrazioni dell'interno
/// (vedi `config_gen_recording.rs`).
///
/// `security` (spec §9.2-§9.4): «preferita» aggiunge l'SDES ottimistico;
/// «obbligatoria» l'SDES, `transport = transport-tls` (le chiamate verso
/// l'interno escono solo su TLS) e il context di guardia
/// ([`secure_context`]) con il context di sempre in `YGG_SECURE_CTX`.
/// Chiuso: nessun `auth` né `aors` (e nessuna sezione auth o aor, quindi
/// nessuna password nel file) e un'ACL che nega ogni indirizzo, perché un
/// endpoint senza `auth` non chiederebbe credenziali.
fn pjsip_extension(
    slug: &str,
    extension: &Extension,
    context: &str,
    max_contacts: u8,
    mailbox: bool,
    recording_vars: &str,
    security: EndpointSecurity,
) -> String {
    let qualified = format!("{slug}-{}", extension.number);
    let mut set_var = String::new();
    if let Some(caller_id) = &extension.outbound_caller_id {
        if validate_caller_id(caller_id).is_ok() {
            set_var = format!("set_var = YGG_OUT_CID={caller_id}\n");
        } else {
            tracing::warn!(
                "tenant {slug}: CallerID in uscita '{}' dell'interno {} non valido; ignorato",
                caller_id.escape_debug(),
                extension.number
            );
        }
    }
    let mut acl = sec::extension_acl_lines(slug, extension);
    let mut context = context.to_string();
    let mut encryption = String::new();
    match security {
        EndpointSecurity::Plain => {}
        EndpointSecurity::Preferred => {
            encryption.push_str(media_encryption_lines(Encryption::Preferita));
        }
        EndpointSecurity::Required => {
            // Un trasferimento cieco (REFER) va in `TRANSFER_CONTEXT`,
            // altrimenti nel context dell'endpoint: la guardia girerebbe sul
            // canale di chi è trasferito.
            encryption = format!(
                "set_var = YGG_SECURE_CTX={context}\n\
                 set_var = TRANSFER_CONTEXT={context}\n\
                 {media}\
                 transport = transport-tls\n",
                media = media_encryption_lines(Encryption::Obbligatoria),
            );
            context = secure_context(slug);
        }
        EndpointSecurity::Closed => {
            acl = DENY_ALL.to_string();
        }
    }
    let mailboxes = if mailbox {
        format!(
            "mailboxes = {}@{}\n",
            extension.number,
            vm::voicemail_context(slug)
        )
    } else {
        String::new()
    };
    let mut out = format!(
        "[{qualified}]\n\
         type = endpoint\n\
         context = {context}\n\
         subscribe_context = tenant-{slug}-sys_internal\n\
         disallow = all\n\
         allow = alaw,ulaw\n\
         direct_media = no\n\
         rtp_timeout = 120\n\
         rtp_timeout_hold = 600\n\
         rtp_symmetric = yes\n\
         force_rport = yes\n\
         rewrite_contact = yes\n\
         identify_by = username\n\
         {callerid}\
         {set_var}\
         {recording_vars}\
         {mailboxes}\
         {encryption}\
         {acl}",
        callerid = extension_callerid(extension),
    );
    if security == EndpointSecurity::Closed {
        out.push('\n');
        return out;
    }
    let _ = write!(
        out,
        "auth = {qualified}\n\
         aors = {qualified}\n\n\
         [{qualified}]\n\
         type = auth\n\
         auth_type = userpass\n\
         username = {username}\n\
         password = {password}\n\n\
         [{qualified}]\n\
         type = aor\n\
         max_contacts = {max_contacts}\n\
         remove_existing = yes\n\n",
        username = extension.sip_username,
        password = extension.sip_password
    );
    out
}

/// Variabile di canale con il browser dell'interno: vuota o, se è
/// registrato, `&PJSIP/{slug}-{numero}.web` ([`web_dial_steps`]).
const WEB_VAR: &str = "YGG_WEB";

/// Riferimento a [`WEB_VAR`] nelle destinazioni del `Dial`, subito dopo la
/// parte del telefono.
const WEB_DIAL: &str = "${YGG_WEB}";

/// Passo che riempie [`WEB_VAR`] con il browser dell'interno **solo se è
/// registrato** (spec 12 §9.4): un browser spento non scrive avvisi nel log
/// e non cambia l'esito del `Dial`. Va **prima** di `contacts_steps` e
/// `desk_steps`, perché `desk_steps` salta all'etichetta `dial` della riga
/// del `Dial` (Ruling P14 del pezzo 12a).
fn web_dial_steps(slug: &str, number: &str) -> String {
    let web = web_endpoint(slug, number);
    format!("Set({WEB_VAR}=${{IF($[${{LEN(${{PJSIP_AOR({web},contact)}})}} > 0]?&PJSIP/{web}:)}})")
}

/// Sezioni endpoint, auth e aor del telefono nel browser dell'interno
/// (spec 12 §9.3), dopo quelle del telefono. Solo per un interno con
/// `ExtensionPlan::web`.
///
/// ACL solo loopback: il dispositivo si registra e chiama solo attraverso il
/// proxy di `yggdrasil` (le «Reti ammesse» valgono lì, sull'IP del browser).
/// Nessun `mailboxes`, `subscribe_context`, `transport`, `media_encryption`
/// (`webrtc = yes` accende DTLS-SRTP) né guardia `secure_context`: il
/// canale arriva in `ws` da loopback e la cifratura la garantiscono HTTPS e
/// DTLS. Nessun `TRANSFER_CONTEXT`: il browser non manda `REFER`.
/// `YGG_CALLER` fa vedere l'interno, non l'endpoint, alle regole «chi
/// chiama», ai codici di servizio e ai controlli. La password sta solo nella
/// sezione auth.
fn pjsip_web_device(
    slug: &str,
    plan: &ExtensionPlan<'_>,
    password: &str,
    recording_vars: &str,
) -> String {
    let extension = plan.extension;
    let qualified = web_endpoint(slug, &extension.number);
    // L'avviso su un CallerID non valido l'ha già scritto il telefono.
    let out_cid = extension
        .outbound_caller_id
        .as_deref()
        .filter(|caller_id| validate_caller_id(caller_id).is_ok())
        .map(|caller_id| format!("set_var = YGG_OUT_CID={caller_id}\n"))
        .unwrap_or_default();
    format!(
        "[{qualified}]\n\
         type = endpoint\n\
         context = {context}\n\
         disallow = all\n\
         allow = alaw,ulaw\n\
         webrtc = yes\n\
         direct_media = no\n\
         rtp_timeout = 30\n\
         rtp_timeout_hold = 600\n\
         identify_by = username\n\
         {callerid}\
         set_var = YGG_CALLER={number}\n\
         {out_cid}\
         {recording_vars}\
         {acl}\
         auth = {qualified}\n\
         aors = {qualified}\n\n\
         [{qualified}]\n\
         type = auth\n\
         auth_type = userpass\n\
         username = {qualified}\n\
         password = {password}\n\n\
         [{qualified}]\n\
         type = aor\n\
         max_contacts = 1\n\
         remove_existing = yes\n\
         minimum_expiration = 60\n\
         maximum_expiration = 300\n\
         default_expiration = 120\n\
         qualify_frequency = 0\n\n",
        context = plan.outgoing,
        callerid = extension_callerid(extension),
        number = extension.number,
        acl = format_args!("{DENY_ALL}permit = 127.0.0.1/32\npermit = ::1/128\n"),
    )
}

/// Host come compare in un URI SIP: un IPv6 va fra parentesi quadre.
fn uri_host(host: &str) -> String {
    if host.contains(':') {
        format!("[{host}]")
    } else {
        host.to_string()
    }
}

/// Chiave con cui confrontare gli host dei trunk: un IP nella sua forma
/// canonica (`2001:db8:0::1` e `2001:db8::1` sono lo stesso indirizzo), un
/// nome in minuscolo (i nomi DNS non distinguono maiuscole e minuscole).
pub(crate) fn host_key(host: &str) -> String {
    match host.parse::<std::net::IpAddr>() {
        Ok(ip) => ip.to_string(),
        Err(_) => host.to_ascii_lowercase(),
    }
}

/// Sezioni di un trunk.
/// - `Registration`: registration e auth come in Fase 0, con `line = yes`
///   ed `endpoint`, così le chiamate in entrata sono riconosciute dalla
///   registrazione e non dall'host (che più tenant possono condividere).
///   L'endpoint si autentica anche sulle chiamate in uscita e presenta
///   l'utente del provider nel From.
/// - `Ip`: nessuna registration né auth; una sezione `identify` con
///   `match = {host}` solo se `identify` è vero, cioè se nessun altro trunk
///   della piattaforma ha lo stesso host.
///
/// In entrambi i casi `identify_by = ip`: un From che porta il nome
/// dell'endpoint del trunk non lo identifica via username.
///
/// Trunk `tls` (spec §12, Task 1 vincolo 8): `transport = transport-tls`
/// sulla registration e sull'endpoint, e la cifratura dell'endpoint come per
/// gli interni (§9.2). Gli URI non portano `;transport=tls`: in `pjsip.conf`
/// `;` apre un commento, e il trasporto viene già dalla riga `transport`. Un
/// trunk `udp` non scrive mai la cifratura (la generazione salta prima quelli
/// «obbligatoria»).
fn pjsip_trunk(slug: &str, trunk: &Trunk, identify: bool) -> String {
    let qualified = format!("{slug}-{}", trunk.name);
    let host = &trunk.host;
    let uri_host = uri_host(host);
    let port = trunk.port;
    let tls = trunk.transport == TrunkTransport::Tls;
    let transport = if tls {
        "transport = transport-tls\n"
    } else {
        ""
    };
    let mut out = String::new();
    let mut endpoint_extra = String::new();
    if trunk.auth_mode == TrunkAuthMode::Registration {
        let _ = write!(
            out,
            "[{qualified}]\n\
             type = registration\n\
             {transport}\
             outbound_auth = {qualified}\n\
             server_uri = sip:{uri_host}:{port}\n\
             client_uri = sip:{username}@{uri_host}:{port}\n\
             line = yes\n\
             endpoint = {qualified}\n\n\
             [{qualified}]\n\
             type = auth\n\
             auth_type = userpass\n\
             username = {username}\n\
             password = {password}\n\n",
            username = trunk.username,
            password = trunk.password
        );
        endpoint_extra = format!(
            "outbound_auth = {qualified}\n\
             from_user = {username}\n\
             from_domain = {uri_host}\n\
             send_pai = yes\n\
             trust_id_outbound = yes\n",
            username = trunk.username,
        );
    }
    // Senza il consenso a presentare numeri altrui, un aggiornamento dopo la
    // risposta (re-INVITE o UPDATE con il PAI) non deve portare il numero di
    // chi chiama (R14).
    if !trunk.accepts_foreign_cli {
        endpoint_extra.push_str("send_connected_line = no\n");
    }
    if tls {
        endpoint_extra.push_str(transport);
        endpoint_extra.push_str(media_encryption_lines(trunk.encryption));
    }
    let _ = write!(
        out,
        "[{qualified}]\n\
         type = aor\n\
         contact = sip:{uri_host}:{port}\n\n\
         [{qualified}]\n\
         type = endpoint\n\
         context = {context}\n\
         disallow = all\n\
         allow = alaw,ulaw\n\
         direct_media = no\n\
         rtp_timeout = 120\n\
         rtp_timeout_hold = 600\n\
         identify_by = ip\n\
         {endpoint_extra}\
         aors = {qualified}\n\n",
        context = trunk_context(slug, &trunk.name)
    );
    if identify {
        let _ = write!(
            out,
            "[{qualified}]\n\
             type = identify\n\
             endpoint = {qualified}\n\
             match = {host}\n\n"
        );
    }
    out
}

/// CallerID di ripiego di una rotta in uscita, se quello dell'interno manca:
/// quello della rotta, poi quello del trunk, altrimenti il numero del
/// chiamante ridotto a cifre e `+` (è un dato del chiamante dentro
/// l'argomento di `Set`, vedi `outbound_route_context`). Un CallerID non
/// valido è ignorato con un `warn` che dice da dove viene.
fn caller_id_fallback(slug: &str, route: &OutboundRoute, trunk: &Trunk) -> String {
    let candidates = [
        ("della rotta", &route.name, &route.caller_id),
        ("del trunk", &trunk.name, &trunk.caller_id),
    ];
    for (source, name, caller_id) in candidates {
        let Some(caller_id) = caller_id else {
            continue;
        };
        if validate_caller_id(caller_id).is_ok() {
            return caller_id.clone();
        }
        tracing::warn!(
            "tenant {slug}: CallerID '{}' {source} {name} non valido; ignorato",
            caller_id.escape_debug()
        );
    }
    CALLER_NUMBER.to_string()
}

/// Ripiego finale del CallerID in uscita: il numero del chiamante ridotto a
/// cifre e `+`.
const CALLER_NUMBER: &str = "${FILTER(0123456789+,${CALLERID(num)})}";

/// Perché una rotta in uscita non entra nel dialplan.
enum RouteSkip {
    /// Nessun trunk utilizzabile, né in «altrimenti» né nelle regole.
    Trunk,
    /// Nome, pattern o prefisso non validi.
    Invalid,
}

/// La rotta entra nel dialplan se almeno un trunk del gruppo «altrimenti»
/// o di una regola è fra quelli utilizzabili (`trunks`, già filtrati con
/// [`trunk_skip_reason`]) e i suoi valori sono validi, senza log. La stessa
/// decisione per la generazione e per [`mobile_reach`]; da quale trunk esce
/// una chiamata lo decidono poi le regole ([`outbound_route_context`]).
fn route_check(route: &OutboundRoute, trunks: &[Trunk]) -> Result<(), RouteSkip> {
    let usable = route
        .fallback
        .trunks
        .iter()
        .chain(route.rules.iter().flat_map(|rule| &rule.group.trunks))
        .any(|name| trunks.iter().any(|trunk| &trunk.name == name));
    if !usable {
        return Err(RouteSkip::Trunk);
    }
    if validate_pattern(&route.pattern).is_err()
        || validate_prepend(&route.prepend).is_err()
        || validate_identifier(&route.name).is_err()
    {
        return Err(RouteSkip::Invalid);
    }
    Ok(())
}

/// Quello che serve per scrivere le regole delle rotte in uscita: trunk
/// utilizzabili, orari che hanno la subroutine, interni e classi del tenant.
struct OutboundTargets<'a> {
    trunks: &'a [Trunk],
    schedules: &'a HashSet<&'a str>,
    extensions: &'a [Extension],
    classes: &'a [ClassOfService],
    /// Registrazioni del tenant (vedi `config_gen_recording.rs`).
    recording: &'a rec::TenantRecording<'a>,
}

/// Regola in uscita pronta per il dialplan, con i riferimenti già
/// controllati.
struct PlannedRule<'a> {
    /// Posizione nella rotta, 1 per la prima: resta stabile anche se si
    /// salta una regola.
    position: usize,
    schedule: Option<&'a str>,
    /// Endpoint (`{slug}-{numero}`) degli interni che chiamano; vuoto se la
    /// regola non guarda chi chiama.
    callers: Vec<String>,
    prefixes: Vec<&'a str>,
    trunks: Vec<&'a Trunk>,
    strategy: TrunkStrategy,
}

/// I trunk utilizzabili del gruppo `names`, nel suo ordine; gli altri
/// (cancellati, non validi, per IP non approvati) tolti con un `warn`.
fn group_trunks<'t>(
    slug: &str,
    route: &OutboundRoute,
    label: &str,
    names: &[String],
    trunks: &'t [Trunk],
) -> Vec<&'t Trunk> {
    names
        .iter()
        .filter_map(|name| {
            let found = trunks.iter().find(|trunk| &trunk.name == name);
            if found.is_none() {
                tracing::warn!(
                    "tenant {slug}: il trunk {} del gruppo {label} della rotta in uscita {} è inesistente o non utilizzabile (non valido o non approvato); tolto dal gruppo",
                    name.escape_debug(),
                    route.name
                );
            }
            found
        })
        .collect()
}

/// La regola `rule` in posizione `position`, oppure `None` (con un `warn`)
/// se non può mai corrispondere o non ha trunk: orario senza subroutine
/// (cancellato o saltato), nessun interno fra chi chiama, nessun prefisso
/// valido, nessun trunk utilizzabile. Classi e interni cancellati sono
/// ignorati con un `warn`; una classe diventa i suoi interni.
fn plan_outbound_rule<'a>(
    slug: &str,
    route: &OutboundRoute,
    position: usize,
    rule: &'a OutboundRule,
    targets: &OutboundTargets<'a>,
) -> Option<PlannedRule<'a>> {
    let name = &route.name;
    let conditions = &rule.conditions;
    let skip = |why: &str| {
        tracing::warn!(
            "tenant {slug}: la regola {position} della rotta in uscita {name} {why}; saltata"
        );
    };
    let trunks = group_trunks(
        slug,
        route,
        &format!("della regola {position}"),
        &rule.group.trunks,
        targets.trunks,
    );
    if trunks.is_empty() {
        skip("non ha trunk utilizzabili");
        return None;
    }
    let schedule = conditions.schedule.as_deref();
    if let Some(schedule) = schedule
        && (validate_identifier(schedule).is_err() || !targets.schedules.contains(schedule))
    {
        skip(&format!(
            "cita l'orario {}, inesistente o saltato",
            schedule.escape_debug()
        ));
        return None;
    }
    let mut numbers: Vec<&str> = Vec::new();
    for number in &conditions.extensions {
        let exists = validate_identifier(number).is_ok()
            && targets
                .extensions
                .iter()
                .any(|extension| &extension.number == number);
        if exists {
            numbers.push(number);
        } else {
            tracing::warn!(
                "tenant {slug}: la regola {position} della rotta in uscita {name} cita l'interno {}, inesistente; ignorato",
                number.escape_debug()
            );
        }
    }
    for class in &conditions.classes {
        if !targets.classes.iter().any(|known| &known.name == class) {
            tracing::warn!(
                "tenant {slug}: la regola {position} della rotta in uscita {name} cita la classe di servizio {}, inesistente; ignorata",
                class.escape_debug()
            );
            continue;
        }
        numbers.extend(
            targets
                .extensions
                .iter()
                .filter(|extension| extension.class_of_service.as_ref() == Some(class))
                .map(|extension| extension.number.as_str())
                .filter(|number| validate_identifier(number).is_ok()),
        );
    }
    let mut callers: Vec<String> = Vec::new();
    for number in numbers {
        let endpoint = format!("{slug}-{number}");
        if !callers.contains(&endpoint) {
            callers.push(endpoint);
        }
    }
    if callers.is_empty() && !(conditions.extensions.is_empty() && conditions.classes.is_empty()) {
        skip("non ha nessun interno fra chi chiama");
        return None;
    }
    let mut prefixes: Vec<&str> = Vec::new();
    for prefix in &conditions.prefixes {
        if validate_number_prefix(prefix).is_ok() {
            prefixes.push(prefix);
        } else {
            tracing::warn!(
                "tenant {slug}: la regola {position} della rotta in uscita {name} ha il prefisso {} non valido; ignorato",
                prefix.escape_debug()
            );
        }
    }
    if prefixes.is_empty() && !conditions.prefixes.is_empty() {
        skip("non ha prefissi validi");
        return None;
    }
    Some(PlannedRule {
        position,
        schedule,
        callers,
        prefixes,
        trunks,
        strategy: rule.group.strategy,
    })
}

/// Categoria di `GROUP` per il limite di canali dei trunk. Nel gruppo del
/// trunk entra sempre il canale del trunk: in entrata quello che arriva, in
/// uscita quello creato dal `Dial`, con il gestore prima della chiamata
/// ([`TRUNK_GROUP_CONTEXT`]). Così una chiamata trasferita resta contata
/// finché il canale del trunk c'è, e un tentativo fallito smette di contare
/// con il suo canale.
const GROUP_CATEGORY: &str = "ygg_trunk";

/// Subroutine `ygg-trunk-group` che mette il canale creato dal `Dial` nel
/// gruppo `${ARG1}` (opzione `b()` di `Dial`, provata su Asterisk 22.11).
/// Fuori da ogni `tenant-…` e mai inclusa: la raggiunge solo il `Dial`; il
/// gruppo è un nome generato da [`channel_group`]. Si scrive solo se un
/// trunk ha il limite.
const TRUNK_GROUP_CONTEXT: &str = "ygg-trunk-group";

fn trunk_group_context() -> String {
    format!(
        "[{TRUNK_GROUP_CONTEXT}]\n\
         exten => s,1,Set(GROUP({GROUP_CATEGORY})=${{ARG1}})\n\
         same => n,Return()\n\n"
    )
}

/// Nome del gruppo di `GROUP` di un trunk: `{slug}_{trunk}`. Lo slug non
/// contiene `_`, quindi due tenant non hanno mai lo stesso gruppo. Asterisk
/// tronca i nomi dei gruppi a 79 caratteri e li confronta senza distinguere
/// le maiuscole (provato su Asterisk 22.11): un nome più lungo, o con
/// maiuscole, diventa come in [`context_name`] i suoi primi caratteri, `-`
/// e un hash del nome intero. Un nome non accorciato non ha `-` dopo lo
/// slug, quindi non coincide mai con uno accorciato.
fn channel_group(slug: &str, trunk: &str) -> String {
    let name = format!("{slug}_{trunk}");
    if name.len() <= MAX_CONTEXT_LEN && !name.chars().any(|c| c.is_ascii_uppercase()) {
        name
    } else {
        hashed_name(&name)
    }
}

/// Condizione vera se il trunk ha meno di `limit` chiamate, in entrata e in
/// uscita insieme. Il controllo non è atomico: `GROUP_COUNT` e il `GROUP`
/// che segue sono due passi, quindi con chiamate quasi simultanee il limite
/// può essere superato di una.
fn below_limit(group: &str, limit: u32) -> String {
    format!("$[${{GROUP_COUNT({group}@{GROUP_CATEGORY})}} < {limit}]")
}

/// Passi di un exten con le etichette: [`Plan::label`] mette l'etichetta sul
/// passo successivo (con un `NoOp()` se ce n'era già una in attesa).
#[derive(Default)]
struct Plan {
    steps: Vec<String>,
    label: Option<String>,
}

impl Plan {
    fn label(&mut self, label: String) {
        if let Some(previous) = self.label.replace(label) {
            self.steps.push(format!("({previous})NoOp()"));
        }
    }

    fn push(&mut self, step: String) {
        match self.label.take() {
            Some(label) => self.steps.push(format!("({label}){step}")),
            None => self.steps.push(step),
        }
    }
}

/// Ordini dei trunk di un gruppo. Per `ordered` uno solo, quello
/// dell'elenco. Per `cost` il primo è l'ordine per un numero che non
/// corrisponde a nessun prefisso dei listini (tutti a costo 0: l'elenco),
/// e ogni prefisso rilevante (uno di quelli dei listini dei trunk del
/// gruppo) porta, se serve, all'ordine di [`order_by_cost`] per quel
/// prefisso. È lo stesso ordine di qualunque numero il cui prefisso
/// rilevante più lungo è quello: le righe dei listini che corrispondono al
/// numero sono prefissi di quel prefisso.
struct GroupOrders<'t> {
    orders: Vec<Vec<&'t Trunk>>,
    /// Prefisso e ordine, dal prefisso più lungo; senza i prefissi in coda
    /// che portano al primo ordine (lo prende già chi non corrisponde).
    branches: Vec<(&'t str, usize)>,
}

fn group_orders<'t>(trunks: &[&'t Trunk], strategy: TrunkStrategy) -> GroupOrders<'t> {
    if strategy == TrunkStrategy::Ordered {
        return GroupOrders {
            orders: vec![trunks.to_vec()],
            branches: Vec::new(),
        };
    }
    let order = |number: &str| -> Vec<&'t Trunk> {
        order_by_cost(trunks, number)
            .into_iter()
            .filter_map(|index| trunks.get(index).copied())
            .collect()
    };
    let mut prefixes: Vec<&'t str> = trunks
        .iter()
        .flat_map(|trunk| &trunk.tariff)
        .map(|line| line.prefix.as_str())
        .filter(|prefix| validate_number_prefix(prefix).is_ok())
        .collect();
    prefixes.sort_by(|a, b| b.len().cmp(&a.len()).then(a.cmp(b)));
    prefixes.dedup();
    let mut orders = vec![order("")];
    let mut branches = Vec::new();
    for prefix in prefixes {
        let wanted = order(prefix);
        let same = |known: &Vec<&Trunk>| {
            known
                .iter()
                .map(|trunk| &trunk.name)
                .eq(wanted.iter().map(|trunk| &trunk.name))
        };
        let index = match orders.iter().position(same) {
            Some(index) => index,
            None => {
                orders.push(wanted);
                orders.len() - 1
            }
        };
        branches.push((prefix, index));
    }
    while branches.last().is_some_and(|(_, index)| *index == 0) {
        branches.pop();
    }
    GroupOrders { orders, branches }
}

/// Cause (Q.850) con cui un trunk dà `CHANUNAVAIL` perché ha rifiutato il
/// numero: 1 numero inesistente, 3 nessuna rotta verso la destinazione, 28
/// formato non valido (su Asterisk 22.11 un 404 del provider dà 1, un 484
/// dà 28). Con queste non si passa al trunk successivo (anche il registro
/// chiamate le usa per riconoscere un failover).
pub const REFUSED_NUMBER_CAUSES: [u8; 3] = [1, 3, 28];

/// Valori che servono a scrivere i tentativi di una rotta.
struct Attempts<'a> {
    slug: &'a str,
    route: &'a OutboundRoute,
    /// CallerID di ripiego per trunk, se cambia da un trunk all'altro:
    /// allora si imposta a ogni tentativo.
    caller_ids: Option<HashMap<&'a str, String>>,
    /// Qualche tentativo non è l'ultimo del suo gruppo: serve `done`.
    done: bool,
    /// Opzioni del `Dial` delle registrazioni (vedi
    /// `config_gen_recording.rs`), vuote senza.
    recording: String,
}

impl Attempts<'_> {
    /// Passi che provano `trunks` in ordine; etichette con `prefix`.
    ///
    /// Ogni tentativo, se il trunk ha un limite di canali, prima lo
    /// controlla (pieno: marcatore `status: FULL` e trunk successivo, o
    /// congestione se era l'ultimo) e fa entrare il canale del trunk nel suo
    /// gruppo. Dopo il `Dial` (che con una risposta non torna) il marcatore
    /// `trunk_try` registra `DIALSTATUS` e la causa (`YGG_DIALCAUSE`, scritta
    /// dalla subroutine o dal server); si prova il trunk
    /// successivo solo con `CHANUNAVAIL` o `CONGESTION`, cioè se il trunk
    /// non ha portato la chiamata, ma non con `CHANUNAVAIL` e una causa di
    /// [`REFUSED_NUMBER_CAUSES`]: il numero è stato rifiutato e un altro
    /// trunk non lo porterebbe. Altrimenti, o dopo l'ultimo, si chiude: la
    /// chiamata termina con l'esito dell'ultimo tentativo.
    fn chain(&mut self, plan: &mut Plan, prefix: &str, trunks: &[&Trunk]) {
        let route = self.route;
        let slug = self.slug;
        for (index, trunk) in trunks.iter().enumerate() {
            let number = index + 1;
            let last = number == trunks.len();
            let name = &trunk.name;
            let group = channel_group(slug, name);
            if let Some(limit) = trunk.max_channels {
                plan.push(format!(
                    "GotoIf({}?{prefix}u{number})",
                    below_limit(&group, limit)
                ));
                plan.push(format!(
                    "UserEvent(YggStep,kind: trunk_try,trunk: {name},status: FULL)"
                ));
                plan.push(if last {
                    "Congestion()".to_string()
                } else {
                    format!("Goto({prefix}t{})", number + 1)
                });
                plan.label(format!("{prefix}u{number}"));
            }
            if let Some(caller_ids) = &self.caller_ids {
                let fallback = caller_ids
                    .get(name.as_str())
                    .map_or("${YGG_CID}", String::as_str);
                plan.push(format!(
                    "Set(CALLERID(num)=${{IF($[\"${{YGG_OUT_CID}}\"!=\"\"]?${{YGG_OUT_CID}}:{fallback})}})"
                ));
            }
            let group_option = match trunk.max_channels {
                Some(_) => format!("b({TRUNK_GROUP_CONTEXT}^s^1({group}))"),
                None => String::new(),
            };
            plan.push(dial_step(
                slug,
                &format!(
                    "PJSIP/{prepend}${{FILTER(0123456789*#+,${{EXTEN:{strip}}})}}@{slug}-{name}",
                    prepend = route.prepend,
                    strip = route.strip,
                ),
                "",
                &format!("{group_option}{}", self.recording),
            ));
            plan.push(format!(
                "UserEvent(YggStep,kind: trunk_try,trunk: {name},status: ${{DIALSTATUS}},cause: ${{{DIAL_CAUSE_VAR}}})"
            ));
            if last {
                plan.push(DIAL_HANGUP.to_string());
                continue;
            }
            self.done = true;
            plan.push(
                "GotoIf($[\"${DIALSTATUS}\"!=\"CHANUNAVAIL\" & \"${DIALSTATUS}\"!=\"CONGESTION\"]?done)"
                    .to_string(),
            );
            let refused: Vec<String> = REFUSED_NUMBER_CAUSES
                .iter()
                .map(|cause| format!("\"${{{DIAL_CAUSE_VAR}}}\"=\"{cause}\""))
                .collect();
            plan.push(format!(
                "GotoIf($[\"${{DIALSTATUS}}\"=\"CHANUNAVAIL\" & ({})]?done)",
                refused.join(" | ")
            ));
            if trunk.max_channels.is_some() {
                plan.label(format!("{prefix}t{}", number + 1));
            }
        }
    }

    /// Passi di un gruppo: per `cost`, un salto per prefisso rilevante
    /// verso il suo ordine (sul numero come esce verso il trunk, in
    /// `YGG_OUTNUM`; un `+` in testa non conta, come in
    /// [`crate::trunk::trunk_cost`]; confronto fra stringhe con una `x`
    /// davanti, vedi le condizioni sui prefissi), poi gli ordini.
    fn group(&mut self, plan: &mut Plan, prefix: &str, orders: &GroupOrders<'_>) {
        for (number, index) in &orders.branches {
            plan.push(format!(
                "GotoIf($[\"x${{YGG_OUTNUM:0:{len}}}\"=\"x{number}\" | \"x${{YGG_OUTNUM:0:{plus}}}\"=\"x+{number}\"]?{prefix}c{index})",
                len = number.len(),
                plus = number.len() + 1,
            ));
        }
        for (index, trunks) in orders.orders.iter().enumerate() {
            if orders.orders.len() == 1 {
                self.chain(plan, prefix, trunks);
                continue;
            }
            let chain = format!("{prefix}c{index}");
            plan.label(chain.clone());
            self.chain(plan, &chain, trunks);
        }
    }
}

/// Context `tenant-{slug}-out_{priorità}` di una rotta in uscita, oppure
/// `None` (con un `warn`) se la rotta non ha trunk utilizzabili o ha valori
/// non validi.
///
/// Il numero composto è un dato del chiamante: nell'argomento di `Dial`
/// passa da `FILTER` con le sole cifre, `*`, `#` e `+`. Senza, con un
/// pattern come `_0X.` un interno che compone `01&PJSIP/altro-100` farebbe
/// squillare anche un endpoint di un altro tenant (`&` separa le
/// destinazioni di `Dial`). Nei confronti dei prefissi passa da `FILTER`
/// con le sole cifre.
///
/// Una rotta senza regole (o con le regole tutte saltate) e con un solo
/// trunk senza limite di canali dà il testo della Fase 1. Altrimenti:
/// - il marcatore `outbound_route` ha `trunk:` vuoto se la rotta può uscire
///   da più trunk (lo dicono i marcatori `trunk_try`);
/// - le regole si valutano in ordine e vince la prima le cui condizioni
///   corrispondono tutte: l'orario con il `Gosub` alla sua subroutine
///   (`YGG_SCH`); chi chiama con `YGG_FROM`, l'endpoint dell'interno che
///   chiama (`YGG_CALLER` se c'è, impostato da [`caller_profile`] per il
///   cellulare e la postazione occupata, altrimenti `CHANNEL(endpoint)`);
///   i prefissi sul numero composto. Una condizione che non corrisponde
///   salta alla regola successiva (`r{posizione}`) o ad «altrimenti» (`f`);
/// - il gruppo della regola, o «altrimenti», prova i suoi trunk
///   ([`Attempts::group`]); un «altrimenti» rimasto senza trunk termina in
///   congestione con un `warn`.
fn outbound_route_context(
    slug: &str,
    route: &OutboundRoute,
    targets: &OutboundTargets<'_>,
) -> Option<String> {
    match route_check(route, targets.trunks) {
        Ok(()) => {}
        Err(RouteSkip::Trunk) => {
            tracing::warn!(
                "tenant {slug}: la rotta in uscita {}: nessun trunk utilizzabile in altrimenti né nelle regole (inesistenti, non validi o non approvati); saltata",
                route.name
            );
            return None;
        }
        Err(RouteSkip::Invalid) => {
            tracing::warn!(
                "tenant {slug}: la rotta in uscita {} ha nome, pattern o prefisso non validi; saltata",
                route.name.escape_debug()
            );
            return None;
        }
    }
    let rules: Vec<PlannedRule<'_>> = route
        .rules
        .iter()
        .enumerate()
        .filter_map(|(index, rule)| plan_outbound_rule(slug, route, index + 1, rule, targets))
        .collect();
    let fallback = group_trunks(
        slug,
        route,
        "«altrimenti»",
        &route.fallback.trunks,
        targets.trunks,
    );
    if fallback.is_empty() {
        tracing::warn!(
            "tenant {slug}: il gruppo «altrimenti» della rotta in uscita {} non ha trunk utilizzabili: le chiamate che non corrispondono a nessuna regola terminano in congestione",
            route.name
        );
    }
    let header = format!("[tenant-{slug}-out_{}]\n", route.priority);
    let pattern = &route.pattern;
    let name = &route.name;
    let recording_steps = targets.recording.outbound_route_steps(route);
    let recording_options = targets.recording.dial_options(&recording_steps);
    if let ([trunk], true) = (fallback.as_slice(), rules.is_empty())
        && trunk.max_channels.is_none()
    {
        let fallback = caller_id_fallback(slug, route, trunk);
        let recording: String = recording_steps
            .iter()
            .map(|step| format!("same => n,{step}\n"))
            .collect();
        return Some(format!(
            "{header}\
             exten => {pattern},1,UserEvent(YggStep,kind: outbound_route,route: {name},trunk: {trunk})\n\
             {recording}\
             same => n,Set(CALLERID(num)=${{IF($[\"${{YGG_OUT_CID}}\"!=\"\"]?${{YGG_OUT_CID}}:{fallback})}})\n\
             same => n,{dial}\n\
             same => n,{DIAL_HANGUP}\n\n",
            dial = dial_step(
                slug,
                &format!(
                    "PJSIP/{prepend}${{FILTER(0123456789*#+,${{EXTEN:{strip}}})}}@{slug}-{trunk}",
                    prepend = route.prepend,
                    strip = route.strip,
                    trunk = trunk.name,
                ),
                "",
                &recording_options,
            ),
            trunk = trunk.name,
        ));
    }

    // Trunk che la rotta può usare, una volta ciascuno.
    let mut used: Vec<&Trunk> = Vec::new();
    for trunk in rules
        .iter()
        .flat_map(|rule| rule.trunks.iter().copied())
        .chain(fallback.iter().copied())
    {
        if !used.iter().any(|known| known.name == trunk.name) {
            used.push(trunk);
        }
    }
    let marker_trunk = match used.as_slice() {
        [trunk] => trunk.name.as_str(),
        _ => "",
    };
    let mut plan = Plan::default();
    plan.push(format!(
        "UserEvent(YggStep,kind: outbound_route,route: {name},trunk: {marker_trunk})"
    ));
    for step in recording_steps {
        plan.push(step);
    }
    let caller_ids: HashMap<&str, String> = used
        .iter()
        .map(|trunk| (trunk.name.as_str(), caller_id_fallback(slug, route, trunk)))
        .collect();
    let mut values = caller_ids.values();
    let shared = values
        .next()
        .filter(|first| values.all(|other| other == *first))
        .cloned();
    let caller_ids = match shared {
        Some(fallback) => {
            plan.push(format!(
                "Set(CALLERID(num)=${{IF($[\"${{YGG_OUT_CID}}\"!=\"\"]?${{YGG_OUT_CID}}:{fallback})}})"
            ));
            None
        }
        None => {
            // Il numero del chiamante prima che un tentativo lo cambi.
            plan.push(format!("Set(YGG_CID={CALLER_NUMBER})"));
            Some(
                caller_ids
                    .into_iter()
                    .filter(|(_, fallback)| fallback != CALLER_NUMBER)
                    .collect(),
            )
        }
    };
    if rules.iter().any(|rule| !rule.callers.is_empty()) {
        // `CHANNEL(endpoint)` su un canale `Local` (il cellulare) è un
        // errore nel log: lì c'è `YGG_CALLER`.
        plan.push(format!(
            "Set(YGG_FROM={slug}-${{FILTER(0-9a-zA-Z_,${{YGG_CALLER}})}})"
        ));
        plan.push("GotoIf($[\"${YGG_CALLER}\"!=\"\"]?from)".to_string());
        plan.push("Set(YGG_FROM=${CHANNEL(endpoint)})".to_string());
        plan.label("from".to_string());
    }
    let orders: Vec<GroupOrders<'_>> = rules
        .iter()
        .map(|rule| group_orders(&rule.trunks, rule.strategy))
        .collect();
    let fallback_orders = group_orders(&fallback, route.fallback.strategy);
    if orders
        .iter()
        .chain([&fallback_orders])
        .any(|orders| !orders.branches.is_empty())
    {
        plan.push(format!(
            "Set(YGG_OUTNUM={prepend}${{FILTER(0123456789*#+,${{EXTEN:{strip}}})}})",
            prepend = route.prepend,
            strip = route.strip,
        ));
    }
    let mut attempts = Attempts {
        slug,
        route,
        caller_ids,
        done: false,
        recording: recording_options,
    };
    for (index, (rule, orders)) in rules.iter().zip(&orders).enumerate() {
        let next = rules
            .get(index + 1)
            .map_or_else(|| "f".to_string(), |next| format!("r{}", next.position));
        if index > 0 {
            plan.label(format!("r{}", rule.position));
        }
        if let Some(schedule) = rule.schedule {
            plan.push(format!("Gosub({},s,1)", schedule_context(slug, schedule)));
            plan.push(format!("GotoIf($[${{YGG_SCH}}!=1]?{next})"));
        }
        if !rule.callers.is_empty() {
            let any: Vec<String> = rule
                .callers
                .iter()
                .map(|endpoint| format!("\"${{YGG_FROM}}\"=\"{endpoint}\""))
                .collect();
            plan.push(format!("GotoIf($[!({})]?{next})", any.join(" | ")));
        }
        if !rule.prefixes.is_empty() {
            // Il prefisso vale anche dopo un `+` in testa, come per il costo
            // (`trunk::trunk_cost` e il salto per prefisso di `Attempts::group`).
            // La `x` davanti fa confrontare stringhe: `$[…]` confronterebbe
            // come numeri due operandi di sole cifre, e «6» sarebbe «06».
            let any: Vec<String> = rule
                .prefixes
                .iter()
                .map(|prefix| {
                    format!(
                        "\"x${{FILTER(0-9,${{EXTEN:0:{len}}})}}\"=\"x{prefix}\" | \"x${{FILTER(0-9+,${{EXTEN:0:{plus}}})}}\"=\"x+{prefix}\"",
                        len = prefix.len(),
                        plus = prefix.len() + 1,
                    )
                })
                .collect();
            plan.push(format!("GotoIf($[!({})]?{next})", any.join(" | ")));
        }
        attempts.group(&mut plan, &format!("r{}", rule.position), orders);
    }
    if !rules.is_empty() {
        plan.label("f".to_string());
    }
    if fallback.is_empty() {
        plan.push("Congestion()".to_string());
    } else {
        attempts.group(&mut plan, "f", &fallback_orders);
    }
    if attempts.done {
        plan.label("done".to_string());
        plan.push(DIAL_HANGUP.to_string());
    }
    let mut out = header;
    exten_block_into(&mut out, pattern, &plan.steps);
    out.push('\n');
    Some(out)
}

/// Context `from-trunk-{slug}-{trunk}`, in quest'ordine:
/// - i DID esatti;
/// - `any` come `_[+0-9].` e, se c'è, anche `s`: con la registrazione il
///   provider può chiamare la Request-URI senza numero;
/// - `h` che chiude subito con `Hangup()` (la causa del riaggancio resta
///   quella vera): senza `h` il ramo finale lo prenderebbe a ogni
///   riaggancio, e con un `h` di una sola priorità che non chiude Asterisk
///   cerca la priorità 2 nel ramo finale ed esegue `Hangup(1)`, che
///   sovrascrive la causa (visto su Asterisk 22.11);
/// - il ramo finale, che prende qualunque altra cosa (`s` senza `any`, DID
///   di un carattere o con `*` e `#`), la registra e chiude. Il DID (`!`
///   prende qualunque carattere) arriva nel messaggio solo filtrato.
///
/// Le rotte con destinazione inesistente o valori non validi sono saltate
/// con un `warn`. Verso gli interni in `extended` (cellulare, postazione o
/// altri telefoni da aggiungere al `Dial`) si passa dal loro `exten` nel
/// context interno.
///
/// Una rotta con regole (Fase 2) chiama in ordine la subroutine dell'orario
/// di ogni regola, registra l'esito con `UserEvent(YggStep,kind: schedule,…)`
/// e, se corrisponde, salta alla destinazione della regola nel context
/// `tenant-{slug}-in_{rotta}` (secondo valore restituito, mai incluso da
/// nessun context): lì il dialplan finisce dopo la destinazione, come per
/// «altrimenti», che segue le regole. Una regola con un orario che non ha
/// la subroutine (cancellato o saltato) o con una destinazione inesistente è
/// saltata con un `warn`; senza regole valide il testo è quello della Fase 1.
///
/// Un trunk con il limite di canali comincia ogni rotta controllando le
/// chiamate del trunk (entrata e uscita, vedi [`channel_group`]): al limite
/// la chiamata nuova è rifiutata come occupato (`Busy()`, il provider riceve
/// 486), con il marcatore `kind: trunk_full`; sotto, il canale entra nel
/// gruppo del trunk e la rotta prosegue.
fn inbound_trunk_context(
    slug: &str,
    trunk: &Trunk,
    routes: &[InboundRoute],
    targets: &InboundTargets<'_>,
) -> (String, String) {
    let mut exact = String::new();
    let mut any = String::new();
    let mut rule_contexts = String::new();
    for route in routes.iter().filter(|route| route.trunk == trunk.name) {
        let number = route.destination.number.as_str();
        if validate_did(&route.did).is_err()
            || validate_destination(&route.destination).is_err()
            || validate_identifier(&route.name).is_err()
        {
            tracing::warn!(
                "tenant {slug}: la rotta in entrata {} ha nome, DID o destinazione non validi; saltata",
                route.name.escape_debug()
            );
            continue;
        }
        let owner = format!("la rotta in entrata {}", route.name);
        let class = route.external_class.as_deref();
        let Some(target) = targets.steps(slug, &owner, &route.destination, class) else {
            tracing::warn!(
                "tenant {slug}: la rotta in entrata {} punta a {} {number} inesistente; saltata",
                route.name,
                route.destination.kind.as_storage_str()
            );
            continue;
        };
        // Marcatore del registro chiamate: il DID arriva filtrato, il resto
        // sono nomi già validati.
        let mut steps = Vec::new();
        if let Some(limit) = trunk.max_channels {
            let group = channel_group(slug, &trunk.name);
            steps.push(format!("GotoIf({}?in)", below_limit(&group, limit)));
            steps.push(format!(
                "UserEvent(YggStep,kind: trunk_full,trunk: {},did: ${{FILTER(0-9+,${{EXTEN}})}})",
                trunk.name
            ));
            steps.push("Busy()".to_string());
            steps.push(format!("(in)Set(GROUP({GROUP_CATEGORY})={group})"));
        }
        steps.push(format!(
            "UserEvent(YggStep,kind: inbound_route,route: {},trunk: {},did: ${{FILTER(0-9+,${{EXTEN}})}})",
            route.name, trunk.name
        ));
        steps.extend(targets.recording.inbound_route_steps(route));
        let rule_context = context_name(format!("tenant-{slug}-in_{}", route.name));
        let mut rule_targets = String::new();
        for (index, rule) in route.rules.iter().enumerate() {
            let position = index + 1;
            let schedule = rule.schedule.as_str();
            if validate_identifier(schedule).is_err() || !targets.schedules.contains(schedule) {
                tracing::warn!(
                    "tenant {slug}: la regola {position} della rotta in entrata {} cita l'orario {}, inesistente o saltato; saltata",
                    route.name,
                    schedule.escape_debug()
                );
                continue;
            }
            let destination = &rule.destination;
            let found = validate_destination(destination)
                .ok()
                .and_then(|()| targets.steps(slug, &owner, destination, class));
            let Some(rule_target) = found else {
                tracing::warn!(
                    "tenant {slug}: la regola {position} della rotta in entrata {} punta a {} {}, inesistente o non valido; saltata",
                    route.name,
                    destination.kind.as_storage_str(),
                    apps::logged_target(destination)
                );
                continue;
            };
            steps.push(format!("Gosub({},s,1)", schedule_context(slug, schedule)));
            steps.push(format!(
                "UserEvent(YggStep,kind: schedule,route: {},schedule: {schedule},matched: ${{YGG_SCH}},destination: {},number: {})",
                route.name,
                destination.kind.as_storage_str(),
                destination.number
            ));
            steps.push(format!(
                "GotoIf($[${{YGG_SCH}}=1]?{rule_context},{position},1)"
            ));
            // Nome del chiamante: primo passo del ramo della regola.
            let rule_target = if targets.cnam {
                std::iter::once(cnam_gosub(slug, destination))
                    .chain(rule_target)
                    .collect()
            } else {
                rule_target
            };
            exten_block_into(&mut rule_targets, &position.to_string(), &rule_target);
        }
        if !rule_targets.is_empty() {
            steps.push(format!(
                "UserEvent(YggStep,kind: schedule,route: {},schedule: ,matched: 1,destination: {},number: {number})",
                route.name,
                route.destination.kind.as_storage_str()
            ));
            let _ = writeln!(rule_contexts, "[{rule_context}]\n{rule_targets}");
        }
        // Nome del chiamante: dopo registrazione e regole, subito prima
        // della destinazione predefinita.
        if targets.cnam {
            steps.push(cnam_gosub(slug, &route.destination));
        }
        steps.extend(target);
        let steps = trunk_tls_guarded(trunk, steps);
        if route.did == "any" {
            exten_block_into(&mut any, "_[+0-9].", &steps);
            exten_block_into(&mut any, "s", &steps);
        } else {
            exten_block_into(&mut exact, &route.did, &steps);
        }
    }
    let fallback = trunk_tls_guarded(
        trunk,
        vec![
            format!(
                "Log(NOTICE,tenant {slug}: DID ${{FILTER(0-9a-zA-Z+*#,${{EXTEN}})}} senza rotta sul trunk {})",
                trunk.name
            ),
            "Hangup(1)".to_string(),
        ],
    );
    let mut context = format!(
        "[{context}]\n\
         {exact}\
         {any}\
         exten => h,1,Hangup()\n",
        context = trunk_context(slug, &trunk.name),
    );
    exten_block_into(&mut context, "_[+0-9a-zA-Z*#]!", &fallback);
    context.push('\n');
    (context, rule_contexts)
}

/// Obbligo sul segnale di un trunk «obbligatoria» (spec §12 e §9.3): il
/// `transport` dell'endpoint vale solo per l'uscita e l'identificazione è per
/// IP, quindi un INVITE dell'operatore su UDP arriverebbe qui con le chiavi
/// SDES in chiaro. Ogni ramo del context (non `h`) comincia allora con la
/// stessa verifica della guardia degli interni ([`secure_guard_context`]):
/// fuori da TLS chiude con la causa 58 (l'operatore riceve 488). Gli altri
/// trunk restano identici.
fn trunk_tls_guarded(trunk: &Trunk, steps: Vec<String>) -> Vec<String> {
    if trunk.encryption != Encryption::Obbligatoria {
        return steps;
    }
    let mut guarded = vec![
        "GotoIf($[\"${CHANNEL(pjsip,secure)}\" = \"1\"]?tls)".to_string(),
        "Hangup(58)".to_string(),
    ];
    let mut rest = steps.into_iter();
    match rest.next() {
        // Il primo passo prende l'etichetta; se ne ha già una, un `NoOp`.
        Some(first) if !first.starts_with('(') => guarded.push(format!("(tls){first}")),
        Some(first) => {
            guarded.push("(tls)NoOp()".to_string());
            guarded.push(first);
        }
        None => guarded.push("(tls)NoOp()".to_string()),
    }
    guarded.extend(rest);
    guarded
}

/// Quello che serve per scrivere le destinazioni delle rotte in entrata:
/// numeri esistenti, orari che hanno la subroutine e applicazioni di
/// chiamata.
struct InboundTargets<'a> {
    extension_numbers: &'a HashSet<&'a str>,
    extended: &'a HashSet<&'a str>,
    queue_numbers: &'a HashSet<&'a str>,
    schedules: &'a HashSet<&'a str>,
    apps: &'a apps::AppTargets<'a>,
    /// Registrazioni del tenant (vedi `config_gen_recording.rs`).
    recording: &'a rec::TenantRecording<'a>,
    /// Nome del chiamante dalla rubrica: un `Gosub` per ramo di
    /// destinazione (vedi `config_gen_contacts.rs`).
    cnam: bool,
}

impl InboundTargets<'_> {
    /// Passi verso la destinazione (già validata) della rotta `owner`, con
    /// la classe per le uscite esterne `class`; `None` se non esiste.
    /// Interni e code restano come nel pezzo 2; gli altri tipi passano da
    /// [`apps::destination_goto`].
    fn steps(
        &self,
        slug: &str,
        owner: &str,
        destination: &Destination,
        class: Option<&str>,
    ) -> Option<Vec<String>> {
        let number = destination.number.as_str();
        match destination.kind {
            DestinationKind::Extension if self.extended.contains(number) => {
                Some(vec![format!("Goto(tenant-{slug}-sys_internal,{number},1)")])
            }
            DestinationKind::Extension => self.extension_numbers.contains(number).then(|| {
                if self.apps.web_numbers.contains(number) {
                    vec![
                        web_dial_steps(slug, number),
                        dial_step(slug, &format!("PJSIP/{slug}-{number}{WEB_DIAL}"), "", ""),
                    ]
                } else {
                    vec![dial_step(slug, &format!("PJSIP/{slug}-{number}"), "", "")]
                }
            }),
            DestinationKind::Queue => self
                .queue_numbers
                .contains(number)
                .then(|| self.apps.steps(owner, destination, class)),
            DestinationKind::Ivr
            | DestinationKind::RingGroup
            | DestinationKind::Sound
            | DestinationKind::Hangup
            | DestinationKind::External
            | DestinationKind::Voicemail
            | DestinationKind::VoicemailMain
            | DestinationKind::Actuator
            | DestinationKind::DynamicRoute => self
                .apps
                .exists(destination)
                .then(|| self.apps.steps(owner, destination, class)),
            // Una sala chiusa ai trunk non si offre da una rotta in entrata.
            DestinationKind::Conference => (self.apps.exists(destination)
                && self.apps.room_open_to_trunks(owner, number))
            .then(|| self.apps.steps(owner, destination, class)),
        }
    }
}

/// `true` se il numero esatto `number` corrisponde al pattern di una rotta
/// (`validate_pattern`) come lo confronta Asterisk: senza `_` il pattern è
/// un numero esatto; con `_`, `X` = 0-9, `Z` = 1-9, `N` = 2-9, `[…]` un
/// insieme di cifre con intervalli, `.` uno o più caratteri qualsiasi e `!`
/// zero o più (Asterisk ignora il resto del pattern dopo `.` e `!`).
pub(crate) fn pattern_matches(pattern: &str, number: &str) -> bool {
    let Some(pattern) = pattern.strip_prefix('_') else {
        return pattern == number;
    };
    let pattern: Vec<char> = pattern.chars().collect();
    let mut digits = number.chars();
    let mut index = 0;
    while let Some(&token) = pattern.get(index) {
        match token {
            '.' => return digits.next().is_some(),
            '!' => return true,
            _ => {}
        }
        let Some(digit) = digits.next() else {
            return false;
        };
        let matched = match token {
            'X' => digit.is_ascii_digit(),
            'Z' => ('1'..='9').contains(&digit),
            'N' => ('2'..='9').contains(&digit),
            '[' => {
                let Some(length) = pattern[index + 1..].iter().position(|c| *c == ']') else {
                    return false;
                };
                let set = &pattern[index + 1..index + 1 + length];
                index += length + 1;
                set_contains(set, digit)
            }
            literal => literal == digit,
        };
        if !matched {
            return false;
        }
        index += 1;
    }
    digits.next().is_none()
}

/// Insieme `[…]` di un pattern di Asterisk: caratteri singoli e intervalli
/// `a-b`.
fn set_contains(set: &[char], digit: char) -> bool {
    let mut index = 0;
    while let Some(&first) = set.get(index) {
        if set.get(index + 1) == Some(&'-')
            && let Some(&last) = set.get(index + 2)
        {
            if (first..=last).contains(&digit) {
                return true;
            }
            index += 3;
        } else {
            if first == digit {
                return true;
            }
            index += 1;
        }
    }
    false
}

/// Blocco `exten` del dialplan: la prima applicazione a priorità 1, le altre
/// con `same => n`. Un passo che inizia con `(etichetta)` diventa
/// `same => n(etichetta),…` (destinazione dei `GotoIf`).
fn exten_block(exten: &str, steps: &[String]) -> String {
    let mut out = String::new();
    exten_block_into(&mut out, exten, steps);
    out
}

/// Come [`exten_block`], scritto in fondo a `out`.
fn exten_block_into(out: &mut String, exten: &str, steps: &[String]) {
    for (index, step) in steps.iter().enumerate() {
        if index == 0 {
            let _ = writeln!(out, "exten => {exten},1,{step}");
        } else if let Some((label, app)) = step.strip_prefix('(').and_then(|s| s.split_once(')')) {
            let _ = writeln!(out, "same => n({label}),{app}");
        } else {
            let _ = writeln!(out, "same => n,{step}");
        }
    }
}

/// Nome dell'interno dentro un argomento del dialplan (`Set(CALLERID(name)=…)`):
/// solo lettere, cifre, spazi interni, `.`, `-` e `_`. Altrimenti nessun
/// nome: virgole, parentesi, `$` e virgolette cambierebbero l'applicazione.
fn dialplan_name(name: &str) -> &str {
    let safe = !name.is_empty()
        && name.chars().count() <= 64
        && name.trim() == name
        && name
            .chars()
            .all(|c| c.is_alphanumeric() || " .-_".contains(c));
    if safe { name } else { "" }
}

/// Passi che fanno uscire una chiamata come l'interno: numero e nome del
/// chiamante, `YGG_OUT_CID` (il CallerID in uscita dell'interno, o vuoto
/// perché non resti quello del canale, per esempio della postazione) e
/// `YGG_CALLER`, l'interno per le regole delle rotte in uscita che guardano
/// chi chiama (il canale non è il suo endpoint).
fn caller_profile(extension: &Extension) -> Vec<String> {
    let outbound = outbound_caller_id(extension);
    vec![
        format!("Set(CALLERID(num)={})", extension.number),
        format!(
            "Set(CALLERID(name)={})",
            dialplan_name(&extension.display_name)
        ),
        format!("Set(YGG_OUT_CID={outbound})"),
        format!("Set(YGG_CALLER={})", extension.number),
    ]
}

/// CallerID in uscita dell'interno se valido, altrimenti vuoto.
fn outbound_caller_id(extension: &Extension) -> &str {
    extension
        .outbound_caller_id
        .as_deref()
        .filter(|caller_id| validate_caller_id(caller_id).is_ok())
        .unwrap_or_default()
}

/// Context dei comandi sulle chiamate (spec §6.2 dei comandi sulle
/// chiamate, provati su Asterisk 22.11 nel Task 1): lo squillo del
/// click-to-call [`c2c_ring_context`], sempre presente, e per ogni interno
/// che può essere una parte (numero che è un identificatore, non una
/// postazione, endpoint non chiuso) [`cmd_context`], [`cmdtr_context`] e
/// [`cmdas_context`]. Nessun `UserEvent`: i marcatori li scrive il server.
fn command_contexts(
    slug: &str,
    plans: &[ExtensionPlan<'_>],
    apps: &apps::AppTargets<'_>,
    recording: &rec::TenantRecording<'_>,
) -> String {
    const ANY_NUMBER: &str = "_[*#+0-9]!";
    let mut ring = format!("[{}]\n", c2c_ring_context(slug));
    let mut contexts = String::new();
    for plan in plans.iter().filter(|plan| {
        validate_identifier(&plan.extension.number).is_ok()
            && !plan.desk
            && plan.security != EndpointSecurity::Closed
    }) {
        let number = plan.extension.number.as_str();
        let route = cmd_context(slug, number);
        // `!` vincola solo il primo carattere: l'exten si filtra di nuovo.
        let goto = format!("Goto({route},${{FILTER(0-9*#+,${{EXTEN}})}},1)");

        // Squillo dei telefoni dell'interno, dopo il controllo che il numero
        // richiesto abbia una strada fra le sue rotte (V8 del Task 1): senza
        // strada la causa 1 e nessuno squillo.
        let mut steps = vec![
            format!("Set({C2C_TO_VAR}=${{FILTER(0-9*#+,${{{C2C_TO_VAR}}})}})"),
            format!("GotoIf($[${{LEN(${{{C2C_TO_VAR}}})}} = 0]?refuse)"),
            format!("GotoIf($[! ${{DIALPLAN_EXISTS({route},${{{C2C_TO_VAR}}},1)}}]?refuse)"),
        ];
        steps.extend(apps.unrecorded_phone_steps(number, "", "", ""));
        steps.push(DIAL_HANGUP.to_string());
        steps.push("(refuse)Hangup(1)".to_string());
        exten_block_into(&mut ring, number, &steps);

        // Trasferimento cieco: il CallerID resta quello del trasferito.
        let blind = [
            format!("Set(YGG_CALLER={number})"),
            format!("Set(YGG_OUT_CID={})", outbound_caller_id(plan.extension)),
            goto.clone(),
        ];
        // Chiamata come l'interno: sua identità e sue registrazioni in uscita.
        let mut as_extension = caller_profile(plan.extension);
        as_extension.extend(recording.occupant_steps(plan.extension));
        as_extension.push(goto);
        let _ = write!(
            contexts,
            "[{route}]\ninclude => {outgoing}\n\n[{blind_context}]\n",
            outgoing = plan.outgoing,
            blind_context = cmdtr_context(slug, number),
        );
        exten_block_into(&mut contexts, ANY_NUMBER, &blind);
        let _ = writeln!(contexts, "\n[{}]", cmdas_context(slug, number));
        exten_block_into(&mut contexts, ANY_NUMBER, &as_extension);
        contexts.push('\n');
    }
    ring.push('\n');
    ring.push_str(&contexts);
    ring
}

/// `true` se `hash` ha la forma di `pin_hash`: 40 cifre esadecimali
/// minuscole. Entra nel dialplan: nient'altro deve passare.
fn valid_pin_hash(hash: &str) -> bool {
    hash.len() == 40
        && hash
            .chars()
            .all(|c| c.is_ascii_digit() || ('a'..='f').contains(&c))
}

/// Come la generazione tratta un interno (Fase 2, pezzo 1), con i valori
/// letti da MongoDB già validati di nuovo: quelli non validi sono ignorati
/// con un `warn`.
struct ExtensionPlan<'a> {
    extension: &'a Extension,
    /// Context da cui escono le sue chiamate (e quelle verso il suo
    /// cellulare): `tenant-{slug}` senza classe (tutte le rotte),
    /// `tenant-{slug}-cos_{classe}` con una classe, il solo context interno
    /// se la classe non esiste più.
    outgoing: String,
    /// `max_devices` dell'interno, 1 per le postazioni.
    max_contacts: u8,
    /// Postazione condivisa: endpoint su `tenant-{slug}-desk_{numero}`.
    desk: bool,
    /// Può occupare una postazione (con il PIN da telefono, o dal pannello
    /// anche senza): non è una postazione e ha un numero di sole cifre. Ha
    /// un context `as_`.
    can_occupy: bool,
    /// Hash del PIN: l'interno può entrare in una postazione da telefono.
    pin_hash: Option<&'a str>,
    /// Cellulare raggiungibile dalle rotte di `outgoing`.
    mobile: Option<(&'a str, MobileMode)>,
    /// Cifratura dell'endpoint, con il TLS della piattaforma già considerato.
    security: EndpointSecurity,
    /// Telefono nel browser: acceso, con le regole di `web_allowed` e una
    /// password valida (`web_active`), su un numero che è un identificatore.
    /// Ha l'endpoint `{slug}-{numero}.web` e squilla insieme al telefono.
    web: bool,
}

/// Rotte in uscita generate per il tenant, in ordine di priorità, e
/// classi di servizio con le rotte permesse fra quelle (le altre saltate
/// con un `warn`).
struct RoutePlan<'a> {
    routes: Vec<&'a OutboundRoute>,
    classes: HashMap<&'a str, Vec<&'a OutboundRoute>>,
}

impl ExtensionPlan<'_> {
    /// Context dell'endpoint PJSIP dell'interno.
    fn endpoint_context(&self, slug: &str) -> String {
        if self.desk {
            format!("tenant-{slug}-desk_{}", self.extension.number)
        } else {
            self.outgoing.clone()
        }
    }
}

/// Piano di un interno. `internal_numbers`: numeri del context interno
/// (interni, code, codici di servizio): un cellulare con uno di quei numeri
/// non uscirebbe dal trunk ma tornerebbe dentro il tenant (anche in un ciclo
/// fra due interni).
fn plan_extension<'a>(
    slug: &str,
    extension: &'a Extension,
    routes: &RoutePlan<'_>,
    internal_numbers: &HashSet<&str>,
    tls_on: bool,
) -> ExtensionPlan<'a> {
    let number = extension.number.as_str();
    let class = extension.class_of_service.as_deref();
    let (outgoing, allowed): (String, &[&OutboundRoute]) = match (
        class,
        allowed_routes(class, routes),
    ) {
        (None, Some(allowed)) => (format!("tenant-{slug}"), allowed),
        (Some(class), Some(allowed)) => (format!("tenant-{slug}-cos_{class}"), allowed),
        (class, None) => {
            tracing::warn!(
                "tenant {slug}: l'interno {number} usa la classe di servizio {}, inesistente o non valida; nessuna rotta in uscita",
                class.unwrap_or_default().escape_debug()
            );
            (format!("tenant-{slug}-sys_internal"), &[])
        }
    };
    let mut plan = ExtensionPlan {
        extension,
        outgoing,
        max_contacts: 1,
        desk: false,
        can_occupy: false,
        pin_hash: None,
        mobile: None,
        security: EndpointSecurity::of(extension.encryption, tls_on),
        web: false,
    };
    plan.web = web_active(extension) && validate_identifier(number).is_ok();
    if extension.webrtc.is_some() && web_allowed(extension) && !plan.web {
        // Mai la password: un valore letto da MongoDB che non passa i
        // controlli lascia l'interno senza browser.
        tracing::warn!(
            "tenant {slug}: l'interno {number} ha un telefono nel browser con una password non valida; nessun dispositivo .web"
        );
    }
    if MAX_DEVICES_RANGE.contains(&extension.max_devices) {
        plan.max_contacts = extension.max_devices;
    } else {
        tracing::warn!(
            "tenant {slug}: l'interno {number} ha {} dispositivi, fuori da {}-{}; uno solo",
            extension.max_devices,
            MAX_DEVICES_RANGE.start(),
            MAX_DEVICES_RANGE.end()
        );
    }
    let wants_features =
        extension.hot_desk || extension.pin_hash.is_some() || extension.mobile.is_some();
    // Il numero entra nei nomi dei context nuovi e nei `UserEvent`.
    if wants_features && validate_identifier(number).is_err() {
        tracing::warn!(
            "tenant {slug}: l'interno {} ha un numero non valido; postazione, PIN e cellulare ignorati",
            number.escape_debug()
        );
        return plan;
    }
    // Da telefono si digitano cifre: PIN e postazioni solo per numeri di
    // sole cifre (come `validate_extension_options`).
    let numeric = is_numeric_number(number);
    if !numeric && (extension.hot_desk || extension.pin_hash.is_some()) {
        tracing::warn!(
            "tenant {slug}: l'interno {number} non ha un numero di sole cifre; postazione e PIN ignorati"
        );
    }
    if extension.hot_desk && numeric {
        if extension.pin_hash.is_some() || extension.mobile.is_some() || plan.max_contacts != 1 {
            tracing::warn!(
                "tenant {slug}: la postazione {number} ha un PIN, un cellulare o più dispositivi; ignorati"
            );
        }
        plan.desk = true;
        plan.max_contacts = 1;
        return plan;
    }
    plan.can_occupy = numeric;
    if let Some(hash) = extension.pin_hash.as_ref().filter(|_| numeric) {
        if valid_pin_hash(hash) {
            plan.pin_hash = Some(hash);
        } else {
            tracing::warn!(
                "tenant {slug}: l'interno {number} ha un hash del PIN non valido; non può entrare nelle postazioni"
            );
        }
    }
    if let Some(mobile) = &extension.mobile {
        let target = mobile.number.as_str();
        match classify_mobile(mobile, allowed, internal_numbers) {
            MobileReach::Reachable => plan.mobile = Some((target, mobile.mode)),
            MobileReach::Invalid => tracing::warn!(
                "tenant {slug}: il cellulare dell'interno {number} ha numero o ritardo non validi; ignorato"
            ),
            MobileReach::Internal => tracing::warn!(
                "tenant {slug}: il cellulare {target} dell'interno {number} è un numero interno; ignorato"
            ),
            MobileReach::NoRoute => tracing::warn!(
                "tenant {slug}: nessuna rotta in uscita permessa all'interno {number} raggiunge il cellulare {target}; il cellulare non squilla"
            ),
        }
    }
    plan
}

/// Se il cellulare di un interno squilla, secondo la generazione.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MobileReach {
    /// Squilla: una delle rotte permesse ne accetta il numero.
    Reachable,
    /// Numero o ritardo non validi.
    Invalid,
    /// È il numero di un interno, di una coda o di un codice di servizio:
    /// tornerebbe dentro il tenant.
    Internal,
    /// Nessuna rotta in uscita permessa all'interno lo raggiunge.
    NoRoute,
}

/// Il cellulare `mobile` rispetto alle rotte permesse `allowed` e ai numeri
/// interni del tenant: la stessa decisione per la generazione
/// ([`plan_extension`]) e per la pagina dell'interno ([`mobile_reach`]).
fn classify_mobile(
    mobile: &crate::extension::MobileForward,
    allowed: &[&OutboundRoute],
    internal_numbers: &HashSet<&str>,
) -> MobileReach {
    let delay_ok = match mobile.mode {
        MobileMode::Together => true,
        MobileMode::After { seconds } => MOBILE_DELAY_RANGE.contains(&seconds),
    };
    let target = mobile.number.as_str();
    if validate_mobile_number(target).is_err() || !delay_ok {
        MobileReach::Invalid
    } else if is_internal_number(internal_numbers, target) {
        MobileReach::Internal
    } else if allowed
        .iter()
        .any(|route| pattern_matches(&route.pattern, target))
    {
        MobileReach::Reachable
    } else {
        MobileReach::NoRoute
    }
}

/// Dati del tenant che decidono se il cellulare di un interno squilla: gli
/// stessi documenti che legge la generazione.
pub struct MobileContext<'a> {
    pub extensions: &'a [Extension],
    pub queues: &'a [Queue],
    pub trunks: &'a [Trunk],
    pub outbound_routes: &'a [OutboundRoute],
    pub classes: &'a [ClassOfService],
}

/// Se il cellulare di `extension` squilla, con le stesse regole della
/// generazione (trunk e rotte utilizzabili, rotte della classe, numeri
/// interni) ma senza log; `None` se l'interno non ha cellulare o è una
/// postazione (che non ne ha).
pub fn mobile_reach(extension: &Extension, tenant: &MobileContext<'_>) -> Option<MobileReach> {
    let mobile = extension.mobile.as_ref().filter(|_| !extension.hot_desk)?;
    let trunks: Vec<Trunk> = tenant
        .trunks
        .iter()
        .filter(|trunk| trunk_skip_reason(trunk).is_none())
        .cloned()
        .collect();
    let usable: Vec<&OutboundRoute> = tenant
        .outbound_routes
        .iter()
        .filter(|route| route_check(route, &trunks).is_ok())
        .collect();
    let plan = RoutePlan {
        classes: tenant
            .classes
            .iter()
            .filter(|class| validate_name(&class.name).is_ok())
            .map(|class| (class.name.as_str(), class_routes(class, &usable)))
            .collect(),
        routes: usable,
    };
    let allowed = allowed_routes(extension.class_of_service.as_deref(), &plan).unwrap_or(&[]);
    let internal_numbers = internal_numbers(tenant.extensions, tenant.queues);
    Some(classify_mobile(mobile, allowed, &internal_numbers))
}

/// Codici di servizio esatti del context interno: accesso e uscita dalle
/// postazioni, follow-me, operatori delle code, filtro segretaria, caselle
/// vocali, non disturbare (`*76` inverte, `*78` attiva, `*79` disattiva).
/// Un numero
/// esterno può contenere `*`: anche [`SOUND_RECORD_PATTERN`] e
/// [`FILTER_PASS_PATTERN`] e `*76{interno}` vanno controllati, con
/// [`is_internal_number`].
const SERVICE_CODES: [&str; 11] = [
    "*11",
    "*12",
    "*21",
    "*45",
    "*46",
    "*47",
    DND_TOGGLE_CODE,
    DND_ON_CODE,
    DND_OFF_CODE,
    "*97",
    "*98",
];

/// Exten della registrazione dal telefono (`*77` e il codice dell'audio).
pub(crate) const SOUND_RECORD_PATTERN: &str = "_*77X!";

/// Exten con cui la segretaria passa la chiamata all'interno filtrato
/// (`*48` e il numero dell'interno, vedi `config_gen_services.rs`).
pub(crate) const FILTER_PASS_PATTERN: &str = "_*48X!";

/// `true` se `number` finisce nel context interno e non in una rotta in
/// uscita: un numero fra `internal`, un codice di registrazione, un `*48`
/// o il tasto del non disturbare di un numero interno (`*76{interno}`).
fn is_internal_number(internal: &HashSet<&str>, number: &str) -> bool {
    internal.contains(number)
        || pattern_matches(SOUND_RECORD_PATTERN, number)
        || pattern_matches(FILTER_PASS_PATTERN, number)
        || number
            .strip_prefix(DND_TOGGLE_CODE)
            .is_some_and(|rest| internal.contains(rest))
}

/// Rotte permesse dalla classe `class`, fra le rotte generate `usable` e
/// nel loro ordine.
fn class_routes<'r>(
    class: &ClassOfService,
    usable: &[&'r OutboundRoute],
) -> Vec<&'r OutboundRoute> {
    usable
        .iter()
        .copied()
        .filter(|route| class.allowed_routes.contains(&route.name))
        .collect()
}

/// Rotte da cui escono le chiamate di un interno con la classe `class`:
/// tutte senza classe, quelle della classe, `None` se la classe non esiste
/// (nessuna rotta). Lo stesso calcolo per la generazione e per
/// [`mobile_reach`].
fn allowed_routes<'p, 'r>(
    class: Option<&str>,
    plan: &'p RoutePlan<'r>,
) -> Option<&'p [&'r OutboundRoute]> {
    match class {
        None => Some(&plan.routes),
        Some(class) => plan.classes.get(class).map(Vec::as_slice),
    }
}

/// Numeri del context interno (interni, code, codici di servizio): un
/// cellulare con uno di questi numeri tornerebbe dentro il tenant.
fn internal_numbers<'a>(extensions: &'a [Extension], queues: &'a [Queue]) -> HashSet<&'a str> {
    extensions
        .iter()
        .map(|extension| extension.number.as_str())
        .chain(
            queues
                .iter()
                .filter(|queue| validate_identifier(&queue.number).is_ok())
                .map(|queue| queue.number.as_str()),
        )
        .chain(SERVICE_CODES)
        .collect()
}

/// `hint` dell'interno nel context interno, per il BLF dei telefoni (Fase 3,
/// pezzo 2, Task 1, vincolo 1): gli endpoint lo trovano con
/// `subscribe_context`. Come in `agent_context`, l'interno che può occupare
/// una postazione unisce il device della postazione, e con il browser acceso
/// anche `PJSIP/{slug}-{numero}.web` (spec 12 §9.5); un numero che non è un
/// identificatore non ha hint.
fn extension_hint(slug: &str, plan: &ExtensionPlan<'_>, has_desks: bool) -> String {
    let number = plan.extension.number.as_str();
    if validate_identifier(number).is_err() {
        return String::new();
    }
    let device = if has_desks && plan.can_occupy {
        format!("&{}", apps::desk_device(slug, number))
    } else {
        String::new()
    };
    let web = if plan.web {
        format!("&PJSIP/{}", web_endpoint(slug, number))
    } else {
        String::new()
    };
    format!("exten => {number},hint,PJSIP/{slug}-{number}{web}{device}\n")
}

/// `exten` di un interno nel context interno. Senza cellulare né postazione
/// possibile, il `Dial` della Fase 1. Altrimenti il `Dial` aggiunge:
/// - la postazione in cui l'interno è entrato, se `ygg/{slug}/at/{interno}`
///   la indica, la postazione conferma (`ygg/{slug}/hotdesk/{postazione}`
///   è l'interno) ed esiste (`DIALPLAN_EXISTS` del suo context): così un
///   valore rimasto in AstDB non fa squillare un endpoint qualsiasi;
/// - il cellulare, con un canale `Local` nel context
///   `tenant-{slug}-mob_{interno}` (vedi [`mobile_context`]).
///
/// I valori letti da AstDB passano da `FILTER` con i caratteri degli
/// identificatori: niente `&` né `-`, quindi nessun altro endpoint e nessun
/// altro tenant.
///
/// Con più telefoni (`max_contacts` > 1) il `Dial` chiama ogni contatto
/// registrato (vedi [`contacts_steps`]): `PJSIP/{slug}-{numero}` da solo ne
/// chiamerebbe uno. Un interno a un solo telefono resta come nella Fase 1.
///
/// Con un follow-me utilizzabile (`follow_me`) il primo passo controlla la
/// sua chiave AstDB e, se è attivo, passa al suo context. Con un filtro
/// segretaria (`filter`, la copia dello stato) lo precede il controllo del
/// filtro (vedi `config_gen_services.rs`): prima il filtro, poi il flusso
/// normale.
///
/// Con la casella vocale attiva, dopo il `Dial` i passi `voicemail` (il ramo
/// su `DIALSTATUS`, vedi `config_gen_voicemail.rs`); vuoto senza casella o
/// con tutte le opzioni spente. `timeout`: i secondi di squillo del `Dial`
/// (vedi `vm::dial_timeout`), nessun limite se assente.
///
/// `recording`: i passi delle registrazioni prima del `Dial` (regole
/// dell'interno e di chi chiama, tasto), con le loro opzioni del `Dial` in
/// `options` (vedi `config_gen_recording.rs`); vuoti senza registrazioni.
///
/// Con il non disturbare (`dnd`, i passi della sua uscita, vedi
/// `config_gen_dnd.rs`) il controllo della chiave sta dopo il filtro e
/// prima del follow-me, quindi prima di contatti, postazione e cellulare;
/// dopo il `Dial` (e la casella) l'exten chiude, poi l'etichetta `dnd`.
#[allow(clippy::too_many_arguments)]
fn extension_exten(
    slug: &str,
    plan: &ExtensionPlan<'_>,
    has_desks: bool,
    follow_me: Option<bool>,
    filter: Option<bool>,
    dnd: Option<&[String]>,
    voicemail: &[String],
    timeout: Option<u32>,
    recording: &[String],
    options: &str,
) -> String {
    let number = plan.extension.number.as_str();
    let timeout = timeout
        .map(|seconds| seconds.to_string())
        .unwrap_or_default();
    let dial = |destinations: &str| dial_step(slug, destinations, &timeout, options);
    let mobile = plan
        .mobile
        .map(|(target, _)| format!("&Local/{target}@tenant-{slug}-mob_{number}"))
        .unwrap_or_default();
    // Il browser registrato squilla insieme al telefono (spec 12 §9.4).
    let web = if plan.web { WEB_DIAL } else { "" };
    let desk = has_desks && plan.can_occupy;
    let contacts = plan.max_contacts > 1;
    let check: Vec<String> = filter
        .map(|active_copy| services::filter_check(slug, number, active_copy))
        .into_iter()
        .chain(dnd.map(|_| dnd::dnd_check(slug, number)))
        .chain(follow_me.map(|active_copy| apps::follow_me_check(slug, number, active_copy)))
        .collect();
    // Dopo il `Dial`: la chiusura e l'uscita del non disturbare.
    let block = |mut steps: Vec<String>| {
        if let Some(exit) = dnd {
            steps.push(DIAL_HANGUP.to_string());
            steps.extend_from_slice(exit);
        }
        exten_block(number, &steps)
    };
    if !desk && !contacts {
        if !check.is_empty() || !voicemail.is_empty() || !recording.is_empty() || plan.web {
            let mut steps = check;
            steps.extend_from_slice(recording);
            if plan.web {
                steps.push(web_dial_steps(slug, number));
            }
            steps.push(dial(&format!("PJSIP/{slug}-{number}{web}{mobile}")));
            steps.extend_from_slice(voicemail);
            return block(steps);
        }
        return block(vec![dial(&format!("PJSIP/{slug}-{number}{mobile}"))]);
    }
    let mut steps = check;
    // Prima di `contacts_steps` e `desk_steps`: questo salta all'etichetta
    // `dial` e un passo messo dopo non girerebbe (Ruling P14).
    if plan.web {
        steps.push(web_dial_steps(slug, number));
    }
    if contacts {
        steps.extend(contacts_steps(slug, number));
    } else {
        steps.push(format!("Set(YGG_DIAL=PJSIP/{slug}-{number})"));
    }
    steps.extend_from_slice(recording);
    if !desk {
        steps.push(dial(&format!("${{YGG_DIAL}}{web}{mobile}")));
        steps.extend_from_slice(voicemail);
        return block(steps);
    }
    steps.extend(desk_steps(slug, number));
    steps.push(format!(
        "(dial){}",
        dial(&format!("${{YGG_DIAL}}{web}{mobile}"))
    ));
    steps.extend_from_slice(voicemail);
    block(steps)
}

/// Passi che aggiungono a `YGG_DIAL` la postazione occupata dall'interno
/// `number` (vedi [`extension_exten`]), poi saltano all'etichetta `dial`, che
/// il chiamante mette sul `Dial`. Usati anche dai membri dei ring group.
fn desk_steps(slug: &str, number: &str) -> Vec<String> {
    let mut steps = desk_check_steps(slug, number, "dial");
    steps.extend([
        format!("GotoIf($[! ${{DIALPLAN_EXISTS(tenant-{slug}-desk_${{YGG_AT}})}}]?dial)"),
        format!("Set(YGG_DIAL=${{YGG_DIAL}}&PJSIP/{slug}-${{YGG_AT}})"),
    ]);
    steps
}

/// Valore AstDB `{family}/{key}` ridotto ai caratteri di un identificatore.
fn db_ident(family: &str, key: &str) -> String {
    format!(
        "${{FILTER(0-9a-zA-Z_,${{DB({})}})}}",
        astdb::key(family, key)
    )
}

/// Postazione occupata dall'interno `who` in `YGG_AT`; salto a `label` se
/// non ne occupa nessuna o se la postazione non lo conferma
/// (`hotdesk/{postazione}` diverso da `who`: un accesso rimasto a metà).
pub(crate) fn desk_check_steps(slug: &str, who: &str, label: &str) -> Vec<String> {
    vec![
        format!("Set(YGG_AT={})", db_ident(&astdb::family_at(slug), who)),
        format!("GotoIf($[\"${{YGG_AT}}\"=\"\"]?{label})"),
        format!(
            "GotoIf($[\"{}\"!=\"{who}\"]?{label})",
            db_ident(&astdb::family_hotdesk(slug), "${YGG_AT}")
        ),
    ]
}

/// Occupante della postazione `desk` nella variabile `var`
/// (`hotdesk/{desk}`).
fn desk_occupant_step(slug: &str, desk: &str, var: &str) -> String {
    format!(
        "Set({var}={})",
        db_ident(&astdb::family_hotdesk(slug), desk)
    )
}

/// Salto a `label` se l'occupante in `var` non conferma la postazione
/// `desk` (`at/{occupante}` diverso da `desk`).
fn desk_occupant_crossed_step(slug: &str, desk: &str, var: &str, label: &str) -> String {
    format!(
        "GotoIf($[\"{}\"!=\"{desk}\"]?{label})",
        db_ident(&astdb::family_at(slug), &format!("${{{var}}}"))
    )
}

/// Passi che mettono in `YGG_DIAL` un canale per ogni contatto registrato
/// dell'interno: `PJSIP/{slug}-{numero}/{uri}`, con i contatti letti da
/// `PJSIP_AOR(…,contact)` (al massimo 5, come `max_devices`) e l'URI di
/// ciascuno da `PJSIP_CONTACT(…,uri)`. Senza contatti `YGG_DIAL` resta
/// `PJSIP/{slug}-{numero}`, come per un solo telefono (esito
/// CHANUNAVAIL): il `Dial` non resta mai senza argomenti né comincia con
/// `&`.
///
/// Non si usa `PJSIP_DIAL_CONTACTS`: restituisce gli URI così come li ha
/// mandati il telefono nel Contact, e un `&` o una `,` nella parte utente
/// aggiungerebbero destinazioni o opzioni al `Dial`. Qui l'URI passa da
/// `FILTER` senza `&`, `,`, parentesi, `$` e virgolette, e ogni canale
/// comincia con l'endpoint dell'interno (il `;` dei parametri dell'URI resta,
/// scritto `\;` perché in `extensions.conf` comincerebbe un commento). Le
/// espressioni non mettono mai
/// l'URI fra virgolette (`LEN`), e nessun `ExecIf` lo contiene (i `:`
/// dell'URI separerebbero i suoi rami).
fn contacts_steps(slug: &str, number: &str) -> Vec<String> {
    vec![
        format!("Set(YGG_CL=${{PJSIP_AOR({slug}-{number},contact)}})"),
        "Set(YGG_DIAL=)".to_string(),
        "Set(YGG_CI=0)".to_string(),
        "(contact)Set(YGG_CI=$[${YGG_CI} + 1])".to_string(),
        "GotoIf($[${YGG_CI} > 5]?contacts)".to_string(),
        "Set(YGG_CC=${CUT(YGG_CL,\\,,${YGG_CI})})".to_string(),
        "GotoIf($[${LEN(${YGG_CC})} = 0]?contacts)".to_string(),
        "Set(YGG_CU=${FILTER(-0-9a-zA-Z.:@_\\;=+[],${PJSIP_CONTACT(${YGG_CC},uri)})})".to_string(),
        "GotoIf($[${LEN(${YGG_CU})} = 0]?contact)".to_string(),
        format!("Set(YGG_DIAL=${{YGG_DIAL}}&PJSIP/{slug}-{number}/${{YGG_CU}})"),
        "Goto(contact)".to_string(),
        "(contacts)Set(YGG_DIAL=${YGG_DIAL:1})".to_string(),
        format!("ExecIf($[${{LEN(${{YGG_DIAL}})}} = 0]?Set(YGG_DIAL=PJSIP/{slug}-{number}))"),
    ]
}

/// Context `tenant-{slug}-mob_{interno}` del canale `Local` verso il
/// cellulare: la chiamata esce come se la componesse l'interno (suo
/// CallerID, suo `YGG_OUT_CID`) dal context delle sue rotte. Con
/// `After` aspetta prima di uscire: il `Dial` dell'interno fa squillare
/// subito i telefoni e la postazione. Il marcatore `kind: ring` dice al
/// registro chiamate che il canale è lo squillo del cellulare.
fn mobile_context(slug: &str, plan: &ExtensionPlan<'_>) -> Option<String> {
    let (target, mode) = plan.mobile?;
    let number = plan.extension.number.as_str();
    let mut steps = caller_profile(plan.extension);
    if let MobileMode::After { seconds } = mode {
        steps.push(format!("Wait({seconds})"));
    }
    steps.push(format!(
        "UserEvent(YggStep,kind: ring,extension: {number},number: {target})"
    ));
    steps.push(format!("Goto({},{target},1)", plan.outgoing));
    let mut out = format!("[tenant-{slug}-mob_{number}]\n");
    exten_block_into(&mut out, target, &steps);
    out.push('\n');
    Some(out)
}

/// Context `tenant-{slug}-as_{interno}` di ogni interno che può occupare una
/// postazione (non è una postazione e ha un numero di sole cifre; il PIN
/// serve solo da telefono, dal pannello si entra senza): `s` imposta il suo
/// CallerID (subroutine chiamata dalla postazione occupata) e l'`include` dà
/// le sue rotte. Solo se il tenant ha postazioni: altrimenti nessuno lo usa.
fn occupant_context(
    slug: &str,
    plan: &ExtensionPlan<'_>,
    has_desks: bool,
    recording: &rec::TenantRecording<'_>,
) -> Option<String> {
    if !(has_desks && plan.can_occupy) {
        return None;
    }
    let mut steps = caller_profile(plan.extension);
    steps.extend(recording.occupant_steps(plan.extension));
    steps.push("Return()".to_string());
    let mut out = format!(
        "[tenant-{slug}-as_{number}]\ninclude => {outgoing}\n",
        number = plan.extension.number,
        outgoing = plan.outgoing,
    );
    exten_block_into(&mut out, "s", &steps);
    out.push('\n');
    Some(out)
}

/// Context `tenant-{slug}-desk_{postazione}` dell'endpoint di una
/// postazione. Se AstDB dice che è occupata
/// (`ygg/{slug}/hotdesk/{postazione}`, confermato da
/// `ygg/{slug}/at/{occupante}`) e l'occupante ha un context `as_`
/// (cioè può occupare una postazione), la chiamata esce come l'occupante:
/// marcatore `kind: hotdesk` per il registro chiamate, CallerID
/// dell'occupante e `Goto` nel suo context `as_`. Altrimenti esce come la
/// postazione. `YGG_DESK` dice a `*11`/`*12` da quale postazione si chiama.
///
/// Una parte trasferita dalla postazione (REFER) passa anch'essa da qui, ma
/// con un altro endpoint: con la postazione occupata va nel context `as_`
/// dell'occupante (la sua classe) senza la subroutine, quindi con il suo
/// CallerID e senza marcatore né `YGG_DESK`; con la postazione libera esce
/// come la postazione.
///
/// Il ramo prende ogni numero (`!`), quindi anche `h` e `s`: hanno un
/// `exten` proprio che chiude. Il numero composto arriva al `Goto` filtrato
/// in `YGG_EXTEN`; vuoto o `s` chiude anch'esso, senza `Goto` verso un
/// numero che non esiste.
fn desk_context(slug: &str, plan: &ExtensionPlan<'_>) -> Option<String> {
    if !plan.desk {
        return None;
    }
    let desk = plan.extension.number.as_str();
    let exten = "${YGG_EXTEN}";
    let occupant = desk_occupant_step(slug, desk, "YGG_USER");
    let known = format!("GotoIf($[! ${{DIALPLAN_EXISTS(tenant-{slug}-as_${{YGG_USER}})}}]?free)");
    // Occupata solo se anche `at/{occupante}` indica questa postazione
    // (stessa regola del servizio): un valore rimasto da un accesso a metà
    // non fa uscire le chiamate come un altro interno.
    let crossed = desk_occupant_crossed_step(slug, desk, "YGG_USER", "free");
    let steps = [
        "Set(YGG_EXTEN=${FILTER(0-9a-zA-Z+*#,${EXTEN})})".to_string(),
        "GotoIf($[\"${YGG_EXTEN}\"=\"\" | \"${YGG_EXTEN}\"=\"s\"]?end)".to_string(),
        // Il filtro ha tolto caratteri: quello che resta potrebbe essere
        // un'estensione speciale (`h`, `i`, `t`, `e`, `o`, `a`).
        "GotoIf($[${LEN(${EXTEN})} != ${LEN(${YGG_EXTEN})}]?end)".to_string(),
        // Solo il telefono della postazione esce come l'occupante; una
        // parte trasferita (altro endpoint) va al ramo `moved`.
        format!("GotoIf($[\"${{CHANNEL(endpoint)}}\"!=\"{slug}-{desk}\"]?moved)"),
        format!("Set(YGG_DESK={desk})"),
        occupant.clone(),
        "GotoIf($[\"${YGG_USER}\"=\"\"]?free)".to_string(),
        known.clone(),
        crossed.clone(),
        format!("UserEvent(YggStep,kind: hotdesk,desk: {desk},user: ${{YGG_USER}})"),
        format!("Gosub(tenant-{slug}-as_${{YGG_USER}},s,1)"),
        format!("Goto(tenant-{slug}-as_${{YGG_USER}},{exten},1)"),
        // Parte trasferita: classe dell'occupante, CallerID suo.
        format!("(moved){occupant}"),
        "GotoIf($[\"${YGG_USER}\"=\"\"]?free)".to_string(),
        known,
        crossed,
        format!("Goto(tenant-{slug}-as_${{YGG_USER}},{exten},1)"),
        format!("(free)Goto({},{exten},1)", plan.outgoing),
        format!("(end){DIAL_HANGUP}"),
    ];
    let mut out =
        format!("[tenant-{slug}-desk_{desk}]\nexten => h,1,Hangup()\nexten => s,1,{DIAL_HANGUP}\n");
    exten_block_into(&mut out, "_[+0-9a-zA-Z*#]!", &steps);
    out.push('\n');
    Some(out)
}

/// Passi che rifiutano `*11`/`*12` se il canale non è quello di una
/// postazione: `YGG_DESK` è impostato solo dai context `desk_`, e l'endpoint
/// del canale deve essere proprio quella postazione.
fn desk_guard(slug: &str) -> Vec<String> {
    vec![
        "GotoIf($[\"${YGG_DESK}\"=\"\"]?refuse)".to_string(),
        format!("GotoIf($[\"${{CHANNEL(endpoint)}}\"!=\"{slug}-${{YGG_DESK}}\"]?refuse)"),
        format!("GotoIf($[! ${{DIALPLAN_EXISTS(tenant-{slug}-desk_${{YGG_DESK}})}}]?refuse)"),
    ]
}

/// Passi finali di rifiuto (etichetta `refuse`): tono di congestione.
fn refuse_steps() -> [String; 4] {
    [
        "(refuse)Answer()".to_string(),
        "Playtones(480+620/250,0/250)".to_string(),
        "Wait(3)".to_string(),
        DIAL_HANGUP.to_string(),
    ]
}

/// Context `tenant-{slug}-sys_hotdesk`, raggiunto da `*11` (`login`) e
/// `*12` (`logout`) del context interno, solo dalle postazioni.
///
/// Accesso, guidato da toni (non ci sono file audio): un bip, il numero
/// dell'interno (filtrato a cifre), due bip, il PIN. L'hash di quanto
/// digitato si confronta in `tenant-{slug}-sys_pin` dentro un'espressione:
/// il log verboso dell'esecuzione mostra solo l'esito, mai PIN o hash
/// calcolato, e il PIN letto si cancella subito dal canale. Se il PIN è
/// giusto:
/// - l'occupante precedente della postazione esce (`at` cancellato se
///   puntava qui, evento `logout`);
/// - l'utente esce dalla postazione in cui era (`hotdesk` cancellato se era
///   suo, evento `logout`);
/// - AstDB riceve `ygg/{slug}/hotdesk/{postazione}` = interno e
///   `ygg/{slug}/at/{interno}` = postazione, poi l'evento `login`.
///
/// Tentativi sbagliati, contati due volte con le stesse soglie: per
/// postazione (`pinfirst`, inizio della finestra, e `pinfail`, conteggio) e
/// per interno digitato, se ha un PIN (`pinfirst_user`, `pinfail_user`): così
/// chi prova i PIN di un interno cambiando postazione viene fermato. Al
/// quinto errore entro 900 s `pinlock` (o `pinlock_user`) = adesso + 900 s:
/// la postazione, o l'interno da qualunque postazione, è rifiutato fino ad
/// allora e Asterisk scrive un `WARNING` nel suo log. Ogni errore emette
/// `denied`; un accesso riuscito azzera i contatori della postazione e
/// dell'interno.
/// I valori numerici letti da AstDB passano da `FILTER` e lo `0` davanti
/// li rende numeri anche se mancano.
fn hotdesk_context(slug: &str) -> String {
    let db =
        |family: &str, key: &str| astdb::key(&astdb::family(slug, family), &format!("${{{key}}}"));
    let mut login = desk_guard(slug);
    login.extend([
        "Answer()".to_string(),
        format!("Set(YGG_N=${{FILTER(0-9,${{DB({})}})}})", db("pinlock", "YGG_DESK")),
        "GotoIf($[0${YGG_N} > ${EPOCH}]?refuse)".to_string(),
        "Playtones(!440/300)".to_string(),
        "Read(YGG_USER,,20,,1,10)".to_string(),
        "Set(YGG_USER=${FILTER(0-9,${YGG_USER})})".to_string(),
        "GotoIf($[\"${YGG_USER}\"=\"\"]?pin)".to_string(),
        format!("Set(YGG_N=${{FILTER(0-9,${{DB({})}})}})", db("pinlock_user", "YGG_USER")),
        "GotoIf($[0${YGG_N} > ${EPOCH}]?refuse)".to_string(),
        "(pin)Playtones(!440/150,!0/100,!440/150)".to_string(),
        "Read(YGG_PIN,,8,,1,10)".to_string(),
        "Set(YGG_OK=0)".to_string(),
        "GotoIf($[\"${YGG_USER}\"=\"\"]?verify)".to_string(),
        format!("GotoIf($[! ${{DIALPLAN_EXISTS(tenant-{slug}-sys_pin,${{YGG_USER}},1)}}]?verify)"),
        format!("Gosub(tenant-{slug}-sys_pin,${{YGG_USER}},1)"),
        "Set(YGG_OK=${GOSUB_RETVAL})".to_string(),
        "(verify)Set(YGG_PIN=)".to_string(),
        "GotoIf($[\"${YGG_OK}\"!=\"1\"]?bad)".to_string(),
        format!("Set(YGG_N=${{DB_DELETE({})}})", db("pinfail", "YGG_DESK")),
        format!("Set(YGG_N=${{DB_DELETE({})}})", db("pinfirst", "YGG_DESK")),
        format!("Set(YGG_N=${{DB_DELETE({})}})", db("pinfail_user", "YGG_USER")),
        format!("Set(YGG_N=${{DB_DELETE({})}})", db("pinfirst_user", "YGG_USER")),
        format!("Set(YGG_OLD=${{FILTER(0-9a-zA-Z_,${{DB({})}})}})", db("hotdesk", "YGG_DESK")),
        "GotoIf($[\"${YGG_OLD}\"=\"\" | \"${YGG_OLD}\"=\"${YGG_USER}\"]?move)".to_string(),
        format!(
            "GotoIf($[\"${{FILTER(0-9a-zA-Z_,${{DB({})}})}}\"!=\"${{YGG_DESK}}\"]?oldevent)",
            db("at", "YGG_OLD")
        ),
        format!("Set(YGG_N=${{DB_DELETE({})}})", db("at", "YGG_OLD")),
        format!(
            "Set(DEVICE_STATE({})=UNAVAILABLE)",
            apps::desk_device(slug, "${YGG_OLD}")
        ),
        "(oldevent)UserEvent(YggHotDesk,action: logout,desk: ${YGG_DESK},user: ${YGG_OLD})"
            .to_string(),
        format!("(move)Set(YGG_PREV=${{FILTER(0-9a-zA-Z_,${{DB({})}})}})", db("at", "YGG_USER")),
        "GotoIf($[\"${YGG_PREV}\"=\"\" | \"${YGG_PREV}\"=\"${YGG_DESK}\"]?store)".to_string(),
        format!(
            "GotoIf($[\"${{FILTER(0-9a-zA-Z_,${{DB({})}})}}\"!=\"${{YGG_USER}}\"]?store)",
            db("hotdesk", "YGG_PREV")
        ),
        format!("Set(YGG_N=${{DB_DELETE({})}})", db("hotdesk", "YGG_PREV")),
        // La postazione lasciata dall'utente non ha più la sua spia.
        dnd::hotdesk_free_step(slug, "YGG_PREV"),
        "UserEvent(YggHotDesk,action: logout,desk: ${YGG_PREV},user: ${YGG_USER})".to_string(),
        format!("(store)Set(DB({})=${{YGG_USER}})", db("hotdesk", "YGG_DESK")),
        format!("Set(DB({})=${{YGG_DESK}})", db("at", "YGG_USER")),
        format!(
            "Set(DEVICE_STATE({})=NOT_INUSE)",
            apps::desk_device(slug, "${YGG_USER}")
        ),
        // La spia del non disturbare della postazione copia quella
        // dell'occupante (spec §7 della presenza).
        dnd::hotdesk_login_step(slug),
        "UserEvent(YggHotDesk,action: login,desk: ${YGG_DESK},user: ${YGG_USER})".to_string(),
        "Playtones(!523/150,!659/150,!784/300)".to_string(),
        "Wait(1)".to_string(),
        DIAL_HANGUP.to_string(),
        format!("(bad)Set(YGG_N=${{FILTER(0-9,${{DB({})}})}})", db("pinfirst", "YGG_DESK")),
        "GotoIf($[0${YGG_N} + 900 > ${EPOCH}]?count)".to_string(),
        format!("Set(DB({})=${{EPOCH}})", db("pinfirst", "YGG_DESK")),
        format!("Set(DB({})=0)", db("pinfail", "YGG_DESK")),
        format!(
            "(count)Set(YGG_N=$[0${{FILTER(0-9,${{DB({})}})}} + 1])",
            db("pinfail", "YGG_DESK")
        ),
        format!("Set(DB({})=${{YGG_N}})", db("pinfail", "YGG_DESK")),
        "UserEvent(YggHotDesk,action: denied,desk: ${YGG_DESK},user: ${YGG_USER})".to_string(),
        "GotoIf($[${YGG_N} < 5]?user)".to_string(),
        format!("Set(DB({})=$[${{EPOCH}} + 900])", db("pinlock", "YGG_DESK")),
        format!("Set(YGG_N=${{DB_DELETE({})}})", db("pinfail", "YGG_DESK")),
        format!("Set(YGG_N=${{DB_DELETE({})}})", db("pinfirst", "YGG_DESK")),
        format!(
            "Log(WARNING,tenant {slug}: postazione ${{YGG_DESK}} bloccata per 15 minuti dopo 5 PIN sbagliati)"
        ),
        // Stesso conteggio per l'interno, solo se ha un PIN (una voce in
        // `sys_pin`): numeri digitati a caso non lasciano chiavi in AstDB.
        "(user)GotoIf($[\"${YGG_USER}\"=\"\"]?refuse)".to_string(),
        format!("GotoIf($[! ${{DIALPLAN_EXISTS(tenant-{slug}-sys_pin,${{YGG_USER}},1)}}]?refuse)"),
        format!("Set(YGG_N=${{FILTER(0-9,${{DB({})}})}})", db("pinfirst_user", "YGG_USER")),
        "GotoIf($[0${YGG_N} + 900 > ${EPOCH}]?ucount)".to_string(),
        format!("Set(DB({})=${{EPOCH}})", db("pinfirst_user", "YGG_USER")),
        format!("Set(DB({})=0)", db("pinfail_user", "YGG_USER")),
        format!(
            "(ucount)Set(YGG_N=$[0${{FILTER(0-9,${{DB({})}})}} + 1])",
            db("pinfail_user", "YGG_USER")
        ),
        format!("Set(DB({})=${{YGG_N}})", db("pinfail_user", "YGG_USER")),
        "GotoIf($[${YGG_N} < 5]?refuse)".to_string(),
        format!("Set(DB({})=$[${{EPOCH}} + 900])", db("pinlock_user", "YGG_USER")),
        format!(
            "Log(WARNING,tenant {slug}: interno ${{YGG_USER}} bloccato per 15 minuti dopo 5 PIN sbagliati)"
        ),
        format!("Set(YGG_N=${{DB_DELETE({})}})", db("pinfail_user", "YGG_USER")),
        format!("Set(YGG_N=${{DB_DELETE({})}})", db("pinfirst_user", "YGG_USER")),
    ]);
    login.extend(refuse_steps());

    let mut logout = desk_guard(slug);
    logout.extend([
        "Answer()".to_string(),
        format!(
            "Set(YGG_OLD=${{FILTER(0-9a-zA-Z_,${{DB({})}})}})",
            db("hotdesk", "YGG_DESK")
        ),
        "GotoIf($[\"${YGG_OLD}\"=\"\"]?done)".to_string(),
        format!("Set(YGG_N=${{DB_DELETE({})}})", db("hotdesk", "YGG_DESK")),
        // La postazione libera spegne la spia del non disturbare (§7).
        dnd::hotdesk_free_step(slug, "YGG_DESK"),
        format!(
            "GotoIf($[\"${{FILTER(0-9a-zA-Z_,${{DB({})}})}}\"!=\"${{YGG_DESK}}\"]?event)",
            db("at", "YGG_OLD")
        ),
        format!("Set(YGG_N=${{DB_DELETE({})}})", db("at", "YGG_OLD")),
        format!(
            "Set(DEVICE_STATE({})=UNAVAILABLE)",
            apps::desk_device(slug, "${YGG_OLD}")
        ),
        "(event)UserEvent(YggHotDesk,action: logout,desk: ${YGG_DESK},user: ${YGG_OLD})"
            .to_string(),
        "(done)Playtones(!784/150,!659/150,!523/300)".to_string(),
        "Wait(1)".to_string(),
        DIAL_HANGUP.to_string(),
    ]);
    logout.extend(refuse_steps());

    let mut out = format!("[tenant-{slug}-sys_hotdesk]\n");
    exten_block_into(&mut out, "login", &login);
    exten_block_into(&mut out, "logout", &logout);
    out.push('\n');
    out
}

/// Context `tenant-{slug}-sys_pin`: per ogni interno con PIN, una
/// subroutine che restituisce 1 se `SHA1("{slug}:{interno}:{PIN digitato}")`
/// è l'hash conservato. Non è incluso da nessun context: si raggiunge solo
/// con il `Gosub` di `*11`.
fn pin_context(slug: &str, plans: &[ExtensionPlan<'_>]) -> String {
    let mut out = String::new();
    for plan in plans {
        if let Some(hash) = plan.pin_hash {
            let _ = writeln!(
                out,
                "exten => {number},1,Return(${{IF($[\"${{SHA1({slug}:${{YGG_USER}}:${{FILTER(0-9,${{YGG_PIN}})}})}}\"=\"{hash}\"]?1:0)}})",
                number = plan.extension.number
            );
        }
    }
    if out.is_empty() {
        return out;
    }
    format!("[tenant-{slug}-sys_pin]\n{out}\n")
}

/// Dati di un tenant letti da MongoDB. I trunk `ip` non approvati dalla
/// piattaforma e quelli con host non valido (anche un nome per un trunk
/// `ip`) sono già esclusi (con un `warn`): le rotte che li usano diventano
/// orfane, e i trunk esclusi non contano fra gli host condivisi.
struct TenantData {
    slug: TenantSlug,
    extensions: Vec<Extension>,
    trunks: Vec<Trunk>,
    queues: Vec<Queue>,
    outbound_routes: Vec<OutboundRoute>,
    inbound_routes: Vec<InboundRoute>,
    classes: Vec<ClassOfService>,
    /// Orari con un nome valido, per nome.
    schedules: HashMap<String, Schedule>,
    /// Fuso IANA canonico in cui si valutano gli orari.
    timezone: String,
    /// Lingua dei messaggi di sistema.
    language: SystemLanguage,
    /// IVR e ring group con un nome valido.
    ivrs: Vec<Ivr>,
    ring_groups: Vec<RingGroup>,
    sounds: Vec<Sound>,
    /// Lotti di parcheggio e gruppi di paging, controllati dalla
    /// generazione (vedi `config_gen_services.rs`).
    lots: Vec<ParkingLot>,
    page_groups: Vec<PageGroup>,
    /// Filtri segretaria, controllati dalla generazione.
    filters: Vec<SecretaryFilter>,
    /// Caselle vocali, attive o no (Fase 2, pezzo 5).
    boxes: Vec<VoicemailBox>,
    /// Sale di conferenza.
    rooms: Vec<ConferenceRoom>,
    /// Attuatori (Fase 5, pezzo 2).
    actuators: Vec<Actuator>,
    /// Instradamenti dinamici (Fase 5, pezzo 3).
    dynamic_routes: Vec<DynamicRoute>,
    /// Audio dell'avviso delle registrazioni scelto dal tenant (Fase 2,
    /// pezzo 6).
    recording_announce_sound: Option<String>,
    /// Trunk saltati dal degrado del SIP cifrato (spec §12).
    tls_trunks_skipped: usize,
    /// Nome del chiamante dalla rubrica (Fase 3, pezzo 6, spec §9.2): almeno
    /// un contatto e `caller_name` diverso da `mai`. Senza, né la subroutine
    /// né i `Gosub` (testo identico a prima).
    cnam: bool,
}

/// Perché un trunk non entra nella configurazione.
enum TrunkSkip {
    /// Il nome entra nei context, nelle sezioni e nei marcatori del registro
    /// chiamate (`UserEvent`, dove `,` e `)` separano i parametri).
    Name,
    /// Trunk per IP non approvato dalla piattaforma.
    NotApproved,
    Host,
}

/// Il motivo per cui la generazione salta `trunk`, senza log.
fn trunk_skip_reason(trunk: &Trunk) -> Option<TrunkSkip> {
    if validate_identifier(&trunk.name).is_err() {
        return Some(TrunkSkip::Name);
    }
    if trunk.auth_mode == TrunkAuthMode::Ip && trunk.approval != Some(TrunkApproval::Approved) {
        return Some(TrunkSkip::NotApproved);
    }
    if crate::trunk::validate_trunk_host(&trunk.host, trunk.auth_mode).is_err() {
        return Some(TrunkSkip::Host);
    }
    None
}

/// Fuso, lingua dei messaggi di sistema e audio dell'avviso delle
/// registrazioni del tenant; impostazioni illeggibili danno i valori
/// predefiniti con un `warn`.
async fn tenant_settings(
    slug: &str,
    db: &mongodb::Database,
) -> (String, SystemLanguage, Option<String>) {
    match get_settings(db).await {
        Ok(settings) => (
            tenant_timezone(slug, &settings.timezone),
            settings.language,
            settings.recording_announce_sound,
        ),
        Err(error) => {
            tracing::warn!(
                "tenant {slug}: impostazioni illeggibili ({error}); orari nel fuso {DEFAULT_TIMEZONE}, messaggi in italiano"
            );
            (
                DEFAULT_TIMEZONE.to_string(),
                SystemLanguage::default(),
                None,
            )
        }
    }
}

/// Fuso del tenant per il dialplan: il nome IANA canonico, solo con i
/// caratteri dei nomi IANA (entra negli argomenti di `GotoIfTime` e
/// `STRFTIME`). Un valore non valido (documento modificato a mano) dà
/// [`DEFAULT_TIMEZONE`] con un `warn`.
fn tenant_timezone(slug: &str, configured: &str) -> String {
    match canonical_timezone(configured) {
        Ok(name)
            if name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "/_+-".contains(c)) =>
        {
            name
        }
        _ => {
            tracing::warn!(
                "tenant {slug}: fuso orario {} non valido; orari nel fuso {DEFAULT_TIMEZONE}",
                configured.escape_debug()
            );
            DEFAULT_TIMEZONE.to_string()
        }
    }
}

async fn load_tenant(
    mongo: &MongoContext,
    slug: TenantSlug,
    tls_trunks: bool,
) -> Result<TenantData, TelephonyError> {
    let db = mongo.tenant(&slug);
    // Letture indipendenti, in parallelo; i controlli e i `warn` seguono
    // nell'ordine di sempre.
    let settings = async { Ok::<_, TelephonyError>(tenant_settings(slug.as_str(), &db).await) };
    let cnam = async { Ok::<_, TelephonyError>(caller_name_lookup(slug.as_str(), &db).await) };
    let (
        mut trunks,
        mut queues,
        mut classes,
        all_schedules,
        (timezone, language, recording_announce_sound),
        mut ivrs,
        mut ring_groups,
        cnam,
        sounds,
        lots,
        page_groups,
        filters,
        boxes,
        rooms,
        actuators,
        dynamic_routes,
        extensions,
        outbound_routes,
        inbound_routes,
    ) = tokio::try_join!(
        list_trunks(&db),
        list_queues(&db),
        list_classes_of_service(&db),
        list_schedules(&db),
        settings,
        list_ivrs(&db),
        list_ring_groups(&db),
        cnam,
        list_sounds(&db),
        list_lots(&db),
        list_page_groups(&db),
        list_filters(&db),
        list_boxes(&db),
        list_rooms(&db),
        list_actuators(&db),
        list_dynamic_routes(&db),
        list_extensions(&db),
        list_outbound_routes(&db),
        list_inbound_routes(&db),
    )?;
    trunks.retain(|trunk| match trunk_skip_reason(trunk) {
        None => true,
        Some(TrunkSkip::Name) => {
            tracing::warn!(
                "tenant {}: il trunk {} ha un nome non valido; saltato",
                slug.as_str(),
                trunk.name.escape_debug()
            );
            false
        }
        Some(TrunkSkip::NotApproved) => {
            tracing::warn!(
                "tenant {}: il trunk per IP {} non è approvato dalla piattaforma; saltato",
                slug.as_str(),
                trunk.name
            );
            false
        }
        Some(TrunkSkip::Host) => {
            tracing::warn!(
                "tenant {}: il trunk {} ha un host non valido ('{}'); saltato",
                slug.as_str(),
                trunk.name,
                trunk.host.escape_debug()
            );
            false
        }
    });
    // Degrado del SIP cifrato (spec §12): un trunk `tls` senza trasporto TLS
    // o senza archivio delle CA, e un trunk «obbligatoria» senza `tls`, non
    // si scrivono (mai in chiaro). Un `warn` per tenant, con i soli conteggi.
    let before = trunks.len();
    trunks.retain(|trunk| match trunk.transport {
        TrunkTransport::Tls => tls_trunks,
        TrunkTransport::Udp => trunk.encryption != Encryption::Obbligatoria,
    });
    let tls_trunks_skipped = before - trunks.len();
    if tls_trunks_skipped > 0 {
        tracing::warn!(
            "tenant {}: {tls_trunks_skipped} trunk cifrati saltati (SIP cifrato spento, archivio delle CA assente o cifratura senza TLS)",
            slug.as_str()
        );
    }
    let mut preferred_udp = 0;
    for trunk in &mut trunks {
        if trunk.transport == TrunkTransport::Udp && trunk.encryption != Encryption::Nessuna {
            trunk.encryption = Encryption::Nessuna;
            preferred_udp += 1;
        }
    }
    if preferred_udp > 0 {
        tracing::warn!(
            "tenant {}: {preferred_udp} trunk UDP con cifratura «preferita»: scritti senza cifratura",
            slug.as_str()
        );
    }
    // Il limite di canali entra nel dialplan: fuori intervallo (documento
    // modificato a mano) vale come nessun limite.
    for trunk in &mut trunks {
        if let Some(limit) = trunk.max_channels
            && !MAX_CHANNELS_RANGE.contains(&limit)
        {
            tracing::warn!(
                "tenant {}: il trunk {} ha il limite di canali {limit}, fuori da {}-{}; nessun limite",
                slug.as_str(),
                trunk.name,
                MAX_CHANNELS_RANGE.start(),
                MAX_CHANNELS_RANGE.end()
            );
            trunk.max_channels = None;
        }
    }
    // Il numero della coda entra in `queues.conf`, nel dialplan e nei
    // marcatori del registro chiamate.
    queues.retain(|queue| {
        let valid = validate_identifier(&queue.number).is_ok();
        if !valid {
            tracing::warn!(
                "tenant {}: la coda {} ha un numero non valido; saltata",
                slug.as_str(),
                queue.number.escape_debug()
            );
        }
        valid
    });
    // Il nome della classe entra nel nome del context.
    classes.retain(|class| {
        let valid = validate_name(&class.name).is_ok();
        if !valid {
            tracing::warn!(
                "tenant {}: la classe di servizio {} ha un nome non valido; saltata",
                slug.as_str(),
                class.name.escape_debug()
            );
        }
        valid
    });
    // Il nome dell'orario entra nel nome del context.
    let mut schedules = HashMap::new();
    for schedule in all_schedules {
        if validate_identifier(&schedule.name).is_ok() {
            schedules.insert(schedule.name.clone(), schedule);
        } else {
            tracing::warn!(
                "tenant {}: l'orario {} ha un nome non valido; saltato",
                slug.as_str(),
                schedule.name.escape_debug()
            );
        }
    }
    // I nomi di IVR e ring group entrano nei nomi dei context e nei
    // marcatori.
    let valid_name = |kind: &str, name: &str| {
        let valid = validate_identifier(name).is_ok();
        if !valid {
            tracing::warn!(
                "tenant {}: {kind} {} ha un nome non valido; saltato",
                slug.as_str(),
                name.escape_debug()
            );
        }
        valid
    };
    ivrs.retain(|ivr| valid_name("l'IVR", &ivr.name));
    ring_groups.retain(|group| valid_name("il ring group", &group.name));
    Ok(TenantData {
        cnam,
        classes,
        schedules,
        timezone,
        language,
        ivrs,
        ring_groups,
        sounds,
        lots,
        page_groups,
        filters,
        boxes,
        rooms,
        actuators,
        dynamic_routes,
        recording_announce_sound,
        tls_trunks_skipped,
        extensions,
        trunks,
        queues,
        outbound_routes,
        inbound_routes,
        slug,
    })
}

/// `true` se il tenant ha almeno un contatto nella rubrica condivisa o
/// almeno un interno legato a un utente, e `caller_name` diverso da `mai`
/// (spec §9.2 del pezzo 6 e §7.7 del pezzo 7). Il numero di contatti
/// personali non conta: crearli o cancellarli non rigenera mai la
/// configurazione. Rubrica, interni o impostazioni illeggibili: nessuna
/// ricerca, con un `warn` (la chiamata tiene il nome del provider, la
/// generazione continua).
async fn caller_name_lookup(slug: &str, db: &mongodb::Database) -> bool {
    let read = async {
        let settings = load_contacts_settings(db).await?;
        if settings.caller_name == CallerNameMode::Mai {
            return Ok(false);
        }
        if ContactStore::shared(db).count().await? > 0 {
            return Ok(true);
        }
        let linked = db
            .collection::<mongodb::bson::Document>(EXTENSIONS_COLLECTION)
            .count_documents(mongodb::bson::doc! { "user_id": { "$type": "string" } })
            .limit(1)
            .await?;
        Ok::<bool, TelephonyError>(linked > 0)
    };
    read.await.unwrap_or_else(|error| {
        tracing::warn!(
            "tenant {slug}: rubrica illeggibile ({error}); nessuna ricerca del nome del chiamante"
        );
        false
    })
}

/// Context `ygg-astdb`: accesso ad AstDB per `yggdrasil` via ARI
/// (`yggdrasil_ari::AstDbClient`), al posto di AMI e di
/// `/asterisk/variable`. Fuori da ogni `tenant-…` e mai incluso: nessun
/// endpoint lo raggiunge, ci arriva solo un canale
/// `Local/answer@ygg-astdb` creato via ARI, la cui parte `;1` esegue `run`
/// con le variabili della richiesta. Famiglia, chiave e valore passano da
/// `FILTER` (il `-` in testa è il trattino letterale degli slug) e le chiavi
/// stanno sempre sotto `ygg/`. Ogni esito torna con
/// `UserEvent(YggAstDb,req: …,status: …)`; `tree` manda un evento per chiave
/// e poi il conteggio. `tree` non dà mai un elenco parziale per completo:
/// `Set` tronca in silenzio a VAR_BUF_SIZE (4096 byte, quindi 4095
/// caratteri) il risultato di `DB_KEYS`, perciò un elenco da 4000 caratteri
/// in su, o più di 1000 chiavi, chiude con `status: error,reason: size`; una
/// chiave che il filtro cambierebbe chiude con `reason: key` e la chiave
/// filtrata, da cancellare a mano. `delif` cancella la chiave solo se il
/// valore è ancora quello atteso (`YGG_VALUE`), nella stessa esecuzione del
/// dialplan. `YGG_OP` passa da `FILTER(a-z,…)`. Nel dialplan `DB()` e
/// `DB_DELETE()` non sono bloccate come "pericolose" (verificato su
/// Asterisk 22.11). Scrivere o cancellare una chiave `{slug}/at` aggiorna
/// anche il device della postazione dell'operatore (`apps::desk_device`).
fn astdb_context() -> String {
    "[ygg-astdb]\n\
     exten => answer,1,Answer()\n\
     same => n,Wait(10)\n\
     same => n,Hangup()\n\
     exten => run,1,Set(YGG_R=${FILTER(0-9a-zA-Z,${YGG_REQ})})\n\
     same => n,Set(YGG_F=${FILTER(-0-9a-zA-Z_/,${YGG_FAMILY})})\n\
     same => n,Set(YGG_K=${FILTER(-0-9a-zA-Z_,${YGG_KEY})})\n\
     same => n,Set(YGG_V=${FILTER(-0-9a-zA-Z_,${YGG_VALUE})})\n\
     same => n,Set(YGG_O=${FILTER(a-z,${YGG_OP})})\n\
     same => n,GotoIf($[\"${YGG_R}\"=\"\" | \"${YGG_F}\"=\"\"]?bad)\n\
     same => n,GotoIf($[\"${YGG_O}\"=\"get\"]?get)\n\
     same => n,GotoIf($[\"${YGG_O}\"=\"put\"]?put)\n\
     same => n,GotoIf($[\"${YGG_O}\"=\"del\"]?del)\n\
     same => n,GotoIf($[\"${YGG_O}\"=\"delif\"]?delif)\n\
     same => n,GotoIf($[\"${YGG_O}\"=\"tree\"]?tree)\n\
     same => n(bad),UserEvent(YggAstDb,req: ${YGG_R},status: error)\n\
     same => n,Hangup()\n\
     same => n(get),GotoIf($[\"${YGG_K}\"=\"\"]?bad)\n\
     same => n,Set(YGG_X=${DB_EXISTS(ygg/${YGG_F}/${YGG_K})})\n\
     same => n,UserEvent(YggAstDb,req: ${YGG_R},status: ok,found: ${YGG_X},value: ${FILTER(-0-9a-zA-Z_,${DB_RESULT})})\n\
     same => n,Hangup()\n\
     same => n(put),GotoIf($[\"${YGG_K}\"=\"\"]?bad)\n\
     same => n,Set(DB(ygg/${YGG_F}/${YGG_K})=${YGG_V})\n\
     same => n,GotoIf($[\"${YGG_F:-3}\"!=\"/at\"]?putok)\n\
     same => n,Set(DEVICE_STATE(Custom:yggat-${YGG_F:0:-3}-${YGG_K})=NOT_INUSE)\n\
     same => n(putok),UserEvent(YggAstDb,req: ${YGG_R},status: ok)\n\
     same => n,Hangup()\n\
     same => n(del),GotoIf($[\"${YGG_K}\"=\"\"]?bad)\n\
     same => n,Set(YGG_X=${DB_EXISTS(ygg/${YGG_F}/${YGG_K})})\n\
     same => n,Set(YGG_D=${DB_DELETE(ygg/${YGG_F}/${YGG_K})})\n\
     same => n,GotoIf($[\"${YGG_F:-3}\"!=\"/at\"]?delok)\n\
     same => n,Set(DEVICE_STATE(Custom:yggat-${YGG_F:0:-3}-${YGG_K})=UNAVAILABLE)\n\
     same => n(delok),UserEvent(YggAstDb,req: ${YGG_R},status: ok,found: ${YGG_X})\n\
     same => n,Hangup()\n\
     same => n(delif),GotoIf($[\"${YGG_K}\"=\"\"]?bad)\n\
     same => n,Set(YGG_X=${DB_EXISTS(ygg/${YGG_F}/${YGG_K})})\n\
     same => n,GotoIf($[${YGG_X} = 0]?keep)\n\
     same => n,Set(YGG_E=${FILTER(-0-9a-zA-Z_,${DB_RESULT})})\n\
     same => n,GotoIf($[${LEN(${YGG_E})} != ${LEN(${DB_RESULT})}]?keep)\n\
     same => n,GotoIf($[\"${YGG_E}\"!=\"${YGG_V}\"]?keep)\n\
     same => n,Set(YGG_D=${DB_DELETE(ygg/${YGG_F}/${YGG_K})})\n\
     same => n,GotoIf($[\"${YGG_F:-3}\"!=\"/at\"]?delifok)\n\
     same => n,Set(DEVICE_STATE(Custom:yggat-${YGG_F:0:-3}-${YGG_K})=UNAVAILABLE)\n\
     same => n(delifok),UserEvent(YggAstDb,req: ${YGG_R},status: ok,found: 1)\n\
     same => n,Hangup()\n\
     same => n(keep),UserEvent(YggAstDb,req: ${YGG_R},status: ok,found: 0)\n\
     same => n,Hangup()\n\
     same => n(tree),Set(YGG_L=${DB_KEYS(ygg/${YGG_F})})\n\
     same => n,GotoIf($[${LEN(${YGG_L})} >= 4000]?toolong)\n\
     same => n,Set(YGG_I=1)\n\
     same => n(next),Set(YGG_C=${CUT(YGG_L,\\,,${YGG_I})})\n\
     same => n,GotoIf($[${LEN(${YGG_C})} = 0]?done)\n\
     same => n,GotoIf($[${YGG_I} > 1000]?toolong)\n\
     same => n,Set(YGG_K=${FILTER(-0-9a-zA-Z_,${YGG_C})})\n\
     same => n,GotoIf($[${LEN(${YGG_K})} != ${LEN(${YGG_C})}]?badkey)\n\
     same => n,UserEvent(YggAstDb,req: ${YGG_R},status: item,key: ${YGG_K},value: ${FILTER(-0-9a-zA-Z_,${DB(ygg/${YGG_F}/${YGG_K})})})\n\
     same => n,Set(YGG_I=$[${YGG_I} + 1])\n\
     same => n,Goto(next)\n\
     same => n(done),UserEvent(YggAstDb,req: ${YGG_R},status: ok,count: $[${YGG_I} - 1])\n\
     same => n,Hangup()\n\
     same => n(toolong),UserEvent(YggAstDb,req: ${YGG_R},status: error,reason: size)\n\
     same => n,Hangup()\n\
     same => n(badkey),UserEvent(YggAstDb,req: ${YGG_R},status: error,reason: key,key: ${YGG_K})\n\
     same => n,Hangup()\n"
        .to_string()
}

/// Giorni, da oggi nel fuso del tenant, per cui le regole degli orari che
/// `GotoIfTime` non sa valutare sono espanse in date concrete. La
/// configurazione si rigenera ogni notte: se `yggdrasil` resta fermo, gli
/// orari restano giusti fino alla fine dell'orizzonte. Oltre, un orario che
/// usa parti espanse, sue o degli orari che richiama ([`uses_expansion`]),
/// non corrisponde più del tutto: la chiamata passa alla regola successiva
/// o ad «altrimenti». Così «Ufficio tranne Festività» non torna aperto nei
/// giorni di festa quando l'esclusione espansa scade. Gli orari solo nativi
/// continuano a valere.
pub const SCHEDULE_HORIZON_DAYS: u32 = 400;

/// Nomi di `GotoIfTime` dei giorni della settimana (lunedì per primo) e dei
/// mesi.
const WEEKDAY_NAMES: [&str; 7] = ["mon", "tue", "wed", "thu", "fri", "sat", "sun"];
const MONTH_NAMES: [&str; 12] = [
    "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
];

/// Inizio della prima riga di `extensions.conf`, seguito dall'istante della
/// generazione: all'avvio dice se l'orizzonte degli orari è scaduto.
const GENERATED_PREFIX: &str = "; yggdrasil: generato il ";

fn schedule_context(slug: &str, name: &str) -> String {
    context_name(format!("tenant-{slug}-sch_{name}"))
}

/// Context `from-trunk-{slug}-{trunk}` del trunk.
fn trunk_context(slug: &str, trunk: &str) -> String {
    context_name(format!("from-trunk-{slug}-{trunk}"))
}

fn hhmm(minute: u16) -> String {
    format!("{:02}:{:02}", minute / 60, minute % 60)
}

fn ymd(date: Date) -> String {
    format!("{:04}{:02}{:02}", date.year(), date.month(), date.day())
}

/// Campo di `GotoIfTime`: `*` se vuoto, altrimenti i valori separati da `&`.
fn time_field(values: impl IntoIterator<Item = String>) -> String {
    let mut seen: Vec<String> = Vec::new();
    for value in values {
        if !seen.contains(&value) {
            seen.push(value);
        }
    }
    if seen.is_empty() {
        "*".to_string()
    } else {
        seen.join("&")
    }
}

/// Fasce valide di una regola in minuti, `(inizio, fine)` semiaperte; una
/// fine minore o uguale all'inizio passa la mezzanotte (00:00 vuol dire fino
/// a fine giornata). Le fasce non valide (solo in documenti modificati a
/// mano) non corrispondono mai, come nel valutatore.
fn rule_ranges(rule: &ScheduleRule) -> Vec<(u16, u16)> {
    rule.times
        .iter()
        .filter_map(|range| Some((parse_hhmm(&range.start)?, parse_hhmm(&range.end)?)))
        .filter(|(start, end)| start != end)
        .collect()
}

/// Esito di una regola senza il riferimento: sempre vera, oppure vera se
/// uno dei controlli salta (nessun controllo: mai vera). Ogni controllo è
/// un'applicazione a cui manca solo l'etichetta di destinazione e `)`.
enum RuleTests {
    Always,
    Any(Vec<String>),
}

/// Controlli con `GotoIfTime`, se la regola usa solo fasce, giorni della
/// settimana senza ordinale, giorni del mese positivi e mesi. Asterisk
/// comprende il minuto finale della fascia (verificato su 22.11), quindi la
/// fine si scrive un minuto prima. La parte dopo la mezzanotte appartiene al
/// giorno prima: con i soli giorni della settimana basta spostarli di uno;
/// con giorni del mese o mesi lo spostamento sbaglierebbe a fine mese e la
/// regola si espande in date.
fn native_tests(rule: &ScheduleRule, tz: &str) -> Option<RuleTests> {
    if !is_native(rule) {
        return None;
    }
    let ranges = rule_ranges(rule);
    let weekday = |shift: usize| {
        time_field(rule.weekdays.iter().map(|w| {
            let index = Weekday::from(w.day).to_monday_zero_offset() as usize;
            WEEKDAY_NAMES[(index + shift) % 7].to_string()
        }))
    };
    let monthdays = time_field(rule.monthdays.iter().map(i8::to_string));
    let months = time_field(
        rule.months
            .iter()
            .map(|&m| MONTH_NAMES[usize::from(m) - 1].to_string()),
    );
    let test = |times: String, weekdays: String| {
        format!("GotoIfTime({times},{weekdays},{monthdays},{months},{tz}?")
    };
    if rule.times.is_empty() {
        let calendar = weekday(0);
        if calendar == "*" && monthdays == "*" && months == "*" {
            return Some(RuleTests::Always);
        }
        return Some(RuleTests::Any(vec![test("*".to_string(), calendar)]));
    }
    let mut tests = Vec::new();
    for (start, end) in ranges {
        if start < end {
            tests.push(test(
                format!("{}-{}", hhmm(start), hhmm(end - 1)),
                weekday(0),
            ));
        } else {
            tests.push(test(format!("{}-23:59", hhmm(start)), weekday(0)));
            if end > 0 {
                tests.push(test(format!("00:00-{}", hhmm(end - 1)), weekday(1)));
            }
        }
    }
    Some(RuleTests::Any(tests))
}

/// `true` se `GotoIfTime` sa valutare la regola da solo (vedi
/// [`native_tests`]); altrimenti la regola si espande in date.
fn is_native(rule: &ScheduleRule) -> bool {
    let calendar = rule.weekdays.iter().all(|w| w.ordinal.is_none())
        && rule.monthdays.iter().all(|d| (1..=31).contains(d))
        && rule.months.iter().all(|m| (1..=12).contains(m))
        && rule.date_range.is_none()
        && rule.dates.is_empty()
        && rule.easter_offsets.is_empty();
    let overnight = rule_ranges(rule).iter().any(|(start, end)| end < start);
    calendar && !(overnight && (!rule.monthdays.is_empty() || !rule.months.is_empty()))
}

/// Regola scritta nel dialplan: quelle che richiamano un orario inesistente
/// o con un nome non valido non corrispondono mai e si saltano.
fn rule_written(rule: &ScheduleRule, all: &HashMap<String, Schedule>) -> bool {
    rule.schedule_ref
        .as_deref()
        .is_none_or(|name| validate_identifier(name).is_ok() && all.contains_key(name))
}

/// `true` se l'orario `name`, o uno degli orari che richiama, ha una regola
/// espansa in date: oltre l'orizzonte non corrisponde più.
fn uses_expansion(name: &str, all: &HashMap<String, Schedule>) -> bool {
    fn visit<'a>(
        name: &'a str,
        all: &'a HashMap<String, Schedule>,
        seen: &mut HashSet<&'a str>,
    ) -> bool {
        if !seen.insert(name) {
            return false;
        }
        let Some(schedule) = all.get(name) else {
            return false;
        };
        schedule
            .rules
            .iter()
            .filter(|rule| rule_written(rule, all))
            .any(|rule| {
                !is_native(rule)
                    || rule
                        .schedule_ref
                        .as_deref()
                        .is_some_and(|next| visit(next, all, seen))
            })
    }
    visit(name, all, &mut HashSet::new())
}

/// Intervalli di giorni consecutivi, dal primo all'ultimo compresi.
fn date_runs(dates: &[Date]) -> Vec<(Date, Date)> {
    let mut runs: Vec<(Date, Date)> = Vec::new();
    for &date in dates {
        match runs.last_mut() {
            Some((_, last)) if last.tomorrow().ok() == Some(date) => *last = date,
            _ => runs.push((date, date)),
        }
    }
    runs
}

/// Controlli sulle date concrete dell'orizzonte `[from, from + days)`: la
/// data e l'ora locali (`YGG_D` = `AAAAMMGG`, `YGG_HM` = `HHMM`) vengono
/// dallo stesso istante, letto all'inizio della subroutine. Il calendario
/// lo decide `schedule::day_matches`, la stessa funzione del valutatore.
fn expanded_tests(rule: &ScheduleRule, from: Date, days: u32) -> RuleTests {
    let horizon: Vec<Date> = (0..i64::from(days))
        .map_while(|offset| from.checked_add(Span::new().days(offset)).ok())
        .collect();
    let matching: HashSet<Date> = horizon
        .iter()
        .copied()
        .filter(|&date| day_matches(rule, date))
        .collect();
    let on = |dates: &[Date], time: &str| -> Vec<String> {
        date_runs(dates)
            .into_iter()
            .map(|(first, last)| {
                format!(
                    "GotoIf($[${{LOCAL(YGG_D)}} >= {} & ${{LOCAL(YGG_D)}} <= {}{time}]?",
                    ymd(first),
                    ymd(last)
                )
            })
            .collect()
    };
    let heads: Vec<Date> = horizon
        .iter()
        .copied()
        .filter(|date| matching.contains(date))
        .collect();
    if rule.times.is_empty() {
        return RuleTests::Any(on(&heads, ""));
    }
    // La coda dopo la mezzanotte cade nei giorni dopo quelli che
    // corrispondono, `from` compreso se corrisponde il giorno prima.
    let tails: Vec<Date> = horizon
        .iter()
        .copied()
        .filter(|date| date.yesterday().is_ok_and(|d| day_matches(rule, d)))
        .collect();
    let minutes = |minute: u16| format!("{:02}{:02}", minute / 60, minute % 60);
    let mut tests = Vec::new();
    for (start, end) in rule_ranges(rule) {
        if start < end {
            tests.extend(on(
                &heads,
                &format!(
                    " & ${{LOCAL(YGG_HM)}} >= {} & ${{LOCAL(YGG_HM)}} < {}",
                    minutes(start),
                    minutes(end)
                ),
            ));
        } else {
            tests.extend(on(
                &heads,
                &format!(" & ${{LOCAL(YGG_HM)}} >= {}", minutes(start)),
            ));
            if end > 0 {
                tests.extend(on(
                    &tails,
                    &format!(" & ${{LOCAL(YGG_HM)}} < {}", minutes(end)),
                ));
            }
        }
    }
    RuleTests::Any(tests)
}

/// Passi di una regola dell'orario: se corrisponde salta a `target`,
/// altrimenti prosegue. `None` se non corrisponde mai.
fn rule_steps(
    slug: &str,
    index: usize,
    tests: RuleTests,
    reference: Option<&str>,
    target: &str,
) -> Option<Vec<String>> {
    let tests = match tests {
        RuleTests::Any(tests) if tests.is_empty() => return None,
        tests => tests,
    };
    let Some(reference) = reference else {
        return Some(match tests {
            RuleTests::Always => vec![format!("Goto({target})")],
            RuleTests::Any(tests) => tests
                .into_iter()
                .map(|test| format!("{test}{target})"))
                .collect(),
        });
    };
    let check = [
        format!("Gosub({},s,1)", schedule_context(slug, reference)),
        format!("GotoIf($[${{YGG_SCH}}=1]?{target})"),
    ];
    Some(match tests {
        RuleTests::Always => check.to_vec(),
        RuleTests::Any(tests) => {
            let mut steps: Vec<String> = tests
                .into_iter()
                .map(|test| format!("{test}ok{index})"))
                .collect();
            steps.push(format!("Goto(next{index})"));
            steps.push(format!("(ok{index}){}", check[0]));
            steps.push(check[1].clone());
            steps.push(format!("(next{index})NoOp()"));
            steps
        }
    })
}

/// Subroutine `[tenant-{slug}-sch_{nome}]` dell'orario: imposta `YGG_SCH` a
/// `1` se l'orario corrisponde adesso nel fuso `tz`, a `0` altrimenti, e
/// fa `Return`. Prima le regole di inclusione (la prima che corrisponde
/// salta a `inc`), poi quelle di esclusione (la prima che corrisponde salta
/// a `no`). Quello che `GotoIfTime` sa valutare resta così com'è; il resto
/// è espanso in date concrete da `from` per `days` giorni, e oltre non
/// corrisponde più. Un riferimento a un altro orario diventa un `Gosub` al
/// suo context.
///
/// Stringa vuota, con un `warn`, per un orario con un nome non valido o da
/// cui si arriva a un ciclo (non corrisponde mai, e un `Gosub` circolare non
/// finirebbe). Una regola che cita un orario inesistente non corrisponde
/// mai e non viene scritta.
pub fn schedule_dialplan(
    slug: &str,
    schedule: &Schedule,
    all: &HashMap<String, Schedule>,
    tz: &str,
    from: Date,
    days: u32,
) -> String {
    let name = schedule.name.as_str();
    if validate_identifier(name).is_err() {
        tracing::warn!(
            "tenant {slug}: l'orario {} ha un nome non valido; saltato",
            name.escape_debug()
        );
        return String::new();
    }
    if reaches_cycle(name, all) {
        tracing::warn!(
            "tenant {slug}: l'orario {name} richiama un ciclo di orari, quindi non corrisponde mai; saltato"
        );
        return String::new();
    }
    let mut includes = Vec::new();
    let mut excludes = Vec::new();
    for (index, rule) in schedule.rules.iter().enumerate() {
        let reference = rule.schedule_ref.as_deref();
        if let Some(reference) = reference
            && !rule_written(rule, all)
        {
            tracing::warn!(
                "tenant {slug}: la regola {} dell'orario {name} richiama l'orario {}, inesistente o non valido; saltata",
                index + 1,
                reference.escape_debug()
            );
            continue;
        }
        let tests = native_tests(rule, tz).unwrap_or_else(|| expanded_tests(rule, from, days));
        let (target, list) = if rule.exclude {
            ("no", &mut excludes)
        } else {
            ("inc", &mut includes)
        };
        if let Some(steps) = rule_steps(slug, index + 1, tests, reference, target) {
            list.extend(steps);
        }
    }
    let expanded = uses_expansion(name, all);
    let mut steps = Vec::new();
    if expanded {
        // Ultimo giorno dell'orizzonte: dopo, l'orario non corrisponde più.
        let last = from
            .checked_add(Span::new().days(i64::from(days) - 1))
            .unwrap_or(from);
        steps.push("Set(LOCAL(YGG_T)=${EPOCH})".to_string());
        steps.push(format!(
            "Set(LOCAL(YGG_D)=${{STRFTIME(${{LOCAL(YGG_T)}},{tz},%Y%m%d)}})"
        ));
        steps.push(format!(
            "Set(LOCAL(YGG_HM)=${{STRFTIME(${{LOCAL(YGG_T)}},{tz},%H%M)}})"
        ));
        steps.push(format!("GotoIf($[${{LOCAL(YGG_D)}} > {}]?off)", ymd(last)));
    }
    let matched = !includes.is_empty();
    steps.extend(includes);
    steps.push("Set(YGG_SCH=0)".to_string());
    steps.push("Return()".to_string());
    if matched {
        steps.push("(inc)NoOp()".to_string());
        steps.extend(excludes);
        steps.push("Set(YGG_SCH=1)".to_string());
        steps.push("Return()".to_string());
        steps.push("(no)Set(YGG_SCH=0)".to_string());
        steps.push("Return()".to_string());
    }
    if expanded {
        steps.push("(off)Set(YGG_SCH=0)".to_string());
        steps.push("Return()".to_string());
    }
    let mut out = format!("[{}]\n", schedule_context(slug, name));
    exten_block_into(&mut out, "s", &steps);
    out.push('\n');
    out
}

/// Directory del database dei fusi che legge Asterisk.
const ZONEINFO_DIR: &str = "/usr/share/zoneinfo";

/// `true` se in `base` (di solito `/usr/share/zoneinfo`) manca il file del
/// fuso `tz`: Asterisk userebbe UTC senza dirlo (verificato su 22.11).
pub fn zoneinfo_missing(base: &Path, tz: &str) -> bool {
    !base.join(tz).is_file()
}

/// Testo che, nella prima riga di `extensions.conf`, precede la fine
/// dell'orizzonte.
const HORIZON_END: &str = ", orizzonte degli orari fino al ";

/// Fine dell'orizzonte degli orari, dalla prima riga di `extensions.conf`
/// (letta al più per 256 byte).
fn horizon_end(config_dir: &Path) -> Option<Timestamp> {
    use std::io::{BufRead, Read};
    let file = std::fs::File::open(config_dir.join("extensions.conf")).ok()?;
    let mut first = String::new();
    std::io::BufReader::new(file.take(256))
        .read_line(&mut first)
        .ok()?;
    let (_, end) = first
        .strip_prefix(GENERATED_PREFIX)?
        .split_once(HORIZON_END)?;
    end.split_whitespace().next()?.parse().ok()
}

/// Da chiamare all'avvio, prima di rigenerare: `true`, con un `warn`, se
/// `now` è oltre la fine dell'orizzonte scritta dall'ultima generazione in
/// `config_dir`. Nel frattempo gli orari con parti espanse in date non
/// corrispondevano più. Un file assente o senza la fine dell'orizzonte (di
/// una versione precedente) non dà avvisi.
pub fn warn_if_horizon_expired(config_dir: &Path, now: Timestamp) -> bool {
    let Some(end) = horizon_end(config_dir) else {
        return false;
    };
    let expired = now >= end;
    if expired {
        tracing::warn!(
            "l'orizzonte degli orari della configurazione di Asterisk è finito il {end}: fino a questa rigenerazione gli orari con date espanse non corrispondevano più"
        );
    }
    expired
}

/// Genera e scrive la configurazione di tutti i tenant attivi, con le date
/// degli orari espanse da oggi ([`generate_config_at`] con l'istante
/// corrente).
///
/// Un file uguale a quello su disco non si riscrive (in `extensions.conf`
/// la prima riga, con l'istante, non conta); uno che manca conta come
/// cambiato. `true` se almeno un file è cambiato: solo allora serve il
/// reload di Asterisk.
pub async fn generate_config(
    mongo: &MongoContext,
    config_dir: &Path,
    data_dir: &Path,
) -> Result<bool, TelephonyError> {
    generate_config_at(mongo, config_dir, data_dir, Timestamp::now()).await
}

/// Come [`generate_config`], con `now` come istante della generazione: da
/// lì partono, nel fuso di ogni tenant, le date espanse degli orari, e la
/// prima riga di `extensions.conf` lo registra per
/// [`warn_if_horizon_expired`].
pub async fn generate_config_at(
    mongo: &MongoContext,
    config_dir: &Path,
    data_dir: &Path,
    now: Timestamp,
) -> Result<bool, TelephonyError> {
    generate_config_with_ca_root(mongo, config_dir, data_dir, now, Path::new("/")).await
}

/// Come [`generate_config_at`], cercando l'archivio delle CA di sistema
/// ([`crate::sip_tls::CA_BUNDLES`]) sotto `ca_root` (`/` in produzione, una
/// cartella temporanea nei test).
///
/// SIP cifrato (Fase 3, pezzo 4): `[transport-tls]` solo con il TLS acceso,
/// una coppia attiva e i suoi due file in `<config_dir>/tls/`; altrimenti
/// `pjsip.conf` è quello di prima e la cifratura degrada (spec §9.4 e §12,
/// conteggi in [`last_tls_stats`]). Spegnere il TLS chiede comunque il
/// riavvio di Asterisk (la ricarica lascia aperta la 5061): non è compito
/// della generazione.
pub async fn generate_config_with_ca_root(
    mongo: &MongoContext,
    config_dir: &Path,
    data_dir: &Path,
    now: Timestamp,
    ca_root: &Path,
) -> Result<bool, TelephonyError> {
    use futures::{StreamExt, TryStreamExt};

    let _guard = GENERATE_LOCK.lock().await;
    // PIN delle caselle cambiati dal telefono dopo l'ultima generazione:
    // nel database prima di leggerlo (vedi `config_gen_voicemail.rs`). Lo
    // stato del TLS e l'elenco dei tenant non dipendono dall'importazione.
    let voicemail_path = config_dir.join(VOICEMAIL_CONF);
    let active_tenants =
        async { Ok::<_, TelephonyError>(yggdrasil_db::list_active_tenants(mongo).await?) };
    let (tls, _imported, active_tenants) = tokio::try_join!(
        TlsState::load(mongo, config_dir, ca_root),
        vm::import_from_file(mongo, &voicemail_path),
        active_tenants,
    )?;
    let slugs = active_tenants
        .iter()
        .map(|tenant| TenantSlug::parse(&tenant.slug))
        .collect::<Result<Vec<_>, _>>()?;
    // Pochi tenant alla volta, nell'ordine dell'elenco (`buffered`
    // restituisce i risultati nell'ordine delle richieste).
    let tenants: Vec<TenantData> = futures::stream::iter(slugs)
        .map(|slug| load_tenant(mongo, slug, tls.trunks))
        .buffered(TENANT_LOADS)
        .try_collect()
        .await?;
    let mut tls_stats = TlsGenerationStats {
        trunks_skipped: tenants.iter().map(|tenant| tenant.tls_trunks_skipped).sum(),
        ..TlsGenerationStats::default()
    };
    let mut recording_dirs = Vec::new();

    // Host di tutti i trunk della piattaforma. Due `identify` con lo
    // stesso `match` farebbero vincere sempre il primo trunk, anche di un
    // altro tenant: per un host ripetuto non se ne scrive nessuna.
    // Si contano i trunk di ogni modalità: anche un trunk con registrazione
    // sullo stesso host esclude la identify, altrimenti le INVITE del suo
    // provider senza `;line=` finirebbero al trunk per IP.
    let mut trunk_hosts: HashMap<String, usize> = HashMap::new();
    for tenant in &tenants {
        for trunk in &tenant.trunks {
            *trunk_hosts.entry(host_key(&trunk.host)).or_default() += 1;
        }
    }

    let mut pjsip = pjsip_header();
    if let Some(transport) = &tls.transport {
        pjsip.push_str(transport);
    }
    // ACL SIP globale: blocchi, reti bloccate e «solo fidate», con gli host
    // dei trunk sempre ammessi (Fase 2, pezzo 7).
    let (acl_input, _resolved) =
        sec::load_acl_input(mongo, &sec::trunk_hosts(&tenants), now).await?;
    let (acl, acl_stats) = sec::render_firewall_acl(&acl_input);
    LAST_ACL_BANS_DROPPED.store(acl_stats.bans_dropped, std::sync::atomic::Ordering::Relaxed);
    if acl_stats.bans_dropped > 0 {
        tracing::warn!(
            "ACL SIP: {} blocchi attivi oltre il limite di {}, restano solo nel database",
            acl_stats.bans_dropped,
            MAX_ACL_BANS
        );
    }
    pjsip.push_str(&acl);
    let mut dialplan = String::new();
    // Fine dell'orizzonte: la mezzanotte dopo l'ultimo giorno espanso, la
    // prima fra i tenant (senza tenant, in UTC).
    let horizon_after = |zone: TimeZone| {
        now.to_zoned(zone.clone())
            .date()
            .checked_add(Span::new().days(i64::from(SCHEDULE_HORIZON_DAYS)))
            .ok()
            .and_then(|date| date.to_zoned(zone).ok())
            .map(|end| end.timestamp())
    };
    let mut end = if tenants.is_empty() {
        horizon_after(TimeZone::UTC).unwrap_or(Timestamp::MAX)
    } else {
        Timestamp::MAX
    };
    // Gli operatori entrati con `*45` sopravvivono a riavvii e reload.
    let mut queues_conf = "[general]\npersistentmembers = yes\n\n".to_string();
    let mut moh_conf = String::new();

    for tenant in &tenants {
        let slug_str = tenant.slug.as_str();

        let extension_numbers: HashSet<&str> = tenant
            .extensions
            .iter()
            .map(|extension| extension.number.as_str())
            .collect();
        let queue_numbers: HashSet<&str> = tenant
            .queues
            .iter()
            .map(|queue| queue.number.as_str())
            .collect();

        // Orari: una subroutine ciascuno, con le date espanse da oggi nel
        // fuso del tenant.
        let zone = TimeZone::get(&tenant.timezone).unwrap_or(TimeZone::UTC);
        let from = now.to_zoned(zone.clone()).date();
        if let Some(tenant_end) = horizon_after(zone) {
            end = end.min(tenant_end);
        }
        if !tenant.schedules.is_empty()
            && zoneinfo_missing(Path::new(ZONEINFO_DIR), &tenant.timezone)
        {
            tracing::warn!(
                "tenant {slug_str}: manca {ZONEINFO_DIR}/{}: Asterisk valuterebbe gli orari in UTC (installare tzdata)",
                tenant.timezone
            );
        }
        let mut schedule_names: Vec<&String> = tenant.schedules.keys().collect();
        schedule_names.sort();
        let mut schedules: HashSet<&str> = HashSet::new();
        let mut schedule_contexts = String::new();
        for name in schedule_names {
            let text = schedule_dialplan(
                slug_str,
                &tenant.schedules[name],
                &tenant.schedules,
                &tenant.timezone,
                from,
                SCHEDULE_HORIZON_DAYS,
            );
            if !text.is_empty() {
                schedules.insert(name.as_str());
                schedule_contexts.push_str(&text);
            }
        }
        // Registrazioni (Fase 2, pezzo 6): regole, avviso e tasto.
        let sounds = apps::playable_sounds(slug_str, data_dir, &tenant.sounds);
        let recording = rec::TenantRecording::new(
            slug_str,
            data_dir,
            &sounds,
            tenant.recording_announce_sound.as_deref(),
            &tenant.extensions,
            &tenant.inbound_routes,
            &tenant.outbound_routes,
            &tenant.queues,
        );
        if let Some(dir) = recording.dir_to_create(data_dir) {
            recording_dirs.push((dir, slug_str.to_string()));
        }
        // Rotte in uscita in ordine di priorità (`list_outbound_routes` è
        // ordinata): un context per rotta valida.
        let outbound_targets = OutboundTargets {
            trunks: &tenant.trunks,
            schedules: &schedules,
            extensions: &tenant.extensions,
            classes: &tenant.classes,
            recording: &recording,
        };
        let mut tenant_contexts = String::new();
        let mut routes = RoutePlan {
            routes: Vec::new(),
            classes: HashMap::new(),
        };
        let mut route_contexts = String::new();
        for route in &tenant.outbound_routes {
            if let Some(context) = outbound_route_context(slug_str, route, &outbound_targets) {
                route_contexts.push_str(&context);
                routes.routes.push(route);
            }
        }

        // `[tenant-{slug}]`, per gli interni senza classe: il context
        // interno e tutte le rotte. `[tenant-{slug}-cos_{classe}]`: il
        // context interno e solo le rotte permesse, nello stesso ordine.
        let mut tenant_context =
            format!("[tenant-{slug_str}]\ninclude => tenant-{slug_str}-sys_internal\n");
        for route in &routes.routes {
            let _ = writeln!(
                tenant_context,
                "include => tenant-{slug_str}-out_{}",
                route.priority
            );
        }
        let mut class_contexts = String::new();
        for class in &tenant.classes {
            for name in &class.allowed_routes {
                if !routes.routes.iter().any(|route| &route.name == name) {
                    tracing::warn!(
                        "tenant {slug_str}: la classe di servizio {} cita la rotta in uscita {}, inesistente o saltata; ignorata",
                        class.name,
                        name.escape_debug()
                    );
                }
            }
            let allowed = class_routes(class, &routes.routes);
            let _ = writeln!(
                class_contexts,
                "[tenant-{slug_str}-cos_{name}]\ninclude => tenant-{slug_str}-sys_internal",
                name = class.name
            );
            for route in &allowed {
                let _ = writeln!(
                    class_contexts,
                    "include => tenant-{slug_str}-out_{}",
                    route.priority
                );
            }
            class_contexts.push('\n');
            routes.classes.insert(class.name.as_str(), allowed);
        }

        let internal_numbers = internal_numbers(&tenant.extensions, &tenant.queues);
        let plans: Vec<ExtensionPlan<'_>> = tenant
            .extensions
            .iter()
            .map(|extension| {
                plan_extension(slug_str, extension, &routes, &internal_numbers, tls.on())
            })
            .collect();
        // Degrado del SIP cifrato (spec §9.4): un `warn` per tenant, con i
        // soli conteggi (il numero dell'interno è anche l'account SIP).
        let closed = plans
            .iter()
            .filter(|plan| plan.security == EndpointSecurity::Closed)
            .count();
        let downgraded = plans
            .iter()
            .filter(|plan| {
                plan.extension.encryption == Encryption::Preferita
                    && plan.security == EndpointSecurity::Plain
            })
            .count();
        if closed + downgraded > 0 {
            tracing::warn!(
                "tenant {slug_str}: SIP cifrato non attivo sulla piattaforma: {closed} interni «obbligatoria» chiusi, {downgraded} interni «preferita» senza cifratura"
            );
        }
        tls_stats.required_closed += closed;
        tls_stats.preferred_downgraded += downgraded;
        let has_desks = plans.iter().any(|plan| plan.desk);
        // Caselle vocali attive e valide, e il ramo `DIALSTATUS` del `Dial`
        // di ogni interno che ne ha una.
        let boxes = vm::usable_boxes(slug_str, &tenant.boxes, &tenant.extensions);
        let voicemail_steps: HashMap<&str, Vec<String>> = plans
            .iter()
            .filter(|plan| boxes.contains_key(plan.extension.number.as_str()))
            .map(|plan| {
                (
                    plan.extension.number.as_str(),
                    vm::dial_status_steps(slug_str, plan.extension),
                )
            })
            .collect();
        let rooms = services::usable_rooms(slug_str, &tenant.rooms);
        let actuators = apps::usable_actuators(slug_str, &tenant.actuators);
        let dynamic_routes = apps::usable_dynamic_routes(slug_str, &tenant.dynamic_routes);
        // Interni il cui `Dial` aggiunge cellulare, postazione o altri
        // telefoni: le rotte in entrata passano dal loro `exten`.
        let follow_me: HashMap<&str, &crate::follow_me::FollowMe> = plans
            .iter()
            .filter(|plan| !plan.desk)
            .filter_map(|plan| {
                apps::follow_me_of(slug_str, plan.extension)
                    .map(|follow_me| (plan.extension.number.as_str(), follow_me))
            })
            .collect();
        // Filtri segretaria utilizzabili, per interno.
        let filters = services::usable_filters(slug_str, &tenant.filters, &tenant.extensions);
        // Interni con il non disturbare (spec §6 della presenza): non
        // postazioni, con un numero identificatore. Le postazioni (stesso
        // requisito sul numero) hanno solo la spia `*76{p}`.
        let dnd_numbers: HashSet<&str> = plans
            .iter()
            .filter(|plan| !plan.desk && validate_identifier(&plan.extension.number).is_ok())
            .map(|plan| plan.extension.number.as_str())
            .collect();
        // Applicazioni di chiamata (vedi `config_gen_apps.rs`).
        let multi_contact: HashSet<&str> = plans
            .iter()
            .filter(|plan| plan.max_contacts > 1)
            .map(|plan| plan.extension.number.as_str())
            .collect();
        // Interni la cui postazione occupata squilla con loro (Ruling 8).
        let desk_occupants: HashSet<&str> = plans
            .iter()
            .filter(|plan| has_desks && plan.can_occupy)
            .map(|plan| plan.extension.number.as_str())
            .collect();
        // Interni con il telefono nel browser: squilla insieme al telefono.
        let web_numbers: HashSet<&str> = plans
            .iter()
            .filter(|plan| plan.web)
            .map(|plan| plan.extension.number.as_str())
            .collect();
        let apps = apps::AppTargets::new(
            slug_str,
            tenant.language,
            &extension_numbers,
            &multi_contact,
            &desk_occupants,
            &web_numbers,
            &dnd_numbers,
            &queue_numbers,
            &tenant.queues,
            &tenant.ivrs,
            &tenant.ring_groups,
            sounds.clone(),
            tenant
                .classes
                .iter()
                .map(|class| class.name.as_str())
                .collect(),
            boxes,
            rooms,
            actuators,
            dynamic_routes,
            &recording,
        );
        let extended: HashSet<&str> = plans
            .iter()
            .filter(|plan| {
                let number = plan.extension.number.as_str();
                plan.mobile.is_some()
                    || plan.max_contacts > 1
                    || (has_desks && plan.can_occupy)
                    || follow_me.contains_key(number)
                    || filters.contains_key(number)
                    || dnd_numbers.contains(number)
                    || voicemail_steps
                        .get(number)
                        .is_some_and(|steps| !steps.is_empty())
                    || !recording.extension_steps(plan.extension).is_empty()
            })
            .map(|plan| plan.extension.number.as_str())
            .collect();

        // `[tenant-{slug}-sys_internal]`: interni, code e codici di servizio.
        let mut internal_context = format!("[tenant-{slug_str}-sys_internal]\n");
        let mut extension_contexts = String::new();
        for plan in &plans {
            pjsip.push_str(&pjsip_extension(
                slug_str,
                plan.extension,
                &plan.endpoint_context(slug_str),
                plan.max_contacts,
                apps.boxes.contains_key(plan.extension.number.as_str()),
                &recording.endpoint_vars(plan.extension),
                plan.security,
            ));
            if plan.web
                && let Some(device) = &plan.extension.webrtc
            {
                pjsip.push_str(&pjsip_web_device(
                    slug_str,
                    plan,
                    &device.password,
                    &recording.endpoint_vars(plan.extension),
                ));
            }
            let recording_steps = recording.extension_steps(plan.extension);
            let number = plan.extension.number.as_str();
            let dnd_exit = dnd_numbers
                .contains(number)
                .then(|| dnd::dnd_exit(&apps, plan.extension, follow_me.get(number).copied()));
            internal_context.push_str(&extension_exten(
                slug_str,
                plan,
                has_desks,
                follow_me
                    .get(plan.extension.number.as_str())
                    .map(|chain| chain.active_copy),
                filters
                    .get(plan.extension.number.as_str())
                    .map(|filter| filter.active_copy),
                dnd_exit.as_deref(),
                voicemail_steps
                    .get(plan.extension.number.as_str())
                    .map(Vec::as_slice)
                    .unwrap_or_default(),
                vm::dial_timeout(
                    plan.extension,
                    apps.boxes.contains_key(plan.extension.number.as_str()),
                ),
                &recording_steps,
                &recording.dial_options(&recording_steps),
            ));
            internal_context.push_str(&extension_hint(slug_str, plan, has_desks));
            for context in [
                occupant_context(slug_str, plan, has_desks, &recording),
                mobile_context(slug_str, plan),
                desk_context(slug_str, plan),
            ]
            .into_iter()
            .flatten()
            {
                extension_contexts.push_str(&context);
            }
        }

        tenant_contexts.push_str(&class_contexts);
        tenant_contexts.push_str(&route_contexts);

        apps.warn_loops();
        let mut app_contexts = String::new();
        for ivr in &tenant.ivrs {
            app_contexts.push_str(&apps.ivr_dialplan(ivr));
        }
        for group in &tenant.ring_groups {
            app_contexts.push_str(&apps.ring_group_dialplan(group));
        }
        // Una coda con il numero di un interno entra solo se una destinazione
        // la cita (vedi `final_contexts`).
        for queue in tenant
            .queues
            .iter()
            .filter(|queue| !extension_numbers.contains(queue.number.as_str()))
        {
            app_contexts.push_str(&apps.queue_dialplan(queue, &recording));
        }
        app_contexts.push_str(&apps.agent_context());
        for plan in &plans {
            if let Some(chain) = follow_me.get(plan.extension.number.as_str()) {
                app_contexts.push_str(&apps.follow_me_dialplan(
                    plan.extension,
                    chain,
                    apps::together_mobile(plan.mobile),
                ));
            }
        }
        // Una casella per context, con un exten per saluto.
        for mailbox in apps.boxes.values() {
            app_contexts.push_str(&vm::box_dialplan(slug_str, mailbox, apps.language));
        }
        let (code_extens, code_contexts) = apps.service_codes(&tenant.extensions, &follow_me);
        internal_context.push_str(&code_extens);
        app_contexts.push_str(&code_contexts);
        // Non disturbare: codici, spie e `sys_dnd`/`sys_dndset` (vedi
        // `config_gen_dnd.rs`).
        let mut dnd_list: Vec<&str> = dnd_numbers.iter().copied().collect();
        dnd_list.sort_unstable();
        let mut desk_list: Vec<&str> = plans
            .iter()
            .filter(|plan| plan.desk && validate_identifier(&plan.extension.number).is_ok())
            .map(|plan| plan.extension.number.as_str())
            .collect();
        desk_list.sort_unstable();
        let (dnd_extens, dnd_contexts) =
            dnd::dnd_dialplan(slug_str, apps.language, &dnd_list, &desk_list);
        internal_context.push_str(&dnd_extens);
        app_contexts.push_str(&dnd_contexts);

        let targets = InboundTargets {
            extension_numbers: &extension_numbers,
            extended: &extended,
            queue_numbers: &queue_numbers,
            schedules: &schedules,
            apps: &apps,
            recording: &recording,
            cnam: tenant.cnam,
        };

        for trunk in &tenant.trunks {
            let mut identify = false;
            if trunk.auth_mode == TrunkAuthMode::Ip {
                identify = trunk_hosts.get(&host_key(&trunk.host)) == Some(&1);
                if !identify {
                    tracing::warn!(
                        "tenant {slug_str}: l'host {} del trunk {} è usato anche da altri trunk; nessuna identify, le chiamate in entrata da quell'host non sono riconosciute",
                        trunk.host,
                        trunk.name
                    );
                }
            }
            pjsip.push_str(&pjsip_trunk(slug_str, trunk, identify));
            let (inbound, rules) =
                inbound_trunk_context(slug_str, trunk, &tenant.inbound_routes, &targets);
            tenant_contexts.push_str(&inbound);
            tenant_contexts.push_str(&rules);
        }
        if tenant.cnam {
            tenant_contexts.push_str(&cnam_context(slug_str));
        }
        tenant_contexts.push_str(&schedule_contexts);
        tenant_contexts.push_str(&app_contexts);

        for queue in &tenant.queues {
            let (queue_text, moh_text) = apps.queue_conf(queue);
            queues_conf.push_str(&queue_text);
            moh_conf.push_str(&moh_text);
            if extension_numbers.contains(queue.number.as_str()) {
                // La creazione rifiuta già questo caso; qui si coprono dati
                // preesistenti e due creazioni simultanee. Due `exten` per lo
                // stesso numero nello stesso context: Asterisk terrebbe il
                // primo in silenzio. Si scrive solo l'interno e lo si dice.
                tracing::warn!(
                    "tenant {slug_str}: il numero {} è sia un interno sia una coda; nel dialplan resta solo l'interno",
                    queue.number
                );
            } else {
                let _ = writeln!(
                    internal_context,
                    "exten => {number},1,Goto({context},s,1)",
                    number = queue.number,
                    context = apps::queue_context(slug_str, &queue.number)
                );
            }
        }

        // Numeri interni di IVR e ring group: la scrittura li vuole unici fra
        // interni, code, IVR e ring group; un numero già preso (dati
        // preesistenti) resta a chi lo aveva, con un `warn`.
        let mut taken: HashSet<&str> = extension_numbers
            .iter()
            .chain(queue_numbers.iter())
            .copied()
            .collect();
        let app_numbers = tenant
            .ivrs
            .iter()
            .filter_map(|ivr| {
                let goto = format!("Goto({},s,1)", apps::ivr_context(slug_str, &ivr.name));
                ivr.number
                    .as_deref()
                    .map(|number| (number, goto, &ivr.name))
            })
            .chain(tenant.ring_groups.iter().filter_map(|group| {
                let goto = format!(
                    "Goto({},s,1)",
                    apps::ring_group_context(slug_str, &group.name)
                );
                group
                    .number
                    .as_deref()
                    .map(|number| (number, goto, &group.name))
            }));
        for (number, goto, name) in app_numbers {
            if validate_identifier(number).is_err() || !taken.insert(number) {
                tracing::warn!(
                    "tenant {slug_str}: il numero {} di {name} è già usato o non valido; ignorato",
                    number.escape_debug()
                );
                continue;
            }
            let _ = writeln!(internal_context, "exten => {number},1,{goto}");
        }
        // Attuatori: il numero nel context interno e un context ciascuno. Un
        // numero già preso resta a chi lo aveva (il context resta: una
        // destinazione `actuator` ci arriva).
        let mut actuator_contexts = String::new();
        for actuator in apps.actuators.values().copied() {
            actuator_contexts.push_str(&apps.actuator_dialplan(actuator));
            if taken.insert(actuator.number.as_str()) {
                internal_context.push_str(&apps.actuator_exten(actuator));
            } else {
                tracing::warn!(
                    "tenant {slug_str}: il numero dell'attuatore {} è già usato; raggiungibile solo come destinazione",
                    actuator.number.escape_debug()
                );
            }
        }
        tenant_contexts.push_str(&actuator_contexts);
        // Instradamenti dinamici: un context ciascuno, senza numero interno
        // (si raggiungono solo come destinazione).
        for route in apps.dynamic_routes.values().copied() {
            tenant_contexts.push_str(&apps.dynamic_route_dialplan(route));
        }
        // Parcheggio, paging e filtro segretaria (vedi
        // `config_gen_services.rs`): i numeri si aggiungono a quelli presi.
        let services = services::services_dialplan(
            &apps,
            &tenant.extensions,
            &tenant
                .classes
                .iter()
                .map(|class| class.name.as_str())
                .collect(),
            &tenant.lots,
            &tenant.page_groups,
            &filters,
            &taken,
        );
        internal_context.push_str(&services.internal);
        tenant_contexts.push_str(&services.contexts);
        taken.extend(services.numbers.iter().map(String::as_str));
        // Un numero esterno che è anche interno (interni, code, IVR, ring
        // group, codici di servizio) tornerebbe dentro il tenant: rifiutato.
        taken.extend(internal_numbers.iter().copied());
        tenant_contexts.push_str(&apps.final_contexts(&routes, &taken, &tenant.trunks, &recording));

        // Accesso e uscita dalle postazioni, solo se il tenant ne ha.
        if has_desks {
            let _ = writeln!(
                internal_context,
                "exten => *11,1,Goto(tenant-{slug_str}-sys_hotdesk,login,1)\n\
                 exten => *12,1,Goto(tenant-{slug_str}-sys_hotdesk,logout,1)"
            );
            extension_contexts.push_str(&hotdesk_context(slug_str));
        }
        extension_contexts.push_str(&pin_context(slug_str, &plans));
        if plans
            .iter()
            .any(|plan| plan.security == EndpointSecurity::Required)
        {
            extension_contexts.push_str(&secure_guard_context(slug_str));
        }

        dialplan.push_str(&tenant_context);
        dialplan.push('\n');
        dialplan.push_str(&internal_context);
        dialplan.push('\n');
        // Ogni `Dial` del tenant passa dalla subroutine; anche senza interni
        // (spec §7.3).
        dialplan.push_str(&dial_subroutine_text(slug_str));
        dialplan.push_str(&dial_leg_text(slug_str));
        dialplan.push_str(&command_contexts(slug_str, &plans, &apps, &recording));
        dialplan.push_str(&tenant_contexts);
        dialplan.push_str(&extension_contexts);
        dialplan.push_str(&recording.dialplan());
    }

    if tenants.iter().any(|tenant| {
        tenant
            .trunks
            .iter()
            .any(|trunk| trunk.max_channels.is_some())
    }) {
        dialplan.push_str(&trunk_group_context());
    }
    dialplan.push_str(&astdb_context());
    dialplan.push_str(&apps::queue_control_context());
    dialplan.push_str(&apps::follow_me_control_context());
    dialplan.push_str(&dnd::dnd_control_context());

    *LAST_TLS_STATS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = tls_stats;

    let dialplan = format!(
        "{GENERATED_PREFIX}{now}{HORIZON_END}{end} ({SCHEDULE_HORIZON_DAYS} giorni)\n\n{dialplan}"
    );
    let files = vec![
        (config_dir.join("pjsip.conf"), pjsip, Some(0o600)),
        (config_dir.join(EXTENSIONS_CONF), dialplan, None),
        (config_dir.join("queues.conf"), queues_conf, Some(0o600)),
        (config_dir.join(TENANT_MOH_CONF), moh_conf, Some(0o600)),
    ];
    let voicemail = render_tenants(
        tenants
            .iter()
            .map(|tenant| (tenant, tenant.boxes.as_slice()))
            .collect(),
    );
    let (files_changed, staged) =
        write_files(recording_dirs, files, voicemail_path.clone(), voicemail).await?;
    let voicemail_changed = commit_voicemail_conf(mongo, &voicemail_path, &tenants, staged).await?;
    Ok(files_changed || voicemail_changed)
}

/// Tenant letti insieme da MongoDB durante la generazione: ognuno fa già
/// in parallelo le sue letture (vedi [`load_tenant`]).
const TENANT_LOADS: usize = 4;

/// Nome di `extensions.conf`: la sua prima riga (l'istante della
/// generazione) non conta nel confronto di [`unchanged`].
const EXTENSIONS_CONF: &str = "extensions.conf";

/// `true` se `path` contiene già `new`. In `extensions.conf` la prima riga,
/// con l'istante della generazione, non conta. Un file che manca o non si
/// legge è cambiato. Bloccante.
fn unchanged(path: &Path, new: &str) -> bool {
    let Ok(old) = std::fs::read_to_string(path) else {
        return false;
    };
    if path.file_name() == Some(std::ffi::OsStr::new(EXTENSIONS_CONF)) {
        match (old.split_once('\n'), new.split_once('\n')) {
            (Some((_, old)), Some((_, new))) => old == new,
            _ => old == new,
        }
    } else {
        old == new
    }
}

/// `true` se `path` ha già i permessi `mode` (sempre, senza `mode`).
/// Bloccante.
fn mode_matches(path: &Path, mode: Option<u32>) -> bool {
    use std::os::unix::fs::PermissionsExt;

    mode.is_none_or(|mode| {
        std::fs::metadata(path).is_ok_and(|metadata| metadata.permissions().mode() & 0o7777 == mode)
    })
}

/// Scrive `contents` in `path` con [`write_atomic`] solo se il file è
/// cambiato ([`unchanged`]) o ha altri permessi; `true` se l'ha scritto.
/// Bloccante.
fn write_if_changed(path: &Path, contents: &str, mode: Option<u32>) -> std::io::Result<bool> {
    if unchanged(path, contents) && mode_matches(path, mode) {
        return Ok(false);
    }
    write_atomic(path, contents, mode)?;
    Ok(true)
}

/// Fase di scrittura della generazione, tutta in un solo `spawn_blocking`:
/// le cartelle delle registrazioni (`dirs`, con il tenant), i file `files`
/// (percorso, testo, permessi) che sono cambiati e il temporaneo di
/// `voicemail.conf` se cambia. `true` se almeno un file è stato scritto.
///
/// Nessun rollback tra i file: se una scrittura fallisce, quelli già
/// sostituiti restano nuovi. Ogni singolo file è comunque sempre intero.
async fn write_files(
    dirs: Vec<(std::path::PathBuf, String)>,
    files: Vec<(std::path::PathBuf, String, Option<u32>)>,
    voicemail_path: std::path::PathBuf,
    voicemail: String,
) -> Result<(bool, StagedVoicemail), TelephonyError> {
    tokio::task::spawn_blocking(move || {
        for (dir, slug) in &dirs {
            rec::ensure_dir(dir, slug);
        }
        let mut changed = false;
        for (path, contents, mode) in &files {
            changed |= write_if_changed(path, contents, *mode)?;
        }
        let staged = stage_voicemail_conf(&voicemail_path, voicemail)?;
        Ok((changed, staged))
    })
    .await
    .map_err(std::io::Error::other)?
}

/// Testo di `voicemail.conf` per le caselle `boxes` di ogni tenant.
fn render_tenants(boxes: Vec<(&TenantData, &[VoicemailBox])>) -> String {
    let tenants: Vec<TenantVoicemail> = boxes
        .into_iter()
        .map(|(tenant, boxes)| {
            vm::tenant_voicemail(tenant.slug.as_str(), boxes, &tenant.extensions)
        })
        .collect();
    render_voicemail_conf(&tenants)
}

/// `voicemail.conf` della generazione: il testo e, se il file è cambiato,
/// il temporaneo già scritto e non ancora rinominato.
struct StagedVoicemail {
    tmp: Option<std::path::PathBuf>,
    contents: String,
}

/// Prima metà della scrittura di `voicemail.conf` (permessi `0640`): il
/// temporaneo con le caselle lette dalla generazione, solo se il file
/// cambia. Bloccante.
fn stage_voicemail_conf(path: &Path, contents: String) -> std::io::Result<StagedVoicemail> {
    let tmp = if unchanged(path, &contents) && mode_matches(path, Some(vm::VOICEMAIL_CONF_MODE)) {
        None
    } else {
        Some(write_temp(path, &contents, Some(vm::VOICEMAIL_CONF_MODE))?)
    };
    Ok(StagedVoicemail { tmp, contents })
}

/// Seconda metà della scrittura di `voicemail.conf`: subito prima della
/// rinomina rilegge il file in uso e importa i PIN cambiati dal telefono
/// dopo la lettura dei dati; se ce ne sono, rifà il testo con le caselle
/// rilette dal database (e il temporaneo, se il file cambia), così la
/// rinomina non ripristina il PIN vecchio. Poi la rinomina e l'hash dei PIN
/// scritti nel database dei tenant. `true` se il file è stato sostituito.
///
/// La rilettura usa MongoDB: la rinomina sta in un secondo
/// `spawn_blocking`, solo se c'è un file da sostituire.
async fn commit_voicemail_conf(
    mongo: &MongoContext,
    path: &Path,
    tenants: &[TenantData],
    staged: StagedVoicemail,
) -> Result<bool, TelephonyError> {
    let StagedVoicemail { tmp, mut contents } = staged;
    let reread = async {
        if vm::import_from_file(mongo, path).await? == 0 {
            return Ok(None);
        }
        let mut fresh = Vec::new();
        for tenant in tenants {
            fresh.push(list_boxes(&mongo.tenant(&tenant.slug)).await?);
        }
        Ok::<_, TelephonyError>(Some(fresh))
    };
    let rewrite = match reread.await {
        Ok(None) => false,
        Ok(Some(fresh)) => {
            contents = render_tenants(
                tenants
                    .iter()
                    .zip(&fresh)
                    .map(|(tenant, boxes)| (tenant, boxes.as_slice()))
                    .collect(),
            );
            true
        }
        Err(error) => {
            if let Some(tmp) = &tmp {
                let _ = tokio::fs::remove_file(tmp).await;
            }
            return Err(error);
        }
    };
    let changed = if rewrite || tmp.is_some() {
        let path = path.to_path_buf();
        let rewritten = rewrite.then(|| contents.clone());
        tokio::task::spawn_blocking(move || replace_voicemail_conf(&path, tmp, rewritten))
            .await
            .map_err(std::io::Error::other)??
    } else {
        false
    };
    vm::remember_written(mongo, &contents).await?;
    Ok(changed)
}

/// Rinomina il temporaneo `tmp` di `voicemail.conf` sul file in uso; con
/// `rewritten` (il testo rifatto dopo la rilettura) prima riscrive il
/// temporaneo, o lo toglie se il file in uso è già quel testo. `true` se il
/// file è stato sostituito. In caso di errore il temporaneo viene rimosso.
/// Bloccante.
fn replace_voicemail_conf(
    path: &Path,
    tmp: Option<std::path::PathBuf>,
    rewritten: Option<String>,
) -> std::io::Result<bool> {
    let tmp = match rewritten {
        None => tmp,
        Some(contents) => {
            if unchanged(path, &contents) && mode_matches(path, Some(vm::VOICEMAIL_CONF_MODE)) {
                if let Some(tmp) = &tmp {
                    let _ = std::fs::remove_file(tmp);
                }
                None
            } else {
                Some(write_temp(path, &contents, Some(vm::VOICEMAIL_CONF_MODE))?)
            }
        }
    };
    let Some(tmp) = tmp else {
        return Ok(false);
    };
    if let Err(error) = std::fs::rename(&tmp, path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(error);
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::{is_internal_number, pattern_matches};
    use std::collections::HashSet;

    /// Contratti dei comandi sulle chiamate: i valori della tabella del piano
    /// del pezzo 5 (Valori) e della spec §15.
    #[test]
    fn commands_contract_values() {
        use super::{
            C2C_RING_TIMEOUT_S, C2C_TO_VAR, MARKER_API_HOLD, MARKER_API_RESUME,
            MARKER_API_TRANSFER, MARKER_CLICK_TO_CALL, STEP_EVENT, c2c_ring_context, cmd_context,
            cmdas_context, cmdtr_context,
        };
        assert_eq!(c2c_ring_context("acme"), "tenant-acme-sys_c2cring");
        assert_eq!(cmd_context("acme", "101"), "tenant-acme-sys_cmd_101");
        assert_eq!(cmdtr_context("acme", "101"), "tenant-acme-sys_cmdtr_101");
        assert_eq!(cmdas_context("acme", "101"), "tenant-acme-sys_cmdas_101");
        assert_eq!(
            cmd_context("acme-100", "101"),
            "tenant-acme-100-sys_cmd_101"
        );
        assert_eq!(C2C_TO_VAR, "YGG_C2C_TO");
        assert_eq!(C2C_RING_TIMEOUT_S, 30);
        assert_eq!(STEP_EVENT, "YggStep");
        assert_eq!(
            [
                MARKER_CLICK_TO_CALL,
                MARKER_API_HOLD,
                MARKER_API_RESUME,
                MARKER_API_TRANSFER,
            ],
            ["click_to_call", "api_hold", "api_resume", "api_transfer"]
        );
    }

    /// Contratti del non disturbare: i valori della tabella del piano del
    /// pezzo 6 (Valori) e della spec §15.
    #[test]
    fn dnd_contract_values() {
        use super::{
            DND_CONTROL_CONTEXT, DND_DESK_EVENT, DND_EVENT, DND_OFF_CODE, DND_ON_CODE,
            DND_TOGGLE_CODE, MARKER_DND, dnd_context, dnd_device, dnd_key, dnd_queue_device,
            dnd_set_context,
        };
        assert_eq!(dnd_key("acme", "101"), "ygg/acme/dnd/101");
        assert_eq!(dnd_device("acme", "101"), "Custom:ygg-dnd-acme-101");
        assert_eq!(dnd_device("acme", "190"), "Custom:ygg-dnd-acme-190");
        assert_eq!(dnd_queue_device("acme", "101"), "Custom:ygg-dndq-acme-101");
        assert_eq!(dnd_context("acme"), "tenant-acme-sys_dnd");
        assert_eq!(dnd_set_context("acme"), "tenant-acme-sys_dndset");
        assert_eq!(dnd_context("acme-100"), "tenant-acme-100-sys_dnd");
        assert_eq!(DND_CONTROL_CONTEXT, "ygg-dnd");
        assert_eq!([DND_EVENT, DND_DESK_EVENT], ["YggDnd", "YggDndDesk"]);
        assert_eq!(
            [DND_TOGGLE_CODE, DND_ON_CODE, DND_OFF_CODE],
            ["*76", "*78", "*79"]
        );
        assert_eq!(MARKER_DND, "dnd");
    }

    /// Contratti delle chiamate in Stasis: i valori della tabella del piano
    /// (Valori) e della spec §15.
    #[test]
    fn calls_contract_values() {
        use super::{
            CALLS_APP, DIAL_CAUSE_VAR, DIAL_GUARD_S, LEG_INHERITED_VARS, SC_DIAL_VAR, SC_FROM_VAR,
            SC_HANDLED_VAR, SC_OPTIONS_VAR, SC_ORIGIN_VAR, SC_RESULT_VAR, SC_TIMEOUT_VAR,
            dial_leg_context, dial_subroutine,
        };
        assert_eq!(CALLS_APP, "yggdrasil-calls");
        assert_eq!(DIAL_GUARD_S, 3);
        assert_eq!(dial_subroutine("acme"), "tenant-acme-sys_dial");
        assert_eq!(dial_leg_context("acme"), "tenant-acme-sys_dleg");
        assert_eq!(dial_subroutine("acme-100"), "tenant-acme-100-sys_dial");
        assert_eq!(
            [
                SC_DIAL_VAR,
                SC_TIMEOUT_VAR,
                SC_OPTIONS_VAR,
                SC_ORIGIN_VAR,
                SC_HANDLED_VAR,
                SC_RESULT_VAR,
                SC_FROM_VAR,
                DIAL_CAUSE_VAR,
            ],
            [
                "YGG_SC_DIAL",
                "YGG_SC_TIMEOUT",
                "YGG_SC_OPTIONS",
                "YGG_SC_ORIGIN",
                "YGG_SC_HANDLED",
                "YGG_SC_RESULT",
                "YGG_SC_FROM",
                "YGG_DIALCAUSE",
            ]
        );
        assert_eq!(
            LEG_INHERITED_VARS,
            [
                "DYNAMIC_FEATURES",
                "TOUCH_MIXMONITOR",
                "TOUCH_MIXMONITOR_FORMAT",
                "TOUCH_MIXMONITOR_MESSAGE_START",
                "TOUCH_MIXMONITOR_MESSAGE_STOP",
                "TOUCH_MIXMONITOR_PREFIX",
                "YGG_FM_EXT",
                "YGG_FM_OUT",
                "YGG_REC",
                "YGG_REC_TRUNK",
                "YGG_XCLASS",
            ]
        );
    }

    /// La rilettura subito prima della rinomina: un PIN cambiato dal
    /// telefono dopo che la generazione ha letto i dati (e scritto il
    /// temporaneo) entra nel database e nel file rinominato.
    #[tokio::test]
    async fn reread_before_rename_keeps_a_phone_change() {
        use crate::extension::create_extension;
        use crate::voicemail::{Secret, VoicemailBox, get_box, set_box};
        use yggdrasil_db::{MigrationSet, MongoContext, TenantSlug, provision_tenant};

        const EMPTY: MigrationSet = MigrationSet {
            owner: "config-gen-unit-test",
            steps: &[],
        };
        let container = yggdrasil_testkit::mongo().await;
        let mongo = MongoContext::connect(container.uri()).await.unwrap();
        let slug = TenantSlug::parse("acme").unwrap();
        provision_tenant(&mongo, slug.clone(), "acme", &EMPTY, &[&EMPTY])
            .await
            .unwrap();
        let db = mongo.tenant(&slug);
        create_extension(&db, "100", "Mario", "acme").await.unwrap();
        let mut mailbox = VoicemailBox::new("100");
        mailbox.enabled = true;
        mailbox.pin = Secret::new("4711");
        set_box(&db, &mailbox).await.unwrap();

        let config = tempfile::tempdir().unwrap();
        let data = tempfile::tempdir().unwrap();
        super::generate_config(&mongo, config.path(), data.path())
            .await
            .unwrap();
        let path = config.path().join(super::VOICEMAIL_CONF);

        // Una generazione ha letto i dati (PIN 4711) e scritto il temporaneo.
        let tenants = vec![
            super::load_tenant(&mongo, slug.clone(), false)
                .await
                .unwrap(),
        ];
        let contents = super::render_tenants(
            tenants
                .iter()
                .map(|tenant| (tenant, tenant.boxes.as_slice()))
                .collect(),
        );
        let staged = super::stage_voicemail_conf(&path, contents).unwrap();
        assert!(staged.contents.contains("100 => 4711,"));
        // Intanto il telefono cambia il PIN nel file in uso.
        let live = std::fs::read_to_string(&path).unwrap();
        std::fs::write(&path, live.replace("100 => 4711,", "100 => 5678,")).unwrap();

        super::commit_voicemail_conf(&mongo, &path, &tenants, staged)
            .await
            .unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("100 => 5678,"), "{text}");
        assert!(!text.contains("4711"), "{text}");
        assert_eq!(
            get_box(&db, "100").await.unwrap().unwrap().pin.expose(),
            "5678"
        );
        assert!(!config.path().join(".voicemail.conf.tmp").exists());
    }

    #[test]
    fn a_recording_code_is_never_an_external_number() {
        let internal = HashSet::from(["100", "*21"]);
        for number in ["100", "*21", "*771", "*7712345"] {
            assert!(is_internal_number(&internal, number), "{number}");
        }
        for number in ["*77", "*7", "*77#", "0612345678", "+39061234"] {
            assert!(!is_internal_number(&internal, number), "{number}");
        }
    }

    #[test]
    fn a_filter_code_is_never_an_external_number() {
        let internal = super::internal_numbers(&[], &[]);
        for number in ["*47", "*481", "*48102", "*48102345"] {
            assert!(is_internal_number(&internal, number), "{number}");
        }
        for number in ["*48", "*4", "*48#", "*471"] {
            assert!(!is_internal_number(&internal, number), "{number}");
        }
    }

    #[test]
    fn pattern_matching_follows_asterisk() {
        assert!(pattern_matches("0612345678", "0612345678"));
        assert!(!pattern_matches("0612345678", "061234567"));
        assert!(pattern_matches("_0X.", "0331234567"));
        assert!(pattern_matches("_0X.", "00441234"));
        assert!(!pattern_matches("_0X.", "03"));
        assert!(!pattern_matches("_0X.", "3331234567"));
        assert!(!pattern_matches("_X.", "+39333"));
        assert!(pattern_matches("_3!", "3"));
        assert!(pattern_matches("_NXX", "200"));
        assert!(!pattern_matches("_NXX", "100"));
        assert!(!pattern_matches("_ZXX", "012"));
        assert!(pattern_matches("_[1-35]X", "52"));
        assert!(!pattern_matches("_[1-35]X", "42"));
        assert!(!pattern_matches("_[12", "1"));
    }
}
