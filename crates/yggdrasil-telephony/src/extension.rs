use crate::error::TelephonyError;
use crate::follow_me::FollowMe;
use crate::recording::ExtensionRecordMode;
use crate::references::Ref;
use crate::sip_tls::Encryption;
use crate::validation::{
    validate_caller_id, validate_identifier, validate_mobile_number, validate_name, validate_pin,
};
use mongodb::Database;
use mongodb::bson::{DateTime, doc};
use mongodb::options::ReturnDocument;
use rand::Rng;
use serde::{Deserialize, Serialize};
use sha1::{Digest, Sha1};
use yggdrasil_db::{collect_sorted, is_duplicate_key_error};

pub const EXTENSIONS_COLLECTION: &str = "extensions";

/// Dispositivi registrabili sullo stesso interno: 1-5.
pub const MAX_DEVICES_RANGE: std::ops::RangeInclusive<u8> = 1..=5;
/// Ritardo (secondi) del cellulare in modalità `After`: 5-60. `After` non
/// si scrive più (migrazione 8: è diventato un follow-me); resta per la
/// generazione dei documenti non ancora migrati.
pub const MOBILE_DELAY_RANGE: std::ops::RangeInclusive<u8> = 5..=60;

fn default_true() -> bool {
    true
}

fn default_max_devices() -> u8 {
    1
}

/// Secondi di squillo dell'interno prima della casella vocale, se l'interno
/// non sceglie altro. Senza tempo massimo il `Dial` di Asterisk squilla per
/// sempre (il predefinito è di 136 anni) e un telefono che non risponde non
/// porta mai alla casella (prova end-to-end del Task 11).
pub const VOICEMAIL_RING_DEFAULT_S: u32 = 20;
/// Squillo prima della casella ammesso, in secondi (come quello del filtro
/// segretaria).
pub const VOICEMAIL_RING_RANGE_S: (u32, u32) = (5, 120);

fn default_vm_ring_s() -> u32 {
    VOICEMAIL_RING_DEFAULT_S
}

/// Quando una chiamata all'interno finisce nella sua casella vocale (se
/// attiva) e dopo quanti secondi di squillo senza risposta. Un campo assente
/// prende il predefinito: tutte accese, [`VOICEMAIL_RING_DEFAULT_S`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(default)]
pub struct VoicemailFallbacks {
    /// Se non risponde entro `ring_seconds`.
    pub on_no_answer: bool,
    /// Se è occupato.
    pub on_busy: bool,
    /// Se non è registrato (o la chiamata non si instrada).
    pub on_unavailable: bool,
    /// Squillo prima della casella, con `on_no_answer` acceso.
    pub ring_seconds: u32,
}

impl Default for VoicemailFallbacks {
    fn default() -> Self {
        Self {
            on_no_answer: true,
            on_busy: true,
            on_unavailable: true,
            ring_seconds: VOICEMAIL_RING_DEFAULT_S,
        }
    }
}

impl VoicemailFallbacks {
    /// `InvalidValue` se lo squillo è fuori da [`VOICEMAIL_RING_RANGE_S`].
    pub fn validate(&self) -> Result<(), TelephonyError> {
        let (min, max) = VOICEMAIL_RING_RANGE_S;
        if (min..=max).contains(&self.ring_seconds) {
            Ok(())
        } else {
            Err(TelephonyError::InvalidValue(format!(
                "squillo prima della casella non valido: da {min} a {max} secondi"
            )))
        }
    }
}

/// Quando squilla il cellulare rispetto ai telefoni dell'interno. Serializzato
/// con il tag `mode`: `{"mode":"together"}` o `{"mode":"after","seconds":N}`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum MobileMode {
    /// Subito, insieme ai telefoni.
    Together,
    /// Dopo `seconds` secondi (5-60). Solo nei documenti del pezzo 1 non
    /// ancora migrati: in scrittura è rifiutato, il «dopo» è un follow-me
    /// (migrazione 8). Resta nell'enum perché un «dopo» in arrivo dalle API
    /// abbia un errore chiaro invece di un errore di formato.
    After { seconds: u8 },
}

/// Numero unico: numero esterno che squilla per le chiamate all'interno.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MobileForward {
    pub number: String,
    pub mode: MobileMode,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Extension {
    #[serde(rename = "_id")]
    pub number: String,
    pub display_name: String,
    pub sip_username: String,
    pub sip_password: String,
    /// Numero presentato sulle chiamate in uscita; assente → quello della
    /// rotta o del trunk. Assente nei documenti creati prima della Fase 1.
    #[serde(default)]
    pub outbound_caller_id: Option<String>,
    /// Classe di servizio (rotte in uscita consentite); assente → tutte le
    /// rotte. Nome di una classe di `classes_of_service`.
    #[serde(default)]
    pub class_of_service: Option<String>,
    /// Telefoni registrabili insieme sull'interno (1-5).
    #[serde(default = "default_max_devices")]
    pub max_devices: u8,
    /// Cellulare che squilla per le chiamate all'interno.
    #[serde(default)]
    pub mobile: Option<MobileForward>,
    /// Postazione condivisa (telefono fisico usato da più persone).
    #[serde(default)]
    pub hot_desk: bool,
    /// `SHA1("{slug}:{numero}:{pin}")` in esadecimale minuscolo, mai il PIN.
    #[serde(default)]
    pub pin_hash: Option<String>,
    /// Interno che occupa ora la postazione: specchio dell'AstDB, solo per
    /// le postazioni.
    #[serde(default)]
    pub occupant: Option<String>,
    /// Catena del follow-me ([`crate::follow_me`]).
    #[serde(default)]
    pub follow_me: Option<FollowMe>,
    /// Può registrare gli audio della libreria dal telefono (`*77`).
    #[serde(default)]
    pub can_record_sounds: bool,
    /// Se non risponde, squilla la casella vocale (se attiva).
    #[serde(default = "default_true")]
    pub vm_on_no_answer: bool,
    /// Se è occupato, squilla la casella vocale (se attiva).
    #[serde(default = "default_true")]
    pub vm_on_busy: bool,
    /// Se non è registrato, squilla la casella vocale (se attiva).
    #[serde(default = "default_true")]
    pub vm_on_unavailable: bool,
    /// Secondi di squillo prima della casella vocale, con `vm_on_no_answer`.
    #[serde(default = "default_vm_ring_s")]
    pub vm_ring_s: u32,
    /// Quali chiamate dell'interno si registrano per regola. Assente nei
    /// documenti precedenti: nessuna.
    #[serde(default)]
    pub record_mode: ExtensionRecordMode,
    /// Può avviare e fermare la registrazione con `*1` durante la chiamata.
    #[serde(default)]
    pub record_on_demand: bool,
    /// Reti da cui l'interno può registrarsi (CIDR, al massimo
    /// [`crate::security::MAX_ALLOWED_NETWORKS`]); vuoto: da qualsiasi
    /// indirizzo. Assente nei documenti precedenti: vuoto.
    #[serde(default)]
    pub allowed_networks: Vec<String>,
    /// Cifratura del tratto telefono-PBX. Assente nei documenti precedenti:
    /// `nessuna`.
    #[serde(default)]
    pub encryption: Encryption,
    /// Utente del pannello legato all'interno (`_id` in `users`), impostato
    /// dall'amministratore; uno a uno (indice unico parziale `user_id_1`).
    /// Assente nei documenti precedenti e nelle postazioni.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_id: Option<String>,
    /// Telefono nel browser (WebRTC, spec 12 §8.1): presente = acceso.
    /// Assente nei documenti precedenti: spento. La password non esce mai
    /// dal server (v1, pannello, TUI, eventi, audit, log).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub webrtc: Option<WebRtcDevice>,
    pub created_at: DateTime,
}

/// Dispositivo WebRTC dell'interno (endpoint `{slug}-{numero}.web`, spec 12
/// §8.1): la sola credenziale, generata dal server con
/// [`generate_web_password`] e mai scelta da chi chiama l'API.
#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct WebRtcDevice {
    pub password: String,
}

// Mai la password del dispositivo nei log.
impl std::fmt::Debug for WebRtcDevice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WebRtcDevice")
            .field("password", &"***")
            .finish()
    }
}

/// Testo del 422 sul campo `webrtc` (spec 12 §8.2 e §20).
pub const WEBRTC_NOT_ALLOWED: &str =
    "Una postazione condivisa o un interno con lettere non può avere il telefono nel browser.";

/// Lunghezza della password del dispositivo WebRTC.
const WEB_PASSWORD_LEN: usize = 32;

/// L'interno può avere il telefono nel browser (spec 12 §8.2): numero di
/// sole cifre e non postazione condivisa. Non guarda il campo `webrtc`.
pub fn web_allowed(ext: &Extension) -> bool {
    web_allowed_parts(&ext.number, ext.hot_desk)
}

fn web_allowed_parts(number: &str, hot_desk: bool) -> bool {
    is_numeric_number(number) && !hot_desk
}

/// Il telefono nel browser dell'interno è acceso e utilizzabile (spec 12
/// §9.3): campo presente, [`web_allowed`] e password di 32 caratteri
/// `[A-Za-z0-9]`. Un valore diverso letto da MongoDB vale spento.
pub fn web_active(ext: &Extension) -> bool {
    web_device_active(&ext.number, ext.hot_desk, ext.webrtc.as_ref())
}

/// [`web_active`] sui soli campi che la regola legge, per chi proietta il
/// documento dell'interno (la panoramica della Web CTI, spec 12 §13.10).
pub fn web_device_active(number: &str, hot_desk: bool, device: Option<&WebRtcDevice>) -> bool {
    web_allowed_parts(number, hot_desk)
        && device.is_some_and(|device| {
            device.password.len() == WEB_PASSWORD_LEN
                && device.password.bytes().all(|b| b.is_ascii_alphanumeric())
        })
}

/// Password nuova del dispositivo WebRTC: 32 caratteri `[A-Za-z0-9]`
/// dal generatore del sistema (Ruling P1 del pezzo 12a: la password SIP del
/// telefono contiene `-` e `_`, che [`web_active`] rifiuta).
pub fn generate_web_password() -> String {
    rand::rngs::OsRng
        .sample_iter(&rand::distributions::Alphanumeric)
        .take(WEB_PASSWORD_LEN)
        .map(char::from)
        .collect()
}

// Mai la password SIP nei log; l'hash del PIN non compare.
impl std::fmt::Debug for Extension {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Extension")
            .field("number", &self.number)
            .field("display_name", &self.display_name)
            .field("sip_username", &self.sip_username)
            .field("sip_password", &"********")
            .field("outbound_caller_id", &self.outbound_caller_id)
            .field("class_of_service", &self.class_of_service)
            .field("max_devices", &self.max_devices)
            .field("mobile", &self.mobile)
            .field("hot_desk", &self.hot_desk)
            .field("occupant", &self.occupant)
            .field("follow_me", &self.follow_me)
            .field("can_record_sounds", &self.can_record_sounds)
            .field("vm_on_no_answer", &self.vm_on_no_answer)
            .field("vm_on_busy", &self.vm_on_busy)
            .field("vm_on_unavailable", &self.vm_on_unavailable)
            .field("vm_ring_s", &self.vm_ring_s)
            .field("record_mode", &self.record_mode)
            .field("record_on_demand", &self.record_on_demand)
            .field("allowed_networks", &self.allowed_networks)
            .field("user_id", &self.user_id)
            .field("webrtc", &self.webrtc)
            .field("created_at", &self.created_at)
            .finish_non_exhaustive()
    }
}

impl Extension {
    /// Le opzioni della casella vocale dell'interno.
    pub fn voicemail_fallbacks(&self) -> VoicemailFallbacks {
        VoicemailFallbacks {
            on_no_answer: self.vm_on_no_answer,
            on_busy: self.vm_on_busy,
            on_unavailable: self.vm_on_unavailable,
            ring_seconds: self.vm_ring_s,
        }
    }

    /// Elementi citati che ne bloccano la cancellazione: la classe di
    /// servizio e i passi del follow-me.
    pub fn references(&self) -> Vec<Ref> {
        self.class_of_service
            .iter()
            .cloned()
            .map(Ref::Class)
            .chain(self.follow_me.iter().flat_map(FollowMe::references))
            .collect()
    }
}

/// Hash del PIN come lo calcola `${SHA1(slug:numero:pin)}` di Asterisk:
/// SHA-1 del testo UTF-8, in esadecimale minuscolo.
pub fn pin_hash(slug: &str, number: &str, pin: &str) -> String {
    let digest = Sha1::digest(format!("{slug}:{number}:{pin}").as_bytes());
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// `true` se il numero dell'interno ha solo cifre: da un telefono si
/// digitano cifre, quindi PIN e postazioni valgono solo per questi interni.
pub fn is_numeric_number(number: &str) -> bool {
    !number.is_empty() && number.chars().all(|c| c.is_ascii_digit())
}

fn ensure_numeric(number: &str, what: &str) -> Result<(), TelephonyError> {
    if is_numeric_number(number) {
        Ok(())
    } else {
        Err(TelephonyError::InvalidValue(format!(
            "{what}: solo per interni con un numero di sole cifre"
        )))
    }
}

/// Messaggio del 422 per una cifratura con il TLS della piattaforma spento.
pub const ENCRYPTION_OFF_MESSAGE: &str = "Il SIP cifrato non è attivo sulla piattaforma";

/// Regole della cifratura di un interno (spec §9.4): `preferita` e
/// `obbligatoria` chiedono il TLS della piattaforma acceso e nessun telefono
/// dell'interno di un modello senza SIP cifrato (`phones_without_tls`).
pub fn check_encryption(
    encryption: Encryption,
    tls_enabled: bool,
    phones_without_tls: &[crate::provisioning::Mac],
) -> Result<(), TelephonyError> {
    if !encryption.requires_tls() {
        return Ok(());
    }
    if !tls_enabled {
        return Err(TelephonyError::InvalidValue(
            ENCRYPTION_OFF_MESSAGE.to_string(),
        ));
    }
    if let Some(mac) = phones_without_tls.first() {
        return Err(TelephonyError::InvalidValue(format!(
            "Il telefono {} non supporta il SIP cifrato",
            mac.display()
        )));
    }
    Ok(())
}

/// Imposta la cifratura dell'interno; `None` tiene il valore salvato.
/// `false` se l'interno non esiste. 422 (`InvalidValue`) secondo
/// [`check_encryption`]; i telefoni dell'interno di un modello senza
/// `secure_sip` si cercano qui.
pub async fn set_extension_encryption(
    db: &Database,
    number: &str,
    encryption: Option<Encryption>,
    tls_enabled: bool,
) -> Result<bool, TelephonyError> {
    let Some(extension) = find_extension(db, number).await? else {
        return Ok(false);
    };
    let Some(encryption) = encryption else {
        return Ok(true);
    };
    if encryption == extension.encryption {
        return Ok(true);
    }
    let without: Vec<crate::provisioning::Mac> =
        crate::provisioning::phones_of_extension(db, number)
            .await?
            .into_iter()
            .filter(|phone| {
                !crate::provisioning::find_model(phone.vendor, &phone.model)
                    .is_some_and(|model| model.secure_sip)
            })
            .map(|phone| phone.mac)
            .collect();
    check_encryption(encryption, tls_enabled, &without)?;
    let value = mongodb::bson::to_bson(&encryption)
        .map_err(|error| TelephonyError::InvalidValue(error.to_string()))?;
    let result = db
        .collection::<Extension>(EXTENSIONS_COLLECTION)
        .update_one(
            doc! { "_id": number },
            doc! { "$set": { "encryption": value } },
        )
        .await?;
    Ok(result.matched_count > 0)
}

/// Regole sui campi avanzati dell'interno (spec, Fase 2): dispositivi 1-5;
/// cellulare con numero valido, solo insieme ai telefoni (il «dopo» è un
/// follow-me); una postazione ha un solo dispositivo, nessun PIN, nessun
/// cellulare e nessun follow-me. PIN e postazione solo per interni con un
/// numero di sole cifre.
pub fn validate_extension_options(extension: &Extension) -> Result<(), TelephonyError> {
    if let Some(class) = &extension.class_of_service {
        validate_name(class)?;
    }
    if !MAX_DEVICES_RANGE.contains(&extension.max_devices) {
        return Err(TelephonyError::InvalidValue(format!(
            "dispositivi: da {} a {}",
            MAX_DEVICES_RANGE.start(),
            MAX_DEVICES_RANGE.end()
        )));
    }
    if let Some(mobile) = &extension.mobile {
        validate_mobile_number(&mobile.number)?;
        if let MobileMode::After { .. } = mobile.mode {
            // Il testo per chi usa pannello, TUI e REST è uno solo,
            // `yggdrasil_ui::server::INVALID_MOBILE_DELAY`.
            return Err(TelephonyError::InvalidValue(
                "cellulare «dopo» non più ammesso: è un follow-me (migrazione 8)".to_string(),
            ));
        }
    }
    if let Some(occupant) = &extension.occupant {
        validate_identifier(occupant)?;
    }
    if extension.pin_hash.is_some() {
        ensure_numeric(&extension.number, "PIN")?;
    }
    if extension.hot_desk {
        ensure_numeric(&extension.number, "postazione condivisa")?;
        let conflict = if extension.pin_hash.is_some() {
            Some("ha un PIN")
        } else if extension.mobile.is_some() {
            Some("ha un cellulare")
        } else if extension.follow_me.is_some() {
            Some("ha un follow-me")
        } else if extension.max_devices != 1 {
            Some("ha più di un dispositivo")
        } else {
            None
        };
        if let Some(reason) = conflict {
            return Err(TelephonyError::InvalidValue(format!(
                "una postazione condivisa non può avere altro che un dispositivo, senza PIN, cellulare né follow-me: {reason}"
            )));
        }
    }
    Ok(())
}

pub(crate) fn generate_sip_password() -> String {
    yggdrasil_tools::random_token(24)
}

pub async fn create_extension(
    db: &Database,
    number: &str,
    display_name: &str,
    tenant_slug: &str,
) -> Result<Extension, TelephonyError> {
    create_extension_with_caller_id(db, number, display_name, tenant_slug, None).await
}

/// Come `create_extension`, con il numero presentato in uscita. Il CallerID
/// è validato prima di scrivere: se non è valido l'interno non è creato.
pub async fn create_extension_with_caller_id(
    db: &Database,
    number: &str,
    display_name: &str,
    tenant_slug: &str,
    outbound_caller_id: Option<&str>,
) -> Result<Extension, TelephonyError> {
    // `new` è riservato (pagina di creazione della UI), come per i trunk.
    validate_name(number)?;
    if let Some(caller_id) = outbound_caller_id {
        validate_caller_id(caller_id)?;
    }
    // Interni, code, IVR e ring group condividono il context dialplan
    // `tenant-{slug}`: lo stesso numero in due di loro produrrebbe due
    // `exten` e Asterisk terrebbe solo il primo, in silenzio.
    if crate::references::number_taken(db, number).await?.is_some() {
        return Err(TelephonyError::AlreadyExists);
    }
    let extension = Extension {
        number: number.to_string(),
        display_name: display_name.to_string(),
        sip_username: format!("{tenant_slug}-{number}"),
        sip_password: generate_sip_password(),
        outbound_caller_id: outbound_caller_id.map(str::to_string),
        class_of_service: None,
        max_devices: default_max_devices(),
        mobile: None,
        hot_desk: false,
        pin_hash: None,
        occupant: None,
        follow_me: None,
        can_record_sounds: false,
        vm_on_no_answer: true,
        vm_on_busy: true,
        vm_on_unavailable: true,
        vm_ring_s: VOICEMAIL_RING_DEFAULT_S,
        record_mode: ExtensionRecordMode::None,
        record_on_demand: false,
        allowed_networks: Vec::new(),
        encryption: Encryption::Nessuna,
        user_id: None,
        webrtc: None,
        created_at: DateTime::now(),
    };
    db.collection::<Extension>(EXTENSIONS_COLLECTION)
        .insert_one(extension.clone())
        .await
        .map_err(|error| {
            if is_duplicate_key_error(&error) {
                TelephonyError::AlreadyExists
            } else {
                TelephonyError::Db(error)
            }
        })?;
    Ok(extension)
}

pub async fn find_extension(
    db: &Database,
    number: &str,
) -> Result<Option<Extension>, TelephonyError> {
    Ok(db
        .collection::<Extension>(EXTENSIONS_COLLECTION)
        .find_one(doc! { "_id": number })
        .await?)
}

pub async fn list_extensions(db: &Database) -> Result<Vec<Extension>, TelephonyError> {
    // Ordine stabile: la generazione della configurazione non dipende
    // dall\'ordine naturale di MongoDB (che un ripristino cambia).
    Ok(collect_sorted(
        &db.collection::<Extension>(EXTENSIONS_COLLECTION),
        doc! {},
        doc! { "_id": 1 },
    )
    .await?)
}

pub async fn update_extension(
    db: &Database,
    number: &str,
    display_name: &str,
) -> Result<bool, TelephonyError> {
    let result = db
        .collection::<Extension>(EXTENSIONS_COLLECTION)
        .update_one(
            doc! { "_id": number },
            doc! { "$set": { "display_name": display_name } },
        )
        .await?;
    Ok(result.matched_count > 0)
}

/// Imposta (o toglie, con `None`) il numero presentato in uscita
/// dall'interno. `false` se l'interno non esiste.
pub async fn set_outbound_caller_id(
    db: &Database,
    number: &str,
    caller_id: Option<&str>,
) -> Result<bool, TelephonyError> {
    if let Some(caller_id) = caller_id {
        validate_caller_id(caller_id)?;
    }
    let result = db
        .collection::<Extension>(EXTENSIONS_COLLECTION)
        .update_one(
            doc! { "_id": number },
            doc! { "$set": { "outbound_caller_id": caller_id } },
        )
        .await?;
    Ok(result.matched_count > 0)
}

/// Cancella l'interno, lo toglie da operatori fissi e autorizzati delle code
/// e cancella le copie delle code in cui è entrato. `Conflict` se
/// è la destinazione di una rotta in entrata: il dialplan generato
/// punterebbe a un interno inesistente; `InUse` se è la destinazione di un
/// IVR, di un ring group, dell'uscita di una coda o un passo del follow-me
/// di un altro interno ([`crate::references::destination_users`]) o se ha
/// telefoni dell'inventario (`"phone 80:5e:c0:aa:16:01"`). Essere
/// membro di un ring group o operatore (fisso o autorizzato) di una coda
/// non blocca.
pub async fn delete_extension(db: &Database, number: &str) -> Result<bool, TelephonyError> {
    if crate::route::destination_in_use(db, crate::route::DestinationKind::Extension, number)
        .await?
    {
        return Err(TelephonyError::Conflict(format!(
            "l'interno '{number}' è la destinazione di una rotta in entrata"
        )));
    }
    let mut users = crate::references::destination_users(
        db,
        &crate::references::Ref::Extension(number.to_string()),
    )
    .await?;
    // La casella vocale dell'interno, se è la destinazione di qualcuno.
    users.extend(
        crate::references::destination_users(
            db,
            &crate::references::Ref::Voicemail(number.to_string()),
        )
        .await?,
    );
    // I telefoni dell'inventario con l'interno sulla linea 1 o su una linea in più.
    users.extend(
        crate::provisioning::phones_of_extension(db, number)
            .await?
            .iter()
            .map(|phone| Ref::Phone(phone.mac.display()).to_string()),
    );
    users.sort();
    users.dedup();
    if !users.is_empty() {
        return Err(TelephonyError::InUse(users));
    }
    let result = db
        .collection::<Extension>(EXTENSIONS_COLLECTION)
        .delete_one(doc! { "_id": number })
        .await?;
    // Il filtro segretaria segue il suo interno.
    crate::secretary_filter::delete_filter(db, number).await?;
    // La casella segue il suo interno (i messaggi li sposta chi gestisce lo spool).
    crate::voicemail::delete_box(db, number).await?;
    db.collection::<crate::queue::Queue>(crate::queue::QUEUES_COLLECTION)
        .update_many(
            doc! { "$or": [{ "members": number }, { "dynamic_agents": number }] },
            doc! { "$pull": { "members": number, "dynamic_agents": number } },
        )
        .await?;
    db.collection::<crate::queue::QueueAgentCopy>(crate::queue::QUEUE_AGENTS_COLLECTION)
        .delete_many(doc! { "extension": number })
        .await?;
    // Un nuovo interno con lo stesso numero non eredita l'accesso agli
    // attuatori.
    db.collection::<crate::actuator::Actuator>(crate::actuator::ACTUATORS_COLLECTION)
        .update_many(
            doc! { "allowed_extensions": number },
            doc! { "$pull": { "allowed_extensions": number } },
        )
        .await?;
    Ok(result.deleted_count > 0)
}

/// Sostituisce la password SIP dell'interno con una nuova, generata come in
/// creazione; username, nome e CallerID restano invariati. Con il telefono
/// nel browser acceso rigenera anche la sua password (spec 12 §8.3).
/// Restituisce l'interno aggiornato (con la nuova password, da mostrare una
/// sola volta). `NotFound` se l'interno non esiste.
pub async fn regenerate_sip_password(
    db: &Database,
    number: &str,
) -> Result<Extension, TelephonyError> {
    let mut extension = db
        .collection::<Extension>(EXTENSIONS_COLLECTION)
        .find_one_and_update(
            doc! { "_id": number },
            doc! { "$set": { "sip_password": generate_sip_password() } },
        )
        .return_document(ReturnDocument::After)
        .await?
        .ok_or_else(|| TelephonyError::NotFound(format!("l'interno '{number}' non esiste")))?;
    if let Some(password) = rotate_web_password(db, number).await? {
        extension.webrtc = Some(WebRtcDevice { password });
    }
    Ok(extension)
}

/// Accende (`true`) o spegne il telefono nel browser dell'interno (spec 12
/// §8.1-§8.3). All'accensione la password è nuova ([`generate_web_password`]);
/// un interno già acceso resta com'è; allo spegnimento il campo sparisce.
/// Restituisce `None` se l'interno non esiste, altrimenti se il campo è
/// cambiato. Accendere un interno che non lo può avere ([`web_allowed`]) è
/// `InvalidValue` con [`WEBRTC_NOT_ALLOWED`]: il filtro della scrittura
/// ripete la regola, così una postazione arrivata nel frattempo non resta
/// accesa.
pub async fn set_webrtc(
    db: &Database,
    number: &str,
    enabled: bool,
) -> Result<Option<bool>, TelephonyError> {
    let extensions = db.collection::<Extension>(EXTENSIONS_COLLECTION);
    if !enabled {
        let result = extensions
            .update_one(doc! { "_id": number }, doc! { "$unset": { "webrtc": "" } })
            .await?;
        return Ok((result.matched_count > 0).then_some(result.modified_count > 0));
    }
    if !is_numeric_number(number) {
        return Err(TelephonyError::InvalidValue(WEBRTC_NOT_ALLOWED.to_string()));
    }
    let device = mongodb::bson::to_bson(&WebRtcDevice {
        password: generate_web_password(),
    })
    .map_err(|error| TelephonyError::InvalidValue(error.to_string()))?;
    let result = extensions
        .update_one(
            doc! {
                "_id": number,
                "webrtc": { "$exists": false },
                "hot_desk": { "$ne": true },
            },
            doc! { "$set": { "webrtc": device } },
        )
        .await?;
    if result.matched_count > 0 {
        return Ok(Some(true));
    }
    match find_extension(db, number).await? {
        None => Ok(None),
        Some(current) if current.webrtc.is_some() && web_allowed(&current) => Ok(Some(false)),
        Some(_) => Err(TelephonyError::InvalidValue(WEBRTC_NOT_ALLOWED.to_string())),
    }
}

/// Nuova password del telefono nel browser dell'interno, se è acceso (spec
/// 12 §8.3: cambio del legame utente-interno, «Rigenera password SIP»).
/// Restituisce la password nuova, `None` se il campo è spento o l'interno
/// non esiste.
pub async fn rotate_web_password(
    db: &Database,
    number: &str,
) -> Result<Option<String>, TelephonyError> {
    let password = generate_web_password();
    let result = db
        .collection::<Extension>(EXTENSIONS_COLLECTION)
        .update_one(
            doc! { "_id": number, "webrtc": { "$exists": true } },
            doc! { "$set": { "webrtc.password": &password } },
        )
        .await?;
    Ok((result.matched_count > 0).then_some(password))
}

/// Aggiorna classe di servizio, dispositivi, cellulare e postazione
/// condivisa. Le regole di [`validate_extension_options`] valgono sul
/// risultato (PIN compreso: con un PIN impostato `hot_desk` è rifiutato).
/// `ExtensionFull` se i dispositivi scendono sotto i telefoni dell'inventario
/// assegnati all'interno (linea 1 o linee in più: ogni linea conta).
/// `NotFound` se la classe citata non esiste, `false` se l'interno non
/// esiste, `Modified` se il PIN è cambiato fra lettura e scrittura. Se
/// l'interno smette di essere postazione l'occupante è azzerato.
pub async fn set_extension_options(
    db: &Database,
    number: &str,
    class_of_service: Option<&str>,
    max_devices: u8,
    mobile: Option<&MobileForward>,
    hot_desk: bool,
) -> Result<bool, TelephonyError> {
    let Some(mut extension) = find_extension(db, number).await? else {
        return Ok(false);
    };
    extension.class_of_service = class_of_service.map(str::to_string);
    extension.max_devices = max_devices;
    extension.mobile = mobile.cloned();
    extension.hot_desk = hot_desk;
    validate_extension_options(&extension)?;
    // Non sotto il numero di telefoni dell'inventario già assegnati.
    // Gara accettata (Ruling del piano): il conteggio precede la scrittura
    // senza atomicità, come in `provisioning::store::ensure_room`; un
    // telefono assegnato nel frattempo può lasciare l'interno oltre il
    // limite di uno. Asterisk limita comunque i contatti con `max_contacts`.
    let phones = crate::provisioning::phones_of_extension(db, number)
        .await?
        .len();
    if phones > usize::from(max_devices) {
        return Err(TelephonyError::ExtensionFull(
            crate::provisioning::full_message(number, phones, max_devices),
        ));
    }
    if let Some(class) = class_of_service
        && crate::class_of_service::find_class_of_service(db, class)
            .await?
            .is_none()
    {
        return Err(TelephonyError::NotFound(format!(
            "la classe di servizio '{class}' non esiste"
        )));
    }
    let mobile_bson = mongodb::bson::to_bson(&extension.mobile)
        .map_err(|error| TelephonyError::InvalidValue(error.to_string()))?;
    let mut set = doc! {
        "class_of_service": class_of_service,
        "max_devices": i32::from(max_devices),
        "mobile": mobile_bson,
        "hot_desk": hot_desk,
    };
    if !hot_desk {
        set.insert("occupant", mongodb::bson::Bson::Null);
    }
    // Il filtro sul PIN letto garantisce che la regola postazione/PIN valga
    // anche se un altro processo lo imposta nel frattempo (`null` combacia
    // anche con il campo assente).
    let result = db
        .collection::<Extension>(EXTENSIONS_COLLECTION)
        .update_one(
            doc! { "_id": number, "pin_hash": extension.pin_hash.as_deref() },
            doc! { "$set": set },
        )
        .await?;
    if result.matched_count > 0 {
        Ok(true)
    } else if find_extension(db, number).await?.is_some() {
        Err(TelephonyError::Modified)
    } else {
        Ok(false)
    }
}

/// Imposta il PIN di accesso: conserva solo l'hash (`slug` è lo slug del
/// tenant). Una postazione condivisa non ha PIN: `Conflict`. `false` se
/// l'interno non esiste. `InvalidValue` se il numero non è di sole cifre
/// (da telefono si digitano cifre), anche se l'interno non esiste. Il PIN
/// in chiaro non esce da questa funzione.
pub async fn set_extension_pin(
    db: &Database,
    slug: &str,
    number: &str,
    pin: &str,
) -> Result<bool, TelephonyError> {
    validate_pin(pin)?;
    ensure_numeric(number, "PIN")?;
    let result = db
        .collection::<Extension>(EXTENSIONS_COLLECTION)
        .update_one(
            doc! { "_id": number, "hot_desk": { "$ne": true } },
            doc! { "$set": { "pin_hash": pin_hash(slug, number, pin) } },
        )
        .await?;
    if result.matched_count > 0 {
        return Ok(true);
    }
    match find_extension(db, number).await? {
        Some(_) => Err(TelephonyError::Conflict(format!(
            "l'interno '{number}' è una postazione condivisa: non può avere un PIN"
        ))),
        None => Ok(false),
    }
}

/// Toglie il PIN: l'interno non può più accedere a una postazione. `false`
/// se l'interno non esiste.
pub async fn clear_extension_pin(db: &Database, number: &str) -> Result<bool, TelephonyError> {
    let result = db
        .collection::<Extension>(EXTENSIONS_COLLECTION)
        .update_one(
            doc! { "_id": number },
            doc! { "$set": { "pin_hash": mongodb::bson::Bson::Null } },
        )
        .await?;
    Ok(result.matched_count > 0)
}

/// Quando squilla la casella vocale (se non risponde, se è occupato, se non
/// è registrato) e dopo quanti secondi di squillo. `InvalidValue` per uno
/// squillo fuori regola; `false` se l'interno non esiste.
pub async fn set_voicemail_fallbacks(
    db: &Database,
    number: &str,
    fallbacks: &VoicemailFallbacks,
) -> Result<bool, TelephonyError> {
    fallbacks.validate()?;
    let result = db
        .collection::<Extension>(EXTENSIONS_COLLECTION)
        .update_one(
            doc! { "_id": number },
            doc! { "$set": {
                "vm_on_no_answer": fallbacks.on_no_answer,
                "vm_on_busy": fallbacks.on_busy,
                "vm_on_unavailable": fallbacks.on_unavailable,
                "vm_ring_s": i64::from(fallbacks.ring_seconds),
            } },
        )
        .await?;
    Ok(result.matched_count > 0)
}

/// Cambia le opzioni di registrazione dell'interno: la regola e il permesso
/// del tasto `*1`. Un valore assente resta com'è. `false` se l'interno non
/// esiste.
pub async fn set_extension_record(
    db: &Database,
    number: &str,
    mode: Option<ExtensionRecordMode>,
    on_demand: Option<bool>,
) -> Result<bool, TelephonyError> {
    let mut set = doc! {};
    if let Some(mode) = mode {
        set.insert(
            "record_mode",
            mongodb::bson::to_bson(&mode)
                .map_err(|e| TelephonyError::InvalidValue(e.to_string()))?,
        );
    }
    if let Some(on_demand) = on_demand {
        set.insert("record_on_demand", on_demand);
    }
    if set.is_empty() {
        return Ok(find_extension(db, number).await?.is_some());
    }
    let result = db
        .collection::<Extension>(EXTENSIONS_COLLECTION)
        .update_one(doc! { "_id": number }, doc! { "$set": set })
        .await?;
    Ok(result.matched_count > 0)
}

/// Imposta le reti da cui l'interno può registrarsi (già validate e
/// normalizzate, vedi [`crate::validation::validate_allowed_networks`]);
/// vuoto: da qualsiasi indirizzo. `false` se l'interno non esiste.
pub async fn set_allowed_networks(
    db: &Database,
    number: &str,
    networks: &[String],
) -> Result<bool, TelephonyError> {
    let result = db
        .collection::<Extension>(EXTENSIONS_COLLECTION)
        .update_one(
            doc! { "_id": number },
            doc! { "$set": { "allowed_networks": networks } },
        )
        .await?;
    Ok(result.matched_count > 0)
}

/// Concede o toglie la registrazione degli audio dal telefono (`*77`).
/// `false` se l'interno non esiste.
pub async fn set_can_record_sounds(
    db: &Database,
    number: &str,
    allowed: bool,
) -> Result<bool, TelephonyError> {
    let result = db
        .collection::<Extension>(EXTENSIONS_COLLECTION)
        .update_one(
            doc! { "_id": number },
            doc! { "$set": { "can_record_sounds": allowed } },
        )
        .await?;
    Ok(result.matched_count > 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn legacy_document() -> mongodb::bson::Document {
        doc! {
            "_id": "100",
            "display_name": "Reception",
            "sip_username": "acme-100",
            "sip_password": "x",
            "created_at": DateTime::from_millis(0),
        }
    }

    #[test]
    fn extension_without_user_id_round_trips() {
        let extension: Extension = mongodb::bson::from_document(legacy_document()).unwrap();
        assert_eq!(extension.user_id, None);
        let back = mongodb::bson::to_document(&extension).unwrap();
        assert!(!back.contains_key("user_id"), "{back:?}");

        let mut linked = extension;
        linked.user_id = Some("u1".to_string());
        let document = mongodb::bson::to_document(&linked).unwrap();
        assert_eq!(document.get_str("user_id"), Ok("u1"));
        let read: Extension = mongodb::bson::from_document(document).unwrap();
        assert_eq!(read.user_id.as_deref(), Some("u1"));
    }

    const WEB_PASSWORD: &str = "Abcdefghijklmnopqrstuvwxyz012345";

    fn web_extension(number: &str, hot_desk: bool, password: &str) -> Extension {
        let mut extension: Extension = mongodb::bson::from_document(legacy_document()).unwrap();
        extension.number = number.to_string();
        extension.hot_desk = hot_desk;
        extension.webrtc = Some(WebRtcDevice {
            password: password.to_string(),
        });
        extension
    }

    #[test]
    fn webrtc_debug_redacted() {
        let device = WebRtcDevice {
            password: WEB_PASSWORD.to_string(),
        };
        let printed = format!("{device:?}");
        assert_eq!(printed, r#"WebRtcDevice { password: "***" }"#);
        let extension = web_extension("166", false, WEB_PASSWORD);
        let printed = format!("{extension:?}");
        assert!(!printed.contains(WEB_PASSWORD), "{printed}");
        assert!(printed.contains("webrtc"), "{printed}");
    }

    #[test]
    fn webrtc_serde_default() {
        let extension: Extension = mongodb::bson::from_document(legacy_document()).unwrap();
        assert_eq!(extension.webrtc, None);
        let back = mongodb::bson::to_document(&extension).unwrap();
        assert!(!back.contains_key("webrtc"), "{back:?}");

        let on = web_extension("166", false, WEB_PASSWORD);
        let document = mongodb::bson::to_document(&on).unwrap();
        assert_eq!(
            document.get_document("webrtc").unwrap().get_str("password"),
            Ok(WEB_PASSWORD)
        );
        let read: Extension = mongodb::bson::from_document(document).unwrap();
        assert_eq!(read.webrtc, on.webrtc);
    }

    #[test]
    fn web_allowed_rules() {
        assert!(web_allowed(&web_extension("166", false, WEB_PASSWORD)));
        assert!(!web_allowed(&web_extension("2a", false, WEB_PASSWORD)));
        assert!(!web_allowed(&web_extension("166", true, WEB_PASSWORD)));
        // Le regole non guardano il campo: vale anche a dispositivo spento.
        let mut off = web_extension("166", false, WEB_PASSWORD);
        off.webrtc = None;
        assert!(web_allowed(&off));
        assert_eq!(
            WEBRTC_NOT_ALLOWED,
            "Una postazione condivisa o un interno con lettere non può avere il telefono nel browser."
        );
    }

    #[test]
    fn web_active_rules() {
        assert!(web_active(&web_extension("166", false, WEB_PASSWORD)));
        let mut off = web_extension("166", false, WEB_PASSWORD);
        off.webrtc = None;
        assert!(!web_active(&off));
        assert!(!web_active(&web_extension("2a", false, WEB_PASSWORD)));
        assert!(!web_active(&web_extension("166", true, WEB_PASSWORD)));
        assert!(!web_active(&web_extension(
            "166",
            false,
            &WEB_PASSWORD[1..]
        )));
        assert!(!web_active(&web_extension(
            "166",
            false,
            "Abcdefghijklmnopqrstuvwxyz01234-"
        )));
        assert!(!web_active(&web_extension("166", false, "")));
        assert!(!web_active(&web_extension(
            "166",
            false,
            &format!("{WEB_PASSWORD}A")
        )));
        // La stessa regola sui soli campi.
        for (number, hot_desk, password) in [
            ("166", false, WEB_PASSWORD),
            ("2a", false, WEB_PASSWORD),
            ("166", true, WEB_PASSWORD),
            ("166", false, "corta"),
        ] {
            let ext = web_extension(number, hot_desk, password);
            assert_eq!(
                web_device_active(number, hot_desk, ext.webrtc.as_ref()),
                web_active(&ext),
                "{number} {hot_desk} {password}"
            );
        }
        assert!(!web_device_active("166", false, None));
    }

    #[test]
    fn web_password_shape() {
        let first = generate_web_password();
        let second = generate_web_password();
        assert_eq!(first.len(), 32);
        assert!(first.chars().all(|c| c.is_ascii_alphanumeric()), "{first}");
        assert_ne!(first, second);
        assert!(web_active(&web_extension("166", false, &first)));
    }
}
