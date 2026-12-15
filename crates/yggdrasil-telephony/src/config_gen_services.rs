//! Servizi di chiamata nel dialplan (Fase 2, pezzo 4): parcheggio, paging e
//! filtro segretaria. Modulo figlio di `config_gen` (file a sé per la
//! dimensione di `config_gen.rs`), con accesso ai suoi aiuti privati e a
//! quelli di `config_gen_apps.rs`. Vedi
//! `docs/superpowers/specs/2026-11-24-phase2-call-services-design.md`, §1-§5.
//!
//! Il dialplan fa solo il passaggio all'applicazione Stasis [`SERVICES_APP`];
//! la logica sta in `yggdrasil` (modulo `call_services` del server). Prima di
//! `Stasis()` ogni ingresso scrive [`SERVICE_FALLBACK_VAR`] (il ramo di
//! riserva del servizio) e, per parcheggio e paging, `TIMEOUT(absolute)`.
//! Se l'applicazione non è connessa (`STASISSTATUS=FAILED`) il dialplan
//! salta al ramo di riserva; se l'applicazione lascia il canale senza
//! `continue`, la chiamata si chiude.
//!
//! Argomenti di `Stasis(yggdrasil-services,…)`, sempre scritti qui e mai
//! presi da dati del chiamante:
//! - `park,{slug},{lotto},,{modo}` (slot vuoto): chiamata o trasferimento
//!   verso il numero del lotto; `{modo}` è `blind` per un trasferimento cieco
//!   e `direct` per una chiamata diretta, cioè la consultazione di un
//!   trasferimento assistito;
//! - `park,{slug},{lotto},{slot},blind`: trasferimento cieco verso uno slot;
//!
//! Prima di `Stasis(…,park,…)` il dialplan scrive [`PARKER_VAR`]: l'interno
//! di chi trasferisce alla cieca o di chi chiama, vuoto se non è un interno
//! del tenant. Il runtime lo conserva in `parked_by`.
//! - `retrieve,{slug},{lotto},{slot}`: un interno del tenant compone lo slot;
//! - `page,{slug},{gruppo}`: un interno autorizzato chiama il gruppo;
//! - `filter,{slug},{interno}`: chiamata diretta a un interno con il filtro
//!   segretaria attivo (vedi sotto);
//! - `conf,{slug},{sala}`: chiamata al numero di una sala di conferenza o
//!   destinazione `conference` (Fase 2, pezzo 5); `{sala}` è il numero della
//!   sala (`ConferenceRoom::number`, l'`_id`). Il tenant viene solo da qui.
//!
//! `{lotto}` è il nome del lotto (`ParkingLot::name`), `{gruppo}` il nome del
//! gruppo (`PageGroup::name`, l'`_id`).
//!
//! Trasferimento verso uno slot o chiamata dello slot: Asterisk scrive
//! `BLINDTRANSFER` (il nome del canale di chi trasferisce) sul canale
//! trasferito alla cieca prima che esegua il dialplan. Con `BLINDTRANSFER`
//! lo slot parcheggia su quello slot invece di riprendere. La variabile resta sul
//! canale: l'ingresso nel parcheggio la toglie, così l'uscita dal
//! parcheggio non parcheggia di nuovo; un canale trasferito alla cieca
//! altrove che arrivasse poi a uno slot parcheggerebbe, ma da IVR, code e
//! ring group gli slot non si raggiungono. Il trasferimento assistito verso uno slot è una chiamata
//! dello slot (ripresa) del telefono che trasferisce.
//!
//! Nomi generati (lo slug non contiene `_`, gli identificatori non
//! contengono `-`; i nomi lunghi passano da [`context_name`]):
//! - `tenant-{slug}-park_{lotto}` ([`park_context`]): exten `park` (numero
//!   del lotto), un exten per slot, [`PARK_FALLBACK_EXTEN`] (la destinazione
//!   di riserva del lotto), [`PARK_TIMEOUT_EXTEN`] (l'uscita al timeout) e
//!   [`PARK_RETURN_EXTEN`] (il ritorno a chi ha parcheggiato, letto da
//!   [`PARKER_VAR`]); tutti e tre azzerano `TIMEOUT(absolute)`;
//! - `tenant-{slug}-page_{gruppo}`: exten `s` del gruppo;
//!   `tenant-{slug}-pga_{gruppo}`: un exten per interno autorizzato;
//! - `tenant-{slug}-sys_svc`: `busy` (riserva di ripresa e paging) e `denied`;
//!   `tenant-{slug}-sys_svcint`: un exten per interno del tenant, chi può
//!   riprendere e a chi si può tornare; `tenant-{slug}-sys_svcring`: un exten
//!   per interno che ne fa squillare i telefoni (per il ritorno).
//!
//! Nessun context di questo modulo ha l'exten `T`: allo scadere di
//! `TIMEOUT(absolute)` Asterisk la eseguirebbe invece di chiudere (prova su
//! Asterisk reale del Task 1). Gli slot hanno un `hint`
//! `Custom:ygg-{slug}-park-{slot}` nel context interno, incluso dai context
//! degli endpoint degli interni: lo stato lo scrive `yggdrasil` via ARI.
//!
//! **Filtro segretaria** (§5). Vale per le chiamate dirette all'interno:
//! l'exten dell'interno nel context interno (dove arrivano anche le
//! destinazioni di tipo interno) comincia con [`filter_check`]; code, ring
//! group, follow-me e squilli dei servizi chiamano i telefoni senza passare
//! di lì, quindi senza filtro. Il filtro è attivo secondo la chiave AstDB
//! [`filter_key`] (`1` attivo, `0` spento; assente = la copia
//! `active_copy`, come il follow-me) ed è saltato se il canale ha già
//! [`filtered_var`]: ogni passo del context del filtro la scrive, così una
//! chiamata che ne esce (passata, inoltrata dalla segretaria, uscita verso
//! l'interno o verso una destinazione che lo fa squillare) non è filtrata due
//! volte per lo stesso interno, e nessun giro si crea fra due interni
//! filtrati. Le segretarie squillano sui loro telefoni, mai dal loro filtro.
//! Il segno è scritto già all'ingresso, prima di `Stasis`: una chiamata
//! filtrata che l'uscita manda a un IVR può comporre lì l'interno e
//! raggiungerlo senza un secondo filtro (scelta accettata: evita i giri).
//!
//! Context `tenant-{slug}-sf_{interno}` ([`filter_context`]):
//! - `s`: scrive [`FILTER_CALLER_VAR`] e [`FILTER_INTERNAL_VAR`] (chi
//!   chiama, già normalizzato, per `filter_decision` del runtime) ed entra
//!   in Stasis con `filter,{slug},{interno}`; ramo di riserva
//!   [`FILTER_FALLBACK_EXTEN`];
//! - [`FILTER_PASS_EXTEN`]: il flusso normale dell'interno, follow-me
//!   compreso, senza filtro;
//! - [`FILTER_SCREEN_EXTEN`]: squillano le segretarie (`ring_all` o
//!   `ordered`, per `ring_seconds` ciascuna, con un exten `m{n}` per
//!   segretaria), poi [`FILTER_EXIT_EXTEN`]; senza segretarie valide subito
//!   l'uscita;
//! - [`FILTER_EXIT_EXTEN`]: «nessuna risposta» (`ring_target` = il flusso
//!   normale dell'interno senza filtro, una destinazione, o il riaggancio);
//! - [`FILTER_FALLBACK_EXTEN`]: le stesse eccezioni di `filter_decision`,
//!   scritte dagli stessi dati: l'interno stesso e le segretarie
//!   (`tenant-{slug}-sfs_{interno}`), gli interni che passano solo se chi
//!   chiama è un interno (`…-sfi_{interno}`), i numeri o pattern che
//!   passano (`…-sfn_{interno}`, con i pattern come exten); poi `pass` o
//!   `screen`.
//!
//! Il runtime manda il canale a `pass`, `screen` o `exit` (priorità 1) con
//! `continue`.
//!
//! Codici del filtro, solo nel context interno (trunk, rotte in entrata e
//! IVR non li raggiungono):
//! - `*47`: dal telefono dell'interno filtrato inverte la sua chiave AstDB
//!   (context `tenant-{slug}-sys_sf`, un exten per interno filtrato); gli
//!   altri sentono il rifiuto;
//! - `*48{interno}` ([`super::FILTER_PASS_PATTERN`]): solo da un interno del
//!   tenant, che per un trasferimento cieco è chi trasferisce (l'endpoint
//!   letto da `BLINDTRANSFER`). Se è una segretaria del filtro di
//!   quell'interno va a `pass` (context `tenant-{slug}-sys_sf48`),
//!   altrimenti la chiamata va all'interno e segue il filtro normale; un
//!   numero che non è un interno sente il rifiuto.
//!
//! **Caselle vocali e sale** (Fase 2, pezzo 5), solo se il tenant ne ha:
//! - `*97`: dal telefono dell'interno la sua casella
//!   (`VoiceMailMain({interno}@tenant-{slug})`, con l'opzione `s` se la
//!   casella non chiede il PIN dal proprio telefono), dal context
//!   `tenant-{slug}-sys_vm97` con un exten per casella attiva; gli altri
//!   sentono il rifiuto;
//! - `*98`: `VoiceMailMain(@tenant-{slug})`, chiede numero e PIN;
//! - `tenant-{slug}-conf_{sala}` ([`conference_context`]): `s` scrive il
//!   marcatore `kind: conference,room: {sala}` ed entra in
//!   Stasis con `conf,{slug},{sala}` e il limite assoluto
//!   [`CONF_LIMIT_S`]. In una sala registrata, prima di `Stasis()`, spinge
//!   l'hangup handler [`CONF_RECORDING_EXTEN`]: alla chiusura scrive
//!   `kind: recording,origin: conference,subject: {sala}` se il runtime ha
//!   messo [`CONF_RECORDED_VAR`] all'ammissione (chi è respinto non ha il
//!   passo). [`CONF_FALLBACK_EXTEN`] (applicazione non connessa)
//!   suona un messaggio e chiude, senza `ConfBridge` di riserva, che
//!   aggirerebbe PIN e regole della sala. Il numero della sala sta nel
//!   context interno, che i trunk non raggiungono.
//! - Esposizione ai trunk: la generazione salta solo le rotte in entrata (e
//!   le loro regole) verso una sala non raggiungibile da trunk. Le uscite di
//!   IVR, ring group, code, follow-me e filtro raggiungibili da trunk verso
//!   una sala chiusa NON sono controllate qui né durante la chiamata: le
//!   impedisce solo il controllo in scrittura del Task 2
//!   (`conference::check_trunk_exposure`), e un documento modificato a mano
//!   le lascerebbe passare.
//!
//! Come gli altri codici, `*97` e `*98` stanno solo nel context interno.
//!
//! I numeri di lotti, slot e gruppi stanno nello spazio dei numeri interni,
//! solo nel context interno: trunk, rotte in entrata e IVR non li
//! raggiungono. Lotti e gruppi scritti a mano con riferimenti spariti o
//! numeri già presi sono saltati con un `warn`.

use super::apps::{
    AppTargets, DENIED_SOUND, FOLLOW_ME_OFF_SOUND, FOLLOW_ME_ON_SOUND, follow_me_on_test, in_range,
    logged_target,
};
use super::{
    CALLER_NUMBER, DIAL_HANGUP, FILTER_PASS_PATTERN, context_name, dial_step, exten_block_into,
};
use crate::astdb;
use crate::conference::ConferenceRoom;
use crate::extension::{Extension, is_numeric_number};
use crate::page_group::{PAGE_SECONDS_RANGE, PageGroup};
use crate::parking::{
    MAX_SLOT_NUMBER, PARK_TIMEOUT_RANGE, ParkTimeout, ParkingLot, SLOT_COUNT_RANGE,
};
use crate::route::{Destination, DestinationKind};
use crate::secretary_filter::{
    FILTER_RING_RANGE, FilterExit, FilterStrategy, SecretaryFilter, validate_filter,
};
use crate::validation::validate_identifier;
use std::collections::{BTreeMap, HashSet};
use std::fmt::Write;

/// Applicazione ARI dei servizi di chiamata.
pub const SERVICES_APP: &str = "yggdrasil-services";

/// Variabile di canale scritta dal dialplan prima di `Stasis()`: il ramo di
/// riserva del servizio, nella forma `context,exten,priorità` (come
/// l'argomento di `Goto`), per esempio `tenant-acme-park_auto,fallback,1`.
/// Il runtime la divide alle virgole e manda il canale lì con `continue`;
/// il dialplan stesso ci salta con `STASISSTATUS=FAILED`. Il context non
/// contiene virgole (nomi generati).
pub const SERVICE_FALLBACK_VAR: &str = "YGG_SERVICE_FALLBACK";

/// Secondi aggiunti al timeout del lotto per `TIMEOUT(absolute)` di una
/// chiamata parcheggiata: il limite lato Asterisk se `yggdrasil` non c'è.
pub const PARK_LIMIT_MARGIN_S: u32 = 300;

/// Secondi aggiunti alla durata massima del paging per `TIMEOUT(absolute)`.
pub const PAGE_LIMIT_MARGIN_S: u32 = 30;

/// Exten del context del lotto ([`park_context`]) con la destinazione di
/// riserva: lotto pieno, chi ha parcheggiato non risponde o non è un
/// interno, applicazione non connessa.
pub const PARK_FALLBACK_EXTEN: &str = "fallback";

/// Exten del context del lotto a cui il runtime manda con `continue`
/// (priorità 1) la chiamata parcheggiata allo scadere del timeout: la destinazione
/// `on_timeout` del lotto, oppure [`PARK_RETURN_EXTEN`] per
/// «torna a chi ha parcheggiato». Una destinazione sparita va a
/// [`PARK_FALLBACK_EXTEN`].
pub const PARK_TIMEOUT_EXTEN: &str = "timeout";

/// Exten del context del lotto che fa squillare per
/// [`PARK_RETURN_RING_S`] secondi chi ha parcheggiato, letto da
/// [`PARKER_VAR`]; senza risposta, o se il valore non è un interno del
/// tenant, la chiamata va a [`PARK_FALLBACK_EXTEN`].
pub const PARK_RETURN_EXTEN: &str = "return";

/// Variabile di canale che il runtime scrive sulla chiamata parcheggiata
/// prima di mandarla a [`PARK_TIMEOUT_EXTEN`] o [`PARK_RETURN_EXTEN`]: il
/// numero dell'interno che ha parcheggiato (vuoto se non è noto). Il
/// dialplan la passa da `FILTER` e la accetta solo se è un interno del
/// tenant.
pub const PARKER_VAR: &str = "YGG_PARKER";

/// Variabile di canale che il runtime scrive sulla chiamata parcheggiata per
/// il registro chiamate, nella forma `{passaggio}:{lotto}:{slot}` con
/// `{passaggio}` `parked` (la chiamata ha preso lo slot) o `timeout`
/// (scaduto il tempo, prima di mandarla a [`PARK_TIMEOUT_EXTEN`]). Il
/// collettore la legge dal suo `ChannelVarset`; il dialplan non la usa.
/// Lotto e slot sono identificatori e cifre: nessun numero di telefono.
pub const PARK_STEP_VAR: &str = "YGG_PARK_STEP";

/// Secondi di squillo del ritorno a chi ha parcheggiato.
pub const PARK_RETURN_RING_S: u32 = 30;

/// Timeout del lotto e durata del paging predefiniti, per valori fuori
/// intervallo (documenti scritti a mano).
const DEFAULT_PARK_TIMEOUT_S: u32 = 120;
const DEFAULT_PAGE_SECONDS: u32 = 120;

/// Limite assoluto (`TIMEOUT(absolute)`) di un canale in conferenza: 12 ore
/// (spec §4).
pub const CONF_LIMIT_S: u32 = 12 * 60 * 60;

/// Exten del context della sala ([`conference_context`]) con il ramo di
/// riserva: un messaggio, poi la chiusura.
pub const CONF_FALLBACK_EXTEN: &str = "fallback";

/// Exten del context di una sala registrata con l'hangup handler del passo
/// `recording` (Fase 2, pezzo 6): scrive il marcatore solo se il runtime ha
/// acceso [`CONF_RECORDED_VAR`], cioè se il canale è stato ammesso.
pub const CONF_RECORDING_EXTEN: &str = "rec";

/// Variabile di canale che il runtime delle sale mette a `1` quando ammette
/// il canale in una sala registrata.
pub const CONF_RECORDED_VAR: &str = "YGG_CONF_REC";

/// Secondi del tono di occupato prima della chiusura.
const BUSY_TONE_S: u32 = 10;

/// Exten del context del filtro ([`filter_context`]) a cui il runtime manda
/// con `continue` chi passa: il flusso normale dell'interno.
pub const FILTER_PASS_EXTEN: &str = "pass";

/// Exten del context del filtro che fa squillare le segretarie, poi
/// [`FILTER_EXIT_EXTEN`].
pub const FILTER_SCREEN_EXTEN: &str = "screen";

/// Exten del context del filtro con l'uscita «nessuna risposta».
pub const FILTER_EXIT_EXTEN: &str = "exit";

/// Exten del context del filtro con il ramo di riserva (applicazione non
/// connessa): le eccezioni del filtro scritte nel dialplan.
pub const FILTER_FALLBACK_EXTEN: &str = "fallback";

/// Variabile di canale scritta prima di `Stasis(…,filter,…)`: chi chiama,
/// normalizzato come lo confronta il filtro. L'interno (l'occupante di una
/// postazione, `YGG_CALLER`, o l'endpoint del canale senza `{slug}-`) se
/// chiama un interno del tenant, altrimenti `CALLERID(num)` ridotto a cifre
/// e `+`. Il runtime la passa a `filter_decision`.
pub const FILTER_CALLER_VAR: &str = "YGG_SF_CALLER";

/// Variabile di canale scritta con [`FILTER_CALLER_VAR`]: `1` se chi chiama
/// è un interno del tenant, `0` altrimenti (`caller_is_internal`).
pub const FILTER_INTERNAL_VAR: &str = "YGG_SF_INTERNAL";

/// Chiave AstDB dello stato «attivo» del filtro dell'interno `extension`.
pub fn filter_key(slug: &str, extension: &str) -> String {
    astdb::key(&astdb::family_secretary(slug), extension)
}

/// Context del filtro dell'interno `extension`, con [`FILTER_PASS_EXTEN`],
/// [`FILTER_SCREEN_EXTEN`] e [`FILTER_EXIT_EXTEN`] per il runtime.
pub fn filter_context(slug: &str, extension: &str) -> String {
    context_name(format!("tenant-{slug}-sf_{extension}"))
}

/// Variabile di canale `1` quando la chiamata è già passata dal filtro
/// dell'interno `extension`: il filtro non si ripete.
pub fn filtered_var(extension: &str) -> String {
    format!("YGG_FILTERED_{extension}")
}

fn filter_secretaries_context(slug: &str, extension: &str) -> String {
    context_name(format!("tenant-{slug}-sfs_{extension}"))
}

fn filter_extensions_context(slug: &str, extension: &str) -> String {
    context_name(format!("tenant-{slug}-sfi_{extension}"))
}

fn filter_numbers_context(slug: &str, extension: &str) -> String {
    context_name(format!("tenant-{slug}-sfn_{extension}"))
}

/// Context di `*47`: un exten per interno filtrato.
fn filter_toggle_context(slug: &str) -> String {
    format!("tenant-{slug}-sys_sf")
}

/// Context di `*48`: un exten per interno filtrato.
fn filter_bypass_context(slug: &str) -> String {
    format!("tenant-{slug}-sys_sf48")
}

/// Passo all'inizio dell'exten di un interno filtrato: con il filtro
/// attivo (chiave [`filter_key`], o la copia `active_copy` se manca) e senza
/// [`filtered_var`], la chiamata entra nel context del filtro.
pub(super) fn filter_check(slug: &str, extension: &str, active_copy: bool) -> String {
    format!(
        "GotoIf($[({}) & \"${{{}}}\"=\"\"]?{},s,1)",
        follow_me_on_test(&filter_key(slug, extension), active_copy),
        filtered_var(extension),
        filter_context(slug, extension)
    )
}

/// I filtri che la generazione usa, per interno: formati validi
/// (`validate_filter`) e un interno del tenant che non è una postazione.
/// Gli altri sono ignorati con un `warn` e l'interno squilla senza filtro.
pub(super) fn usable_filters<'f>(
    slug: &str,
    filters: &'f [SecretaryFilter],
    extensions: &[Extension],
) -> BTreeMap<&'f str, &'f SecretaryFilter> {
    let mut usable = BTreeMap::new();
    for filter in filters {
        let number = filter.extension.as_str();
        // Senza il testo dell'errore: può contenere un numero esterno.
        let problem = if validate_filter(filter).is_err() {
            Some("non è valido".to_string())
        } else if !extensions
            .iter()
            .any(|extension| extension.number == number && !extension.hot_desk)
        {
            Some("è di un interno inesistente o di una postazione".to_string())
        } else if number.starts_with('_') {
            // Nei context dei codici il suo exten sarebbe un pattern.
            Some("è di un interno che comincia con '_'".to_string())
        } else if usable.contains_key(number) {
            Some("è ripetuto".to_string())
        } else {
            None
        };
        if let Some(problem) = problem {
            tracing::warn!(
                "tenant {slug}: il filtro segretaria dell'interno {} {problem}; ignorato",
                number.escape_debug()
            );
            continue;
        }
        usable.insert(number, filter);
    }
    usable
}

/// Context del lotto `lot` (il nome) del tenant `slug`: è anche il context di
/// [`SERVICE_FALLBACK_VAR`] per il parcheggio.
pub fn park_context(slug: &str, lot: &str) -> String {
    context_name(format!("tenant-{slug}-park_{lot}"))
}

fn page_context(slug: &str, group: &str) -> String {
    context_name(format!("tenant-{slug}-page_{group}"))
}

fn page_callers_context(slug: &str, group: &str) -> String {
    context_name(format!("tenant-{slug}-pga_{group}"))
}

fn services_context(slug: &str) -> String {
    format!("tenant-{slug}-sys_svc")
}

fn internal_callers_context(slug: &str) -> String {
    format!("tenant-{slug}-sys_svcint")
}

/// Context con un exten per interno che ne fa squillare i telefoni e la
/// postazione occupata, senza cellulare né follow-me: il ritorno da
/// parcheggio lo chiama con un canale `Local`.
fn ring_context(slug: &str) -> String {
    format!("tenant-{slug}-sys_svcring")
}

/// Context della sala `room` (il numero) del tenant `slug`.
pub fn conference_context(slug: &str, room: &str) -> String {
    context_name(format!("tenant-{slug}-conf_{room}"))
}

/// Context di `*97`: un exten per casella attiva.
fn own_box_context(slug: &str) -> String {
    format!("tenant-{slug}-sys_vm97")
}

/// Le sale che la generazione usa, per numero: numero di sole cifre. Le
/// altre (documenti scritti a mano) sono ignorate con un `warn`.
pub(super) fn usable_rooms<'r>(
    slug: &str,
    rooms: &'r [ConferenceRoom],
) -> BTreeMap<&'r str, &'r ConferenceRoom> {
    let mut usable = BTreeMap::new();
    for room in rooms {
        let number = room.number.as_str();
        if !is_numeric_number(number) || validate_identifier(number).is_err() {
            tracing::warn!(
                "tenant {slug}: la sala di conferenza {} ha un numero non valido; ignorata",
                number.escape_debug()
            );
            continue;
        }
        usable.insert(number, room);
    }
    usable
}

/// Device `Custom:` dello slot, per i tasti BLF.
pub fn slot_device(slug: &str, slot: u32) -> String {
    format!("Custom:ygg-{slug}-park-{slot}")
}

/// Dialplan dei servizi di un tenant: gli `exten` del context interno, i
/// context dei servizi e i numeri presi (da aggiungere ai numeri interni).
pub(super) struct Services {
    pub internal: String,
    pub contexts: String,
    pub numbers: Vec<String>,
}

/// Passi che mettono in `YGG_AGENT` chi chiama: l'occupante se chiama da
/// una postazione occupata (`YGG_CALLER`), altrimenti l'endpoint del canale
/// senza `{slug}-`, vuoto se l'endpoint è di un altro tenant. Va poi
/// confrontato con un elenco di interni: un trunk non ne ha l'exten.
fn caller_identity(slug: &str) -> Vec<String> {
    let prefix = format!("{slug}-");
    let len = prefix.len();
    vec![
        "Set(YGG_EP=${CHANNEL(endpoint)})".to_string(),
        format!("Set(YGG_AGENT=${{IF($[\"${{YGG_EP:0:{len}}}\"=\"{prefix}\"]?${{YGG_EP:{len}}}:)}})"),
        "Set(YGG_AGENT=${FILTER(0-9a-zA-Z_,${IF($[\"${YGG_CALLER}\"!=\"\"]?${YGG_CALLER}:${YGG_AGENT})})})".to_string(),
    ]
}

/// Passi che controllano chi chiama: l'interno ([`caller_identity`]) deve
/// avere un exten in `allowed`. Poi salta a `label`; altrimenti al rifiuto.
/// Un endpoint di un trunk o di un altro tenant non diventa mai un interno.
fn caller_check(slug: &str, allowed: &str, label: &str) -> Vec<String> {
    let mut steps = caller_identity(slug);
    steps.extend([
        format!("GotoIf($[${{DIALPLAN_EXISTS({allowed},${{YGG_AGENT}},1)}}]?{label})"),
        format!("Goto({},denied,1)", services_context(slug)),
    ]);
    steps
}

/// Variabile di canale con il modo d'ingresso nel numero del lotto: `blind`
/// (trasferimento cieco, `BLINDTRANSFER` presente) o `direct` (chiamata
/// diretta, cioè la consultazione di un trasferimento assistito). È il quinto
/// argomento di `Stasis(…,park,…)`; il valore viene solo dai due testi fissi.
const PARK_MODE_VAR: &str = "YGG_PARK_MODE";

/// Passi prima dell'ingresso nel parcheggio: [`PARKER_VAR`] diventa chi
/// parcheggia, cioè chi trasferisce alla cieca (l'endpoint letto da
/// `BLINDTRANSFER`, `PJSIP/{slug}-{interno}-{id}`) oppure chi chiama
/// ([`caller_identity`]), solo se è un interno del tenant (un exten in
/// `internal_callers`), altrimenti vuoto. Poi `BLINDTRANSFER` si toglie: resta
/// sul canale, e un'uscita dal parcheggio che arrivasse a uno slot non deve
/// parcheggiare di nuovo.
fn parker_steps(slug: &str, internal_callers: &str) -> Vec<String> {
    let prefix = format!("{slug}-");
    let len = prefix.len();
    let mut steps = vec![
        "GotoIf($[\"${BLINDTRANSFER}\"=\"\"]?pown)".to_string(),
        "Set(YGG_EP=${CUT(BLINDTRANSFER,/,2)})".to_string(),
        format!(
            "Set(YGG_AGENT=${{IF($[\"${{YGG_EP:0:{len}}}\"=\"{prefix}\"]?${{YGG_EP:{len}}}:)}})"
        ),
        "Set(YGG_AGENT=${FILTER(0-9a-zA-Z_,${CUT(YGG_AGENT,-,1)})})".to_string(),
        "Goto(pcheck)".to_string(),
    ];
    let mut own = caller_identity(slug);
    own[0] = format!("(pown){}", own[0]);
    steps.extend(own);
    steps.extend([
        format!("(pcheck)Set({PARKER_VAR}=)"),
        format!("GotoIf($[! ${{DIALPLAN_EXISTS({internal_callers},${{YGG_AGENT}},1)}}]?pdone)"),
        format!("Set({PARKER_VAR}=${{YGG_AGENT}})"),
        "(pdone)Set(BLINDTRANSFER=)".to_string(),
    ]);
    steps
}

/// Passi d'ingresso nell'applicazione: ramo di riserva, lingua, limite
/// assoluto (se c'è), `Stasis` e il salto alla riserva se l'applicazione
/// non è connessa. `first` è il prefisso del primo passo (un'etichetta).
fn stasis_steps(
    first: &str,
    language: &str,
    fallback: &str,
    limit: Option<u32>,
    args: &str,
) -> Vec<String> {
    let mut steps = vec![
        format!("{first}Set({SERVICE_FALLBACK_VAR}={fallback})"),
        format!("Set(CHANNEL(language)={language})"),
    ];
    if let Some(limit) = limit {
        steps.push(format!("Set(TIMEOUT(absolute)={limit})"));
    }
    steps.extend([
        format!("Stasis({SERVICES_APP},{args})"),
        format!("GotoIf($[\"${{STASISSTATUS}}\"=\"FAILED\"]?${{{SERVICE_FALLBACK_VAR}}})"),
        DIAL_HANGUP.to_string(),
    ]);
    steps
}

/// Perché un lotto non entra nel dialplan, se non ci entra.
fn lot_problem(
    lot: &ParkingLot,
    apps: &AppTargets<'_>,
    taken: &HashSet<&str>,
    used: &HashSet<String>,
) -> Option<&'static str> {
    if validate_identifier(&lot.name).is_err() || validate_identifier(&lot.number).is_err() {
        return Some("nome o numero non validi");
    }
    let last = u64::from(lot.first_slot) + u64::from(lot.slot_count);
    if !SLOT_COUNT_RANGE.contains(&lot.slot_count)
        || lot.first_slot < 1
        || last - 1 > u64::from(MAX_SLOT_NUMBER)
    {
        return Some("slot fuori dai limiti");
    }
    if !apps.exists(&lot.fallback) {
        return Some("destinazione di riserva inesistente o non valida");
    }
    let slots: Vec<String> = lot.slots().map(|slot| slot.to_string()).collect();
    if slots.contains(&lot.number) {
        return Some("il numero del lotto cade fra i suoi slot");
    }
    if std::iter::once(&lot.number)
        .chain(&slots)
        .any(|number| taken.contains(number.as_str()) || used.contains(number))
    {
        return Some("numero o slot già usati");
    }
    None
}

/// Dialplan di parcheggio, paging e filtro segretaria del tenant (vedi il
/// commento del modulo). `taken`: numeri del context interno già presi
/// (interni, code, IVR, ring group); `classes`: classi di servizio valide;
/// `filters`: i filtri di [`usable_filters`]. Va chiamata prima di
/// [`AppTargets::final_contexts`].
pub(super) fn services_dialplan(
    apps: &AppTargets<'_>,
    extensions: &[Extension],
    classes: &HashSet<&str>,
    lots: &[ParkingLot],
    groups: &[PageGroup],
    filters: &BTreeMap<&str, &SecretaryFilter>,
    taken: &HashSet<&str>,
) -> Services {
    let slug = apps.slug;
    let language = apps.language;
    let mut out = Services {
        internal: String::new(),
        contexts: String::new(),
        numbers: Vec::new(),
    };
    let mut used: HashSet<String> = HashSet::new();
    let callers: Vec<&Extension> = extensions
        .iter()
        .filter(|extension| validate_identifier(&extension.number).is_ok())
        .collect();
    let services = services_context(slug);
    let busy = format!("{services},busy,1");
    let internal_callers = internal_callers_context(slug);

    for lot in lots {
        if let Some(problem) = lot_problem(lot, apps, taken, &used) {
            tracing::warn!(
                "tenant {slug}: il lotto di parcheggio {}: {problem}; saltato",
                lot.name.escape_debug()
            );
            continue;
        }
        let name = lot.name.as_str();
        let owner = format!("il lotto di parcheggio {name}");
        let timeout = in_range(
            slug,
            &owner,
            "il timeout di secondi",
            lot.timeout_s,
            &PARK_TIMEOUT_RANGE,
            DEFAULT_PARK_TIMEOUT_S,
        );
        let limit = Some(timeout + PARK_LIMIT_MARGIN_S);
        let context = park_context(slug, name);
        let fallback = format!("{context},{PARK_FALLBACK_EXTEN},1");
        let mut text = format!("[{context}]\n");
        // Il modo (`blind` o `direct`) va letto prima di togliere
        // `BLINDTRANSFER` (vedi [`parker_steps`]).
        let mut steps = vec![format!(
            "Set({PARK_MODE_VAR}=${{IF($[\"${{BLINDTRANSFER}}\"=\"\"]?direct:blind)}})"
        )];
        steps.extend(parker_steps(slug, &internal_callers));
        steps.extend(stasis_steps(
            "",
            language,
            &fallback,
            limit,
            &format!("park,{slug},{name},,${{{PARK_MODE_VAR}}}"),
        ));
        exten_block_into(&mut text, "park", &steps);
        let _ = writeln!(
            out.internal,
            "exten => {number},1,Goto({context},park,1)",
            number = lot.number
        );
        out.numbers.push(lot.number.clone());
        used.insert(lot.number.clone());
        for slot in lot.slots() {
            let mut steps = vec!["GotoIf($[\"${BLINDTRANSFER}\"=\"\"]?retrieve)".to_string()];
            steps.extend(parker_steps(slug, &internal_callers));
            steps.extend(stasis_steps(
                "",
                language,
                &fallback,
                limit,
                &format!("park,{slug},{name},{slot},blind"),
            ));
            let mut check = caller_check(slug, &internal_callers, "take");
            check[0] = format!("(retrieve){}", check[0]);
            steps.extend(check);
            steps.extend(stasis_steps(
                "(take)",
                language,
                &busy,
                None,
                &format!("retrieve,{slug},{name},{slot}"),
            ));
            exten_block_into(&mut text, &slot.to_string(), &steps);
            let _ = writeln!(
                out.internal,
                "exten => {slot},1,Goto({context},{slot},1)\n\
                 exten => {slot},hint,{}",
                slot_device(slug, slot)
            );
            out.numbers.push(slot.to_string());
            used.insert(slot.to_string());
        }
        // La riserva toglie il limite assoluto: chiuderebbe la chiamata
        // alla destinazione di riserva.
        let mut steps = vec!["Set(TIMEOUT(absolute)=0)".to_string()];
        steps.extend(apps.steps(&owner, &lot.fallback, None));
        exten_block_into(&mut text, PARK_FALLBACK_EXTEN, &steps);
        // Uscita al timeout, senza limite assoluto.
        let mut steps = vec!["Set(TIMEOUT(absolute)=0)".to_string()];
        match &lot.on_timeout {
            ParkTimeout::ReturnToParker => {
                steps.push(format!("Goto({context},{PARK_RETURN_EXTEN},1)"));
            }
            ParkTimeout::Destination(destination) if apps.exists(destination) => {
                steps.extend(apps.steps(&owner, destination, None));
            }
            ParkTimeout::Destination(destination) => {
                tracing::warn!(
                    "tenant {slug}: {owner}, uscita al timeout: {} {} inesistente o non valido; destinazione di riserva",
                    destination.kind.as_storage_str(),
                    logged_target(destination)
                );
                steps.push(format!("Goto({fallback})"));
            }
        }
        exten_block_into(&mut text, PARK_TIMEOUT_EXTEN, &steps);
        // Ritorno a chi ha parcheggiato: solo un interno del tenant.
        let steps = [
            "Set(TIMEOUT(absolute)=0)".to_string(),
            format!("Set({PARKER_VAR}=${{FILTER(0-9a-zA-Z_,${{{PARKER_VAR}}})}})"),
            format!(
                "GotoIf($[! ${{DIALPLAN_EXISTS({internal_callers},${{{PARKER_VAR}}},1)}}]?{fallback})"
            ),
            dial_step(
                slug,
                &format!("Local/${{{PARKER_VAR}}}@{}", ring_context(slug)),
                &PARK_RETURN_RING_S.to_string(),
                "",
            ),
            format!("Goto({fallback})"),
        ];
        exten_block_into(&mut text, PARK_RETURN_EXTEN, &steps);
        text.push('\n');
        out.contexts.push_str(&text);
    }

    for group in groups {
        let name = group.name.as_str();
        let number = group.number.as_str();
        let problem = if validate_identifier(name).is_err() || validate_identifier(number).is_err()
        {
            Some("nome o numero non validi")
        } else if taken.contains(number) || used.contains(number) {
            Some("numero già usato")
        } else {
            None
        };
        if let Some(problem) = problem {
            tracing::warn!(
                "tenant {slug}: il gruppo di paging {}: {problem}; saltato",
                name.escape_debug()
            );
            continue;
        }
        let owner = format!("il gruppo di paging {name}");
        for member in &group.members {
            if !callers.iter().any(|extension| &extension.number == member) {
                tracing::warn!(
                    "tenant {slug}: {owner} ha il membro {}, inesistente; non squilla",
                    member.escape_debug()
                );
            }
        }
        let allowed: Vec<&str> = group
            .allowed_classes
            .iter()
            .filter(|class| {
                let known = classes.contains(class.as_str());
                if !known {
                    tracing::warn!(
                        "tenant {slug}: {owner} autorizza la classe di servizio {}, inesistente; ignorata",
                        class.escape_debug()
                    );
                }
                known
            })
            .map(String::as_str)
            .collect();
        // Elenco vuoto = tutti gli interni; classi tutte sparite = nessuno.
        let everyone = group.allowed_classes.is_empty();
        let seconds = in_range(
            slug,
            &owner,
            "la durata massima di secondi",
            group.max_seconds,
            &PAGE_SECONDS_RANGE,
            DEFAULT_PAGE_SECONDS,
        );
        let context = page_context(slug, name);
        let authorized = page_callers_context(slug, name);
        let mut steps = caller_check(slug, &authorized, "go");
        steps.extend(stasis_steps(
            "(go)",
            language,
            &busy,
            Some(seconds + PAGE_LIMIT_MARGIN_S),
            &format!("page,{slug},{name}"),
        ));
        let mut text = format!("[{context}]\n");
        exten_block_into(&mut text, "s", &steps);
        text.push('\n');
        let _ = writeln!(text, "[{authorized}]");
        for extension in &callers {
            let class = extension.class_of_service.as_deref();
            if everyone || class.is_some_and(|class| allowed.contains(&class)) {
                let _ = writeln!(text, "exten => {},1,NoOp()", extension.number);
            }
        }
        text.push('\n');
        out.contexts.push_str(&text);
        let _ = writeln!(out.internal, "exten => {number},1,Goto({context},s,1)");
        out.numbers.push(number.to_string());
        used.insert(number.to_string());
    }

    if !filters.is_empty() {
        filters_dialplan(apps, extensions, &callers, filters, &mut out);
    }

    let voicemail = !apps.boxes.is_empty();
    if voicemail {
        voicemail_codes(apps, &mut out);
    }
    conferences_dialplan(apps, taken, &mut used, &mut out);

    if !out.numbers.is_empty() || !filters.is_empty() || voicemail {
        let mut text = format!("[{services}]\n");
        exten_block_into(
            &mut text,
            "busy",
            &[
                "Set(TIMEOUT(absolute)=0)".to_string(),
                format!("Busy({BUSY_TONE_S})"),
                DIAL_HANGUP.to_string(),
            ],
        );
        exten_block_into(
            &mut text,
            "denied",
            &[
                "Answer()".to_string(),
                format!("Set(CHANNEL(language)={language})"),
                format!("Playback({DENIED_SOUND})"),
                DIAL_HANGUP.to_string(),
            ],
        );
        let _ = writeln!(text, "\n[{internal_callers}]");
        for extension in &callers {
            let _ = writeln!(text, "exten => {},1,NoOp()", extension.number);
        }
        let _ = writeln!(text, "\n[{}]", ring_context(slug));
        for extension in &callers {
            let number = extension.number.as_str();
            let mut steps = apps.phone_steps(number, "", &PARK_RETURN_RING_S.to_string(), "");
            steps.push(DIAL_HANGUP.to_string());
            exten_block_into(&mut text, number, &steps);
        }
        text.push('\n');
        out.contexts.push_str(&text);
    }
    out
}

/// Dialplan dei filtri segretaria (vedi il commento del modulo): i context
/// dei filtri e dei codici in `out.contexts`, `*47` e `*48` in
/// `out.internal`. `callers`: gli interni del tenant con un numero valido.
fn filters_dialplan(
    apps: &AppTargets<'_>,
    extensions: &[Extension],
    callers: &[&Extension],
    filters: &BTreeMap<&str, &SecretaryFilter>,
    out: &mut Services,
) {
    let slug = apps.slug;
    let denied = format!("Goto({},denied,1)", services_context(slug));
    let internal_callers = internal_callers_context(slug);
    let toggle = filter_toggle_context(slug);
    let bypass = filter_bypass_context(slug);
    let mut toggle_text = format!("[{toggle}]\n");
    let mut bypass_text = format!("[{bypass}]\n");
    for (&number, filter) in filters {
        let owner = format!("il filtro segretaria dell'interno {number}");
        let context = filter_context(slug, number);
        let goto = |exten: &str| format!("Goto({context},{exten},1)");
        let jump = |exten: &str| format!("{context},{exten},1");
        let marker = format!("Set({}=1)", filtered_var(number));
        let target = format!("Goto(tenant-{slug}-sys_internal,{number},1)");
        let class = extensions
            .iter()
            .find(|extension| extension.number == number)
            .and_then(|extension| extension.class_of_service.as_deref());
        let ring = in_range(
            slug,
            &owner,
            "lo squillo di secondi",
            filter.ring_seconds,
            &FILTER_RING_RANGE,
            20,
        );
        // Squillano solo le segretarie che esistono; le altre restano fra
        // chi passa, come per `filter_decision`.
        let secretaries: Vec<&str> = filter
            .secretaries
            .iter()
            .map(String::as_str)
            .filter(|secretary| {
                let known = callers
                    .iter()
                    .any(|extension| extension.number == *secretary);
                if !known {
                    tracing::warn!(
                        "tenant {slug}: {owner} ha la segretaria {}, inesistente; non squilla",
                        secretary.escape_debug()
                    );
                }
                known
            })
            .collect();

        // Ingresso: chi chiama, poi l'applicazione.
        let mut steps = vec![marker.clone()];
        steps.extend(caller_identity(slug));
        steps.push(format!(
            "Set({FILTER_INTERNAL_VAR}=${{DIALPLAN_EXISTS({internal_callers},${{YGG_AGENT}},1)}})"
        ));
        steps.push(format!(
            "Set({FILTER_CALLER_VAR}=${{IF($[${{{FILTER_INTERNAL_VAR}}}]?${{YGG_AGENT}}:{CALLER_NUMBER})}})"
        ));
        steps.extend(stasis_steps(
            "",
            apps.language,
            &jump(FILTER_FALLBACK_EXTEN),
            None,
            &format!("filter,{slug},{number}"),
        ));
        let mut text = format!("[{context}]\n");
        exten_block_into(&mut text, "s", &steps);

        // Ramo di riserva: le eccezioni di `filter_decision`. La `x` davanti
        // confronta testi: `$[0102 = 102]` sarebbe vero.
        let caller = format!("${{{FILTER_CALLER_VAR}}}");
        let pass = jump(FILTER_PASS_EXTEN);
        let mut steps = vec![
            marker.clone(),
            format!("GotoIf($[\"x{caller}\"=\"x{number}\"]?{pass})"),
        ];
        // (context, voci, solo per gli interni, voci che sono pattern).
        let lists = [
            (
                filter_secretaries_context(slug, number),
                &filter.secretaries,
                false,
                false,
            ),
            (
                filter_extensions_context(slug, number),
                &filter.pass_extensions,
                true,
                false,
            ),
            (
                filter_numbers_context(slug, number),
                &filter.pass_numbers,
                false,
                true,
            ),
        ];
        let mut list_contexts = String::new();
        for (list, entries, internal_only, patterns) in lists {
            let mut written: HashSet<&str> = HashSet::new();
            let mut extens = String::new();
            for entry in entries.iter().map(String::as_str) {
                // Un interno che comincia con `_` diventerebbe un pattern:
                // farebbe passare chiunque vi corrisponda.
                if !patterns && entry.starts_with('_') {
                    tracing::warn!(
                        "tenant {slug}: {owner} cita l'interno {}, che comincia con '_'; ignorato fra chi passa",
                        entry.escape_debug()
                    );
                    continue;
                }
                if written.insert(entry) {
                    let _ = writeln!(extens, "exten => {entry},1,NoOp()");
                }
            }
            if extens.is_empty() {
                continue;
            }
            let exists = format!("${{DIALPLAN_EXISTS({list},{caller},1)}}");
            steps.push(if internal_only {
                format!("GotoIf($[${{{FILTER_INTERNAL_VAR}}} & {exists}]?{pass})")
            } else {
                format!("GotoIf($[{exists}]?{pass})")
            });
            let _ = writeln!(list_contexts, "[{list}]\n{extens}");
        }
        steps.push(goto(FILTER_SCREEN_EXTEN));
        exten_block_into(&mut text, FILTER_FALLBACK_EXTEN, &steps);

        // Chi passa: il flusso normale, follow-me compreso, senza filtro.
        exten_block_into(
            &mut text,
            FILTER_PASS_EXTEN,
            &[marker.clone(), target.clone()],
        );

        // Le segretarie, poi l'uscita.
        // Il marcatore del registro chiamate dice che la chiamata è filtrata.
        let mut steps = vec![
            marker.clone(),
            format!("UserEvent(YggStep,kind: screened,extension: {number})"),
        ];
        let legs: Vec<String> = (1..=secretaries.len())
            .map(|index| format!("Local/m{index}@{context}"))
            .collect();
        if !legs.is_empty() {
            match filter.strategy {
                FilterStrategy::RingAll => {
                    steps.push(dial_step(slug, &legs.join("&"), &ring.to_string(), ""));
                }
                FilterStrategy::Ordered => {
                    steps.extend(
                        legs.iter()
                            .map(|leg| dial_step(slug, leg, &ring.to_string(), "")),
                    );
                }
            }
        }
        steps.push(goto(FILTER_EXIT_EXTEN));
        exten_block_into(&mut text, FILTER_SCREEN_EXTEN, &steps);
        for (index, secretary) in secretaries.iter().enumerate() {
            // Una segretaria in non disturbare non squilla.
            let steps = apps.guarded_phone_steps(secretary, "", "", "");
            exten_block_into(&mut text, &format!("m{}", index + 1), &steps);
        }

        // «Nessuna risposta».
        let mut steps = vec![marker];
        match &filter.no_answer {
            FilterExit::RingTarget => steps.push(target.clone()),
            FilterExit::Destination(destination) => {
                let exit = apps.or_hangup(&owner, "nessuna risposta", destination);
                steps.extend(apps.extension_steps(&owner, &exit, class));
            }
            FilterExit::Hangup => {
                let hangup = Destination::new(DestinationKind::Hangup, "");
                steps.extend(apps.steps(&owner, &hangup, None));
            }
        }
        exten_block_into(&mut text, FILTER_EXIT_EXTEN, &steps);
        text.push('\n');
        text.push_str(&list_contexts);
        out.contexts.push_str(&text);

        // `*47` dal telefono dell'interno.
        let key = filter_key(slug, number);
        exten_block_into(
            &mut toggle_text,
            number,
            &[
                "Answer()".to_string(),
                format!("Set(CHANNEL(language)={})", apps.language),
                format!(
                    "GotoIf($[{}]?off)",
                    follow_me_on_test(&key, filter.active_copy)
                ),
                format!("Set(DB({key})=1)"),
                format!("Playback({FOLLOW_ME_ON_SOUND})"),
                DIAL_HANGUP.to_string(),
                format!("(off)Set(DB({key})=0)"),
                format!("Playback({FOLLOW_ME_OFF_SOUND})"),
                DIAL_HANGUP.to_string(),
            ],
        );

        // `*48`: chi trasferisce (`YGG_AGENT`) è una segretaria?
        exten_block_into(
            &mut bypass_text,
            number,
            &[
                format!(
                    "GotoIf($[${{DIALPLAN_EXISTS({},${{YGG_AGENT}},1)}}]?passed)",
                    filter_secretaries_context(slug, number)
                ),
                target,
                // Passata dalla segretaria (`YGG_AGENT` è già ripulito).
                format!(
                    "(passed)UserEvent(YggStep,kind: passed_by_secretary,extension: {number},secretary: ${{YGG_AGENT}})"
                ),
                format!("Goto({pass})"),
            ],
        );
    }
    toggle_text.push('\n');
    bypass_text.push('\n');
    out.contexts.push_str(&toggle_text);
    out.contexts.push_str(&bypass_text);

    let label = format!("{toggle},${{YGG_AGENT}},1");
    exten_block_into(
        &mut out.internal,
        "*47",
        &caller_check(slug, &toggle, &label),
    );

    // `*48{interno}`: chi trasferisce alla cieca (endpoint da
    // `BLINDTRANSFER`, `PJSIP/{slug}-{interno}-{id}`), altrimenti chi chiama.
    let prefix = format!("{slug}-");
    let len = prefix.len();
    let mut steps = vec![
        "Set(YGG_SF_T=${FILTER(0-9a-zA-Z_,${EXTEN:3})})".to_string(),
        "GotoIf($[\"${BLINDTRANSFER}\"=\"\"]?own)".to_string(),
        "Set(YGG_EP=${CUT(BLINDTRANSFER,/,2)})".to_string(),
        format!(
            "Set(YGG_AGENT=${{IF($[\"${{YGG_EP:0:{len}}}\"=\"{prefix}\"]?${{YGG_EP:{len}}}:)}})"
        ),
        "Set(YGG_AGENT=${FILTER(0-9a-zA-Z_,${CUT(YGG_AGENT,-,1)})})".to_string(),
        "Goto(check)".to_string(),
    ];
    let mut own = caller_identity(slug);
    own[0] = format!("(own){}", own[0]);
    steps.extend(own);
    steps.extend([
        format!(
            "(check)GotoIf($[! ${{DIALPLAN_EXISTS({internal_callers},${{YGG_AGENT}},1)}}]?{})",
            denied_target(slug)
        ),
        format!("GotoIf($[${{DIALPLAN_EXISTS({bypass},${{YGG_SF_T}},1)}}]?{bypass},${{YGG_SF_T}},1)"),
        format!(
            "GotoIf($[${{DIALPLAN_EXISTS({internal_callers},${{YGG_SF_T}},1)}}]?tenant-{slug}-sys_internal,${{YGG_SF_T}},1)"
        ),
        denied,
    ]);
    exten_block_into(&mut out.internal, FILTER_PASS_PATTERN, &steps);
}

/// `*97` e `*98` nel context interno e il context di `*97` (vedi il
/// commento del modulo).
fn voicemail_codes(apps: &AppTargets<'_>, out: &mut Services) {
    let slug = apps.slug;
    let context = own_box_context(slug);
    let mailboxes = super::vm::voicemail_context(slug);
    let mut steps = caller_identity(slug);
    steps.extend([
        format!(
            "GotoIf($[${{DIALPLAN_EXISTS({context},${{YGG_AGENT}},1)}}]?{context},${{YGG_AGENT}},1)"
        ),
        format!("Goto({})", denied_target(slug)),
    ]);
    exten_block_into(&mut out.internal, "*97", &steps);
    exten_block_into(
        &mut out.internal,
        "*98",
        &[
            format!("Set(CHANNEL(language)={})", apps.language),
            super::vm::access_marker(""),
            format!("VoiceMailMain(@{mailboxes})"),
            DIAL_HANGUP.to_string(),
        ],
    );
    let mut text = format!("[{context}]\n");
    for (number, mailbox) in &apps.boxes {
        let skip = if mailbox.skip_pin_on_own_phone {
            ",s"
        } else {
            ""
        };
        exten_block_into(
            &mut text,
            number,
            &[
                format!(
                    "Set(CHANNEL(language)={})",
                    super::vm::box_language(mailbox, apps.language)
                ),
                super::vm::access_marker(number),
                format!("VoiceMailMain({number}@{mailboxes}{skip})"),
                DIAL_HANGUP.to_string(),
            ],
        );
    }
    text.push('\n');
    out.contexts.push_str(&text);
    out.numbers.extend(["*97".to_string(), "*98".to_string()]);
}

/// Context delle sale e i loro numeri nel context interno (vedi il commento
/// del modulo). Il context di una sala si scrive anche se il suo numero è
/// già preso (dati preesistenti): una destinazione `conference` ci arriva.
fn conferences_dialplan(
    apps: &AppTargets<'_>,
    taken: &HashSet<&str>,
    used: &mut HashSet<String>,
    out: &mut Services,
) {
    let slug = apps.slug;
    for (number, room) in apps.rooms.iter().map(|(n, r)| (*n, *r)) {
        let context = conference_context(slug, number);
        let fallback = format!("{context},{CONF_FALLBACK_EXTEN},1");
        let mut text = format!("[{context}]\n");
        let mut steps = vec![format!(
            "UserEvent(YggStep,kind: conference,room: {number})"
        )];
        if room.record {
            steps.push(format!(
                "Set(CHANNEL(hangup_handler_push)={context},{CONF_RECORDING_EXTEN},1)"
            ));
        }
        steps.extend(stasis_steps(
            "",
            apps.language,
            &fallback,
            Some(CONF_LIMIT_S),
            &format!("conf,{slug},{number}"),
        ));
        exten_block_into(&mut text, "s", &steps);
        if room.record {
            exten_block_into(
                &mut text,
                CONF_RECORDING_EXTEN,
                &[
                    format!("GotoIf($[\"${{{CONF_RECORDED_VAR}}}\"!=\"1\"]?done)"),
                    format!(
                        "UserEvent(YggStep,kind: recording,origin: conference,subject: {number},end: ${{EPOCH}})"
                    ),
                    "(done)Return()".to_string(),
                ],
            );
        }
        exten_block_into(
            &mut text,
            CONF_FALLBACK_EXTEN,
            &[
                "Set(TIMEOUT(absolute)=0)".to_string(),
                "Answer()".to_string(),
                format!("Set(CHANNEL(language)={})", apps.language),
                format!("Playback({DENIED_SOUND})"),
                DIAL_HANGUP.to_string(),
            ],
        );
        text.push('\n');
        out.contexts.push_str(&text);
        if taken.contains(number) || used.contains(number) {
            tracing::warn!(
                "tenant {slug}: il numero della sala di conferenza {number} è già usato; raggiungibile solo come destinazione"
            );
            continue;
        }
        let _ = writeln!(out.internal, "exten => {number},1,Goto({context},s,1)");
        out.numbers.push(number.to_string());
        used.insert(number.to_string());
    }
}

/// Il rifiuto dei servizi, come destinazione di `GotoIf`.
fn denied_target(slug: &str) -> String {
    format!("{},denied,1", services_context(slug))
}
