//! Caselle vocali nella configurazione di Asterisk (Fase 2, pezzo 5): il file
//! `voicemail.conf` di `app_voicemail`, i context del dialplan che entrano
//! nelle caselle e il ritorno nel database dei PIN cambiati dal telefono.
//! Modulo figlio di `config_gen` (file a sé per la dimensione di
//! `config_gen.rs`), con accesso ai suoi aiuti privati. Vedi
//! `docs/superpowers/specs/2026-11-25-phase2-voicemail-conferences-design.md`,
//! §1, §3, §8 e lo scostamento 1.
//!
//! `voicemail.conf` ([`render_voicemail_conf`]):
//! - `[general]` con `pollmailboxes = yes` e `pollfreq = 15` (la spia MWI
//!   segue da sola le modifiche fatte ai file dello spool dal pannello),
//!   `maxlogins = 3` e `minpassword = 4` (dal telefono non si sceglie un PIN
//!   di meno di 4 cifre; più lungo di 10 sì, ed è importato, Ruling 7); niente `externpassnotify` (il PIN finirebbe in chiaro
//!   negli argomenti del processo), niente `mailcmd` né `email=` (gli avvisi
//!   li spedisce `yggdrasil`);
//! - un context [`voicemail_context`] (`tenant-{slug}`) per tenant, con una
//!   riga `{casella} => {PIN},{nome},,,attach=no|maxmsg={n}|maxsecs={s}` per
//!   ogni casella attiva e valida. Lo spazio dei nomi dei context di
//!   `voicemail.conf` è separato da quello del dialplan: `tenant-{slug}` è
//!   unico per tenant (lo slug non contiene `_`, e nessun altro nome qui
//!   comincia con `tenant-`).
//!
//! Il file ha due scrittori (prova del Task 1): la generazione, che lo
//! sostituisce con una rinomina atomica, e `app_voicemail`, che lo riscrive
//! sul posto con il PIN nuovo quando il proprietario lo cambia dal telefono e
//! aggiunge in testa righe di commento `;!`. Il PIN cambiato torna nel
//! database così ([`import_voicemail_pins`] e la generazione):
//! - si confronta il file con l'hash dell'ultimo PIN scritto dalla
//!   generazione, salvato per casella nel database del tenant (collezione
//!   `voicemail_written_pins`, Ruling 8, [`changed_pins`]): un PIN diverso da
//!   quello scritto è un cambio dal telefono e va nel database; un PIN uguale
//!   a quello scritto lascia vincere il database (un PIN reimpostato dal
//!   pannello), anche dopo un riavvio o una generazione fallita prima della
//!   rinomina;
//! - la generazione legge il file prima di caricare i dati e di nuovo subito
//!   prima della rinomina; se trova un cambio lo importa e riscrive il file
//!   con il PIN nuovo. Un cambio nei millisecondi fra l'ultima lettura e la
//!   rinomina va perso (rischio accettato dalla spec).
//!
//! Context del dialplan, con le regole anti-collisione di `config_gen`:
//! - `tenant-{slug}-vm_{casella}` ([`box_context`]): exten `u`, `b` e `s`,
//!   cioè `VoiceMail({casella}@tenant-{slug},u|b|s)` con la lingua della
//!   casella. Vi arrivano il ramo `DIALSTATUS` dopo il `Dial` dell'interno
//!   ([`dial_status_steps`]), l'uscita finale del follow-me e le
//!   destinazioni `voicemail`;
//! - `tenant-{slug}-sys_vmmain` ([`main_context`]): `VoiceMailMain` che chiede
//!   numero e PIN, per la destinazione `voicemail_main`;
//! - `*97` e `*98` stanno in `config_gen_services.rs`.
//!
//! Marcatori del registro chiamate: `kind: voicemail,mailbox: {casella}`
//! prima di `VoiceMail`, con l'esito `kind: voicemail_end,status:
//! ${VMSTATUS}` dall'exten [`VOICEMAIL_END_EXTEN`], eseguito come
//! `hangup_handler` (vale anche per chi riaggancia dopo il bip);
//! `kind: voicemail_access,mailbox: {casella}` ([`access_marker`], vuota per
//! `*98` e `voicemail_main`) prima di `VoiceMailMain`.

use super::{DIAL_HANGUP, context_name, dialplan_name, exten_block_into};
use crate::error::TelephonyError;
use crate::extension::{Extension, is_numeric_number};
use crate::voicemail::{
    Greeting, VoicemailBox, list_boxes, phone_pin_valid, set_box_pin, set_written_pin_hash,
    stored_box_validation, written_pin_hash, written_pin_hashes,
};
use std::collections::{BTreeMap, HashMap};
use std::fmt::Write;
use std::path::Path;
use yggdrasil_db::{MongoContext, TenantSlug};

/// Nome del file di `app_voicemail` nella cartella di configurazione.
pub const VOICEMAIL_CONF: &str = "voicemail.conf";

/// Permessi di [`VOICEMAIL_CONF`]: contiene i PIN in chiaro. `app_voicemail`
/// lo riscrive sul posto e conserva i permessi.
pub(super) const VOICEMAIL_CONF_MODE: u32 = 0o640;

/// Context di `voicemail.conf` delle caselle del tenant `slug`, anche nella
/// forma `{casella}@{context}` di `mailboxes=`, `VoiceMail` e
/// `VoiceMailMain`.
pub fn voicemail_context(slug: &str) -> String {
    format!("tenant-{slug}")
}

/// Una casella da scrivere, con il nome dell'interno.
#[derive(Debug, Clone)]
pub struct VoicemailEntry {
    pub mailbox: VoicemailBox,
    /// Nome mostrato da `app_voicemail` (la directory dei nomi): entra nel
    /// file solo se fatto di lettere, cifre, spazi, `.`, `-` e `_`.
    pub name: String,
}

/// Le caselle di un tenant.
#[derive(Debug, Clone)]
pub struct TenantVoicemail {
    pub slug: String,
    pub boxes: Vec<VoicemailEntry>,
}

/// `true` se la casella entra nella configurazione: attiva, con valori
/// validi ([`stored_box_validation`]: un PIN cambiato dal telefono può
/// superare le 10 cifre) e il numero di sole cifre.
/// Un documento scritto a mano che non lo è resta fuori, con un `warn` senza
/// il PIN ([`usable_boxes`]).
fn usable(mailbox: &VoicemailBox) -> bool {
    mailbox.enabled
        && is_numeric_number(&mailbox.extension)
        && stored_box_validation(mailbox).is_ok()
}

/// Le caselle attive e valide del tenant, per numero; le altre caselle
/// attive sono saltate con un `warn`. Una casella di un interno che non c'è
/// più è saltata in silenzio (la cancellazione la toglie).
pub(super) fn usable_boxes<'b>(
    slug: &str,
    boxes: &'b [VoicemailBox],
    extensions: &[Extension],
) -> BTreeMap<&'b str, &'b VoicemailBox> {
    let mut usable_boxes = BTreeMap::new();
    for mailbox in boxes.iter().filter(|mailbox| mailbox.enabled) {
        if !extensions
            .iter()
            .any(|extension| extension.number == mailbox.extension)
        {
            continue;
        }
        if !usable(mailbox) {
            tracing::warn!(
                "tenant {slug}: la casella vocale {} ha valori non validi; saltata",
                mailbox.extension.escape_debug()
            );
            continue;
        }
        usable_boxes.insert(mailbox.extension.as_str(), mailbox);
    }
    usable_boxes
}

/// Testo di `voicemail.conf` per tutti i tenant (vedi il commento del
/// modulo). Le caselle spente o non valide non sono scritte.
pub fn render_voicemail_conf(tenants: &[TenantVoicemail]) -> String {
    let mut text = "; Generato da yggdrasil: le modifiche a mano vanno perse, tranne i PIN\n\
                    ; cambiati dal telefono, che tornano nel database.\n\
                    [general]\n\
                    format = wav\n\
                    pollmailboxes = yes\n\
                    pollfreq = 15\n\
                    maxlogins = 3\n\
                    minpassword = 4\n\n"
        .to_string();
    for tenant in tenants {
        let _ = writeln!(text, "[{}]", voicemail_context(&tenant.slug));
        for entry in &tenant.boxes {
            let mailbox = &entry.mailbox;
            if !usable(mailbox) {
                continue;
            }
            let _ = writeln!(
                text,
                "{} => {},{},,,attach=no|maxmsg={}|maxsecs={}",
                mailbox.extension,
                mailbox.pin.expose(),
                dialplan_name(&entry.name),
                mailbox.max_messages,
                mailbox.max_seconds
            );
        }
        text.push('\n');
    }
    text
}

/// PIN per (slug del tenant, casella).
pub type VoicemailPins = BTreeMap<(String, String), String>;

/// I PIN di un `voicemail.conf`, generato o riscritto da `app_voicemail`:
/// righe `{casella} => {PIN},…` nei context `tenant-{slug}`. Commenti (`;`,
/// comprese le righe `;!` di `app_voicemail`), righe vuote, `[general]` e
/// righe di altra forma sono ignorati.
pub fn parse_voicemail_pins(text: &str) -> VoicemailPins {
    let mut pins = VoicemailPins::new();
    let mut slug: Option<String> = None;
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with(';') {
            continue;
        }
        if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            slug = name.strip_prefix("tenant-").map(str::to_string);
            continue;
        }
        let Some(slug) = &slug else {
            continue;
        };
        let Some((mailbox, rest)) = line.split_once("=>") else {
            continue;
        };
        let pin = rest.split(',').next().unwrap_or_default().trim();
        pins.insert((slug.clone(), mailbox.trim().to_string()), pin.to_string());
    }
    pins
}

/// I PIN cambiati dal telefono: quelli del file (`file`) che il telefono può
/// aver scritto ([`phone_pin_valid`]), diversi dal database (`stored`, le
/// sole caselle attive) e diversi dall'ultimo PIN scritto dalla generazione
/// (`written`, gli hash di [`written_pin_hash`] per casella). Un PIN uguale
/// a quello scritto non è cambiato dal telefono: vince il database (un PIN
/// reimpostato dal pannello, anche dopo un riavvio o una generazione fallita
/// prima della rinomina). Senza un hash registrato vince il database.
/// Funzione pura, condivisa dalla generazione e dall'osservatore.
pub fn changed_pins(
    file: &VoicemailPins,
    written: &VoicemailPins,
    stored: &VoicemailPins,
) -> VoicemailPins {
    file.iter()
        .filter(|(_, pin)| phone_pin_valid(pin))
        .filter(|(key, pin)| stored.get(*key).is_some_and(|current| current != *pin))
        .filter(|(key, pin)| {
            written
                .get(*key)
                .is_some_and(|hash| *hash != written_pin_hash(&key.1, pin))
        })
        .map(|(key, pin)| (key.clone(), pin.clone()))
        .collect()
}

/// I tenant citati da `pins`, con lo slug valido.
fn tenants_of(pins: &VoicemailPins) -> Vec<(String, TenantSlug)> {
    let mut slugs: Vec<&str> = pins.keys().map(|(slug, _)| slug.as_str()).collect();
    slugs.dedup();
    slugs
        .into_iter()
        .filter_map(|slug| {
            TenantSlug::parse(slug)
                .ok()
                .map(|parsed| (slug.to_string(), parsed))
        })
        .collect()
}

/// Registra nel database di ogni tenant l'hash dei PIN appena scritti in
/// `voicemail.conf` (`contents`), solo dove cambia.
pub(super) async fn remember_written(
    mongo: &MongoContext,
    contents: &str,
) -> Result<(), TelephonyError> {
    let pins = parse_voicemail_pins(contents);
    for (slug, parsed) in tenants_of(&pins) {
        let db = mongo.tenant(&parsed);
        let current = written_pin_hashes(&db).await?;
        for ((_, mailbox), pin) in pins.iter().filter(|((owner, _), _)| *owner == slug) {
            let hash = written_pin_hash(mailbox, pin);
            if current.get(mailbox) != Some(&hash) {
                set_written_pin_hash(&db, mailbox, &hash).await?;
            }
        }
    }
    Ok(())
}

/// Legge `path` e importa nel database i PIN cambiati dal telefono
/// ([`changed_pins`]); restituisce quanti. Un file che manca non ha
/// cambi. Va chiamata con il lock della generazione.
pub(super) async fn import_from_file(
    mongo: &MongoContext,
    path: &Path,
) -> Result<usize, TelephonyError> {
    let text = match tokio::fs::read_to_string(path).await {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(0),
        Err(error) => return Err(error.into()),
    };
    let file = parse_voicemail_pins(&text);
    let mut stored = VoicemailPins::new();
    let mut written = VoicemailPins::new();
    for (slug, parsed) in tenants_of(&file) {
        let db = mongo.tenant(&parsed);
        for mailbox in list_boxes(&db).await? {
            if mailbox.enabled {
                stored.insert(
                    (slug.clone(), mailbox.extension.clone()),
                    mailbox.pin.expose().to_string(),
                );
            }
        }
        for (mailbox, hash) in written_pin_hashes(&db).await? {
            written.insert((slug.clone(), mailbox), hash);
        }
    }
    let changes = changed_pins(&file, &written, &stored);
    let mut imported = 0;
    for ((slug, mailbox), pin) in &changes {
        let Ok(parsed) = TenantSlug::parse(slug) else {
            continue;
        };
        if set_box_pin(&mongo.tenant(&parsed), mailbox, pin).await? {
            tracing::info!(
                "tenant {slug}: il PIN della casella vocale {mailbox} è cambiato dal telefono; riportato nel database"
            );
            imported += 1;
        }
    }
    Ok(imported)
}

/// Importa nel database i PIN delle caselle cambiati dal telefono, leggendo
/// [`VOICEMAIL_CONF`] in `config_dir`; restituisce quanti. È l'osservatore:
/// chi lo chiama (il server, quando il file cambia) chiede poi una
/// rigenerazione se il numero non è zero. Serializzata con la generazione.
pub async fn import_voicemail_pins(
    mongo: &MongoContext,
    config_dir: &Path,
) -> Result<usize, TelephonyError> {
    let _guard = super::GENERATE_LOCK.lock().await;
    import_from_file(mongo, &config_dir.join(VOICEMAIL_CONF)).await
}

/// Le caselle dei tenant da scrivere, con i nomi degli interni.
pub(super) fn tenant_voicemail(
    slug: &str,
    boxes: &[VoicemailBox],
    extensions: &[Extension],
) -> TenantVoicemail {
    let names: HashMap<&str, &str> = extensions
        .iter()
        .map(|extension| (extension.number.as_str(), extension.display_name.as_str()))
        .collect();
    TenantVoicemail {
        slug: slug.to_string(),
        boxes: usable_boxes(slug, boxes, extensions)
            .into_values()
            .map(|mailbox| VoicemailEntry {
                mailbox: mailbox.clone(),
                name: names
                    .get(mailbox.extension.as_str())
                    .copied()
                    .unwrap_or_default()
                    .to_string(),
            })
            .collect(),
    }
}

/// Context della casella `mailbox` (vedi il commento del modulo).
pub(super) fn box_context(slug: &str, mailbox: &str) -> String {
    context_name(format!("tenant-{slug}-vm_{mailbox}"))
}

/// Context della destinazione `voicemail_main`.
pub(super) fn main_context(slug: &str) -> String {
    format!("tenant-{slug}-sys_vmmain")
}

/// Il `Goto` verso la casella `mailbox` con il saluto `greeting`.
pub(super) fn box_goto(slug: &str, mailbox: &str, greeting: Greeting) -> String {
    format!("Goto({},{},1)", box_context(slug, mailbox), greeting.flag())
}

/// Codice della lingua dei prompt della casella: la sua, o quella del
/// tenant (`tenant_language`).
pub(super) fn box_language(mailbox: &VoicemailBox, tenant_language: &'static str) -> &'static str {
    mailbox
        .language
        .map(super::apps::language_code)
        .unwrap_or(tenant_language)
}

/// Context [`box_context`] della casella: un exten per saluto.
pub(super) fn box_dialplan(
    slug: &str,
    mailbox: &VoicemailBox,
    tenant_language: &'static str,
) -> String {
    let number = mailbox.extension.as_str();
    let language = box_language(mailbox, tenant_language);
    let context = box_context(slug, number);
    let mut text = format!("[{context}]\n");
    for greeting in [Greeting::Unavailable, Greeting::Busy, Greeting::None] {
        let flag = greeting.flag();
        exten_block_into(
            &mut text,
            flag,
            &[
                format!("Set(CHANNEL(language)={language})"),
                format!("UserEvent(YggStep,kind: voicemail,mailbox: {number})"),
                format!("Set(CHANNEL(hangup_handler_push)={context},{VOICEMAIL_END_EXTEN},1)"),
                format!("VoiceMail({number}@{},{flag})", voicemail_context(slug)),
                DIAL_HANGUP.to_string(),
            ],
        );
    }
    exten_block_into(
        &mut text,
        VOICEMAIL_END_EXTEN,
        &[
            "UserEvent(YggStep,kind: voicemail_end,status: ${VMSTATUS})".to_string(),
            "Return()".to_string(),
        ],
    );
    text.push('\n');
    text
}

/// Exten del context della casella eseguito alla chiusura del canale
/// (`hangup_handler_push` prima di `VoiceMail`): scrive l'esito
/// (`VMSTATUS`) per il registro chiamate, anche se chi chiama riaggancia
/// durante la registrazione.
pub(super) const VOICEMAIL_END_EXTEN: &str = "vmend";

/// Marcatore dell'accesso alla casella `mailbox` (vuoto: la casella la
/// sceglie chi chiama) per il registro chiamate.
pub(super) fn access_marker(mailbox: &str) -> String {
    format!("UserEvent(YggStep,kind: voicemail_access,mailbox: {mailbox})")
}

/// Context [`main_context`]: `VoiceMailMain` chiede numero e PIN; dopo
/// tre PIN sbagliati la chiamata si chiude (`maxlogins = 3`).
pub(super) fn main_dialplan(slug: &str, language: &str) -> String {
    let mut out = format!("[{}]\n", main_context(slug));
    exten_block_into(
        &mut out,
        "s",
        &[
            format!("Set(CHANNEL(language)={language})"),
            access_marker(""),
            format!("VoiceMailMain(@{})", voicemail_context(slug)),
            DIAL_HANGUP.to_string(),
        ],
    );
    out.push('\n');
    out
}

/// Secondi di squillo predefiniti dell'interno prima della casella, con
/// «nessuna risposta» attiva (vedi
/// [`VOICEMAIL_RING_DEFAULT_S`](crate::extension::VOICEMAIL_RING_DEFAULT_S)).
pub const VOICEMAIL_RING_S: u32 = crate::extension::VOICEMAIL_RING_DEFAULT_S;

/// Tempo massimo del `Dial` dell'interno: lo squillo salvato nell'interno
/// (`vm_ring_s`, nei limiti ammessi) se la casella attiva prende le
/// chiamate senza risposta, altrimenti nessuno. `has_box`: l'interno ha una
/// casella utilizzabile.
pub(super) fn dial_timeout(extension: &Extension, has_box: bool) -> Option<u32> {
    let (min, max) = crate::extension::VOICEMAIL_RING_RANGE_S;
    (has_box && extension.vm_on_no_answer).then_some(extension.vm_ring_s.clamp(min, max))
}

/// Passi dopo il `Dial` dell'interno con la casella attiva (§8.1): occupato
/// va al saluto «occupato», nessuna risposta, non registrato e congestione
/// al saluto «non disponibile», ognuno solo se l'opzione dell'interno è
/// attiva. Vuoto se sono tutte spente.
pub(super) fn dial_status_steps(slug: &str, extension: &Extension) -> Vec<String> {
    let number = extension.number.as_str();
    let branch = |status: &str, greeting: Greeting| {
        format!(
            "GotoIf($[\"${{DIALSTATUS}}\"=\"{status}\"]?{},{},1)",
            box_context(slug, number),
            greeting.flag()
        )
    };
    let mut steps = Vec::new();
    if extension.vm_on_busy {
        steps.push(branch("BUSY", Greeting::Busy));
    }
    if extension.vm_on_no_answer {
        steps.push(branch("NOANSWER", Greeting::Unavailable));
    }
    if extension.vm_on_unavailable {
        steps.push(branch("CHANUNAVAIL", Greeting::Unavailable));
        steps.push(branch("CONGESTION", Greeting::Unavailable));
    }
    steps
}
