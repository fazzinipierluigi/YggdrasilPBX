//! Protocollo del canale locale: un messaggio JSON per riga (`\n` finale).

use std::fmt;
use std::io;
use std::path::PathBuf;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWrite, AsyncWriteExt};

use yggdrasil_ui::contacts::{CallerNameMode, ImportMode};
use yggdrasil_ui::server::{
    AccessView, ApplicationInput, ApplicationUpdateInput, BackupSettingsView, CdrQuery, ClassInput,
    DetectionSettings, DirectoryForm, ExtensionInput, ExtensionSettingsInput, InboundRouteInput,
    KeyRow, KeysForm, NetworkInput, NewPersonalTokenInput, NewSecretInput, OutboundRouteInput,
    PathViewChoice, PhoneForm, Pin, PlatformProvisioningForm, PlatformTrunkTarget,
    ProvisioningForm, QueueInput, RoleInput, ScheduleInput, SecretUpdateInput, TenantSettingsForm,
    TokenInput, TrunkInput, UserInput, UserUpdateInput, WebhookInput, WebhookNetworkRow,
    WebhookUpdateInput,
};
pub use yggdrasil_ui::server::{ManageError, Permissions};
use yggdrasil_wire::actuators::ActuatorPatchInput;
use yggdrasil_wire::dynamic_routes::{DynamicRouteInput, DynamicRoutePatchInput};
use yggdrasil_wire::scripts::{ScriptInput, ScriptPatchInput};
use yggdrasil_wire::voicemail::Folder;

/// Versione del protocollo, scambiata nel primo messaggio.
pub const PROTOCOL_VERSION: u32 = 1;
/// Lunghezza massima di un messaggio (senza il `\n` finale).
pub const MAX_FRAME: usize = 1024 * 1024;

/// Messaggio del `Bye` con cui il servizio chiude la connessione di un
/// utente che non è root né l'utente del servizio (credenziali del peer):
/// il client lo tratta come un permesso negato sul socket.
pub const PEER_DENIED: &str = "Serve root o l'utente yggdrasil";

/// Percorsi dei file di log mostrati dalla TUI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogPaths {
    pub yggdrasil: PathBuf,
    pub asterisk: PathBuf,
}

#[derive(Debug, thiserror::Error)]
pub enum FrameError {
    #[error("messaggio oltre il limite di {MAX_FRAME} byte")]
    TooLong,
    /// JSON non valido o non conforme al protocollo. Nessun dettaglio di
    /// serde: il testo del suo errore può riportare i valori ricevuti (per
    /// esempio una password).
    #[error("messaggio malformato")]
    Malformed,
    #[error("errore di I/O: {0}")]
    Io(#[from] io::Error),
}

/// Legge un messaggio; `None` a fine flusso. Dopo `TooLong` il flusso non è
/// più allineato: chi chiama deve chiudere la connessione.
pub async fn read_frame<R, T>(r: &mut R) -> Result<Option<T>, FrameError>
where
    R: AsyncBufRead + Unpin,
    T: DeserializeOwned,
{
    let mut buf: Vec<u8> = Vec::new();
    loop {
        let available = r.fill_buf().await?;
        if available.is_empty() {
            if buf.is_empty() {
                return Ok(None);
            }
            break;
        }
        match available.iter().position(|b| *b == b'\n') {
            Some(pos) => {
                if buf.len() + pos > MAX_FRAME {
                    return Err(FrameError::TooLong);
                }
                buf.extend_from_slice(&available[..pos]);
                r.consume(pos + 1);
                break;
            }
            None => {
                let len = available.len();
                if buf.len() + len > MAX_FRAME {
                    return Err(FrameError::TooLong);
                }
                buf.extend_from_slice(available);
                r.consume(len);
            }
        }
    }
    serde_json::from_slice(&buf)
        .map(Some)
        .map_err(|_| FrameError::Malformed)
}

/// Scrive un messaggio seguito da `\n` e svuota il buffer.
pub async fn write_frame<W, T>(w: &mut W, msg: &T) -> Result<(), FrameError>
where
    W: AsyncWrite + Unpin,
    T: Serialize,
{
    let mut data = serde_json::to_vec(msg).map_err(|_| FrameError::Malformed)?;
    if data.len() > MAX_FRAME {
        return Err(FrameError::TooLong);
    }
    data.push(b'\n');
    w.write_all(&data).await?;
    w.flush().await?;
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ServiceMode {
    Normal,
    Setup,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum LogKind {
    Yggdrasil,
    Asterisk,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Identity {
    Platform {
        username: String,
    },
    Tenant {
        tenant: String,
        username: String,
        permissions: Permissions,
        /// Sessione limitata: la password è temporanea e l'unica
        /// operazione ammessa è il suo cambio.
        #[serde(default)]
        must_change_password: bool,
    },
}

/// Password di un'operazione: viaggia come stringa nel JSON verso il
/// servizio, mai nel `Debug` (quello di `Op` e dei messaggi) né nel log.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Secret(pub String);

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("\"<oscurato>\"")
    }
}

/// Operazione richiesta dalla TUI. Le varianti del tenant non portano il
/// tenant: lo mette il server dalla sessione.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Op {
    TenantSystemStatus,
    PlatformSystemStatus,
    AsteriskStart,
    AsteriskStop,
    ExtensionsList,
    ExtensionGet {
        number: String,
    },
    ExtensionBlockers {
        number: String,
    },
    ExtensionCreate {
        input: ExtensionInput,
    },
    ExtensionUpdate {
        input: ExtensionInput,
    },
    ExtensionDelete {
        number: String,
    },
    ExtensionRegeneratePassword {
        number: String,
    },
    /// Classi e interni da proporre nel modulo completo dell'interno.
    ExtensionFormOptions,
    /// Modulo completo dell'interno: dati, classe, dispositivi, cellulare
    /// e postazione condivisa.
    ExtensionSave {
        input: Box<ExtensionSettingsInput>,
    },
    /// `Pin` oscura il valore nel `Debug` (e quindi nel log).
    ExtensionSetPin {
        number: String,
        pin: Pin,
    },
    ExtensionClearPin {
        number: String,
    },
    /// Utenti che si possono legare a un interno (`[LinkableUserView]`):
    /// `Extensions: Scrittura`, come `GET /extensions/linkable-users`.
    ExtensionLinkableUsers,
    /// Lega (`Some`) o scollega (`None`) l'utente dell'interno `number`
    /// (Fase 3, pezzo 7). Risposta: `null`. Stessi permessi, codici e
    /// messaggi di `PUT /extensions/{n}/user`.
    ExtensionLinkSet {
        number: String,
        user_id: Option<String>,
    },
    /// Salva il modulo dell'interno (`save`: `ExtensionSave`, anche dentro un
    /// `RecordedSave`) e poi il suo legame con l'utente, se è diverso da
    /// quello attuale. Se `save` fallisce il legame resta com'è.
    ExtensionSaveLinked {
        save: Box<Op>,
        number: String,
        user_id: Option<String>,
    },
    /// Fa entrare `user` nella postazione `desk` (senza PIN).
    DeskLogin {
        desk: String,
        user: String,
    },
    DeskLogout {
        desk: String,
    },
    ClassesList,
    ClassGet {
        name: String,
    },
    ClassRouteOptions,
    ClassCreate {
        input: ClassInput,
    },
    ClassUpdate {
        input: ClassInput,
    },
    ClassDelete {
        name: String,
    },
    QueuesList,
    QueueGet {
        number: String,
    },
    QueueBlockers {
        number: String,
    },
    QueueMemberOptions,
    QueueCreate {
        input: QueueInput,
    },
    QueueUpdate {
        input: QueueInput,
    },
    QueueDelete {
        number: String,
    },
    TrunksList,
    TrunkGet {
        name: String,
    },
    TrunkBlockers {
        name: String,
    },
    TrunkCreate {
        input: TrunkInput,
    },
    TrunkUpdate {
        input: TrunkInput,
    },
    TrunkDelete {
        name: String,
    },
    TrunkRequestApproval {
        name: String,
    },
    /// Listino e limite di chiamate del trunk.
    TrunkPricing {
        name: String,
    },
    /// `tariff`: JSON delle righe del listino (vuoto: nessun listino).
    TrunkTariffSet {
        name: String,
        tariff: String,
    },
    /// `max_channels`: vuoto per nessun limite.
    TrunkLimitSet {
        name: String,
        max_channels: String,
    },
    SchedulesList,
    ScheduleGet {
        name: String,
    },
    /// Quando vale l'orario nei prossimi giorni.
    SchedulePreview {
        name: String,
    },
    ScheduleCreate {
        input: ScheduleInput,
    },
    ScheduleUpdate {
        input: ScheduleInput,
    },
    ScheduleDelete {
        name: String,
    },
    /// Orario `name` con le festività nazionali italiane.
    ScheduleCreateHolidays {
        name: String,
    },
    OutboundRoutesList,
    OutboundRouteGet {
        name: String,
    },
    OutboundRouteOptions,
    OutboundRouteCreate {
        input: OutboundRouteInput,
    },
    OutboundRouteUpdate {
        input: OutboundRouteInput,
    },
    OutboundRouteDelete {
        name: String,
    },
    OutboundRouteMove {
        name: String,
        direction: String,
    },
    InboundRoutesList,
    InboundRouteGet {
        name: String,
    },
    InboundRouteOptions,
    InboundRouteCreate {
        input: InboundRouteInput,
    },
    InboundRouteUpdate {
        input: InboundRouteInput,
    },
    InboundRouteDelete {
        name: String,
    },
    InboundRouteRules {
        name: String,
    },
    /// `rules`: JSON delle regole, al posto di quelle salvate.
    InboundRulesSet {
        name: String,
        rules: String,
    },
    /// `rules`: JSON delle regole salvate nel nuovo ordine.
    InboundRulesReorder {
        name: String,
        rules: String,
    },
    OutboundRouteRules {
        name: String,
    },
    OutboundRulesSet {
        name: String,
        rules: String,
    },
    OutboundRulesReorder {
        name: String,
        rules: String,
    },
    /// Gruppo «altrimenti» intero: trunk in ordine separati da virgole e
    /// strategia.
    OutboundFallbackSet {
        name: String,
        trunks: String,
        strategy: String,
    },
    ActiveCallsList,
    PlatformActiveCalls,
    TenantDashboardCounts,
    PlatformDashboardCounts,
    PlatformIpTrunks,
    PlatformTrunkApprove {
        target: PlatformTrunkTarget,
    },
    PlatformTrunkReject {
        target: PlatformTrunkTarget,
        reason: String,
    },
    PlatformTrunkRevoke {
        target: PlatformTrunkTarget,
        reason: String,
    },
    /// Reti, zone implicite e accesso ai servizi (sicurezza di piattaforma).
    PlatformSecurityNetworks,
    PlatformSecurityNetworkAdd {
        entry: NetworkInput,
    },
    /// La rete in forma normalizzata (CIDR).
    PlatformSecurityNetworkRemove {
        network: String,
    },
    PlatformSecurityAccessSet {
        access: AccessView,
    },
    /// Blocchi attivi; con `history` anche lo storico dei 30 giorni.
    PlatformSecurityBans {
        history: bool,
    },
    PlatformSecurityBanAdd {
        ip: String,
        duration_s: u64,
        /// `sip`, `web` o `tutti`.
        scope: String,
    },
    PlatformSecurityBanRemove {
        id: String,
    },
    PlatformSecurityEvents,
    PlatformSecuritySettingsSet {
        input: DetectionSettings,
    },
    PlatformSecurityCheck,
    /// Stato dei backup: impostazioni, ultimo esito, prossimo backup ed
    /// elenco dei file. Nella TUI niente download e niente chiave di
    /// recupero (§8.4 della spec del backup).
    PlatformBackupStatus,
    PlatformBackupSettingsSet {
        input: BackupSettingsView,
    },
    /// Backup manuale in background: risponde con il nome del file.
    PlatformBackupRun,
    PlatformBackupDelete {
        name: String,
    },
    /// Ripristino a caldo di `tenant` dal backup `name` (lo slug è già
    /// confermato nella TUI).
    PlatformBackupRestore {
        name: String,
        tenant: String,
    },
    /// Stato del SIP cifrato della piattaforma (`SipTlsView`).
    SipTlsGet,
    /// Accende o spegne il SIP cifrato. Lo spegnimento riavvia Asterisk e
    /// vuole `restart: true`, che la TUI manda dopo la conferma.
    SipTlsSet {
        enabled: bool,
        #[serde(default)]
        restart: bool,
    },
    /// «Ricarica ora»: controlla la coppia del certificato e la applica.
    SipTlsReload,
    CdrSearch {
        query: CdrQuery,
    },
    CdrSetView {
        view: PathViewChoice,
    },
    TenantSettingsGet,
    TenantSettingsUpdate {
        input: TenantSettingsForm,
    },
    TenantTimezoneGet,
    TenantTimezoneSet {
        timezone: String,
    },
    SoundsList,
    SoundGet {
        name: String,
    },
    /// Voce da registrare dal telefono o da caricare dopo.
    SoundCreate {
        name: String,
        description: String,
        phone_code: String,
    },
    SoundUpdate {
        name: String,
        description: String,
        phone_code: String,
    },
    SoundDelete {
        name: String,
    },
    /// Importa nell'audio `name` il file `file` (solo il nome) dalla cartella
    /// di importazione del tenant: il file non viaggia nel canale.
    SoundUploadPath {
        name: String,
        file: String,
    },
    IvrsList,
    IvrGet {
        name: String,
    },
    IvrOptions,
    /// `payload`: JSON di `IvrForm`.
    IvrSave {
        creating: bool,
        payload: String,
    },
    IvrDelete {
        name: String,
    },
    RingGroupsList,
    RingGroupGet {
        name: String,
    },
    RingGroupOptions,
    /// `payload`: JSON di `RingGroupForm`.
    RingGroupSave {
        creating: bool,
        payload: String,
    },
    RingGroupDelete {
        name: String,
    },
    QueueAppGet {
        number: String,
    },
    QueueAppOptions,
    /// `payload`: JSON di `QueueAppForm`.
    QueueAppSave {
        number: String,
        payload: String,
    },
    QueueLive {
        number: String,
    },
    /// `action`: `login`, `logout`, `pause`, `resume`.
    QueueAgentAction {
        number: String,
        extension: String,
        action: String,
    },
    FollowMeGet {
        number: String,
    },
    FollowMeOptions,
    /// `payload`: JSON di `FollowMeForm`.
    FollowMeSave {
        number: String,
        payload: String,
    },
    FollowMeClear {
        number: String,
    },
    FollowMeSetActive {
        number: String,
        active: bool,
    },
    /// Interni del tenant con non disturbare e stato (Fase 4, pezzo 6).
    PresenceList,
    /// Presenza dell'interno; `null` per una postazione.
    PresenceGet {
        number: String,
    },
    PresenceSetDnd {
        number: String,
        dnd: bool,
    },
    /// `status`: `available`, `away`, `meeting`, `break`, `out_of_office`.
    PresenceSetStatus {
        number: String,
        status: String,
    },
    ParkingLotsList,
    ParkingLotGet {
        name: String,
    },
    ParkingLotOptions,
    /// `payload`: JSON di `ParkingLotForm`.
    ParkingLotSave {
        creating: bool,
        payload: String,
    },
    ParkingLotDelete {
        name: String,
    },
    /// Stato di ogni slot del lotto.
    ParkingLive {
        name: String,
    },
    PageGroupsList,
    PageGroupGet {
        name: String,
    },
    PageGroupOptions,
    /// `payload`: JSON di `PageGroupForm`.
    PageGroupSave {
        creating: bool,
        payload: String,
    },
    PageGroupDelete {
        name: String,
    },
    SecretaryFilterGet {
        number: String,
    },
    /// `payload`: JSON di `SecretaryFilterForm`.
    SecretaryFilterSave {
        number: String,
        payload: String,
    },
    SecretaryFilterClear {
        number: String,
    },
    SecretaryFilterSetActive {
        number: String,
        active: bool,
    },
    TrunkForeignCliSet {
        name: String,
        accepts: bool,
    },
    TenantLanguageGet,
    TenantLanguageSet {
        language: String,
    },
    InboundRouteRefused {
        name: String,
    },
    /// Caselle vocali con i contatori dei messaggi.
    VoicemailBoxesList,
    /// Messaggi della casella dell'interno `number`, senza audio.
    VoicemailMessages {
        number: String,
    },
    /// «Segna letto»: sposta il messaggio nei vecchi.
    VoicemailMarkRead {
        number: String,
        message: MessageRef,
    },
    VoicemailMessageDelete {
        number: String,
        message: MessageRef,
    },
    ConferenceRoomsList,
    /// Chi è in sala ora.
    ConferenceLive {
        number: String,
    },
    ConferenceParticipant {
        number: String,
        channel: String,
        action: ParticipantAction,
    },
    ConferenceRoomAction {
        number: String,
        action: RoomAction,
    },
    /// Elenco delle registrazioni (prima pagina) con lo spazio usato e le
    /// impostazioni: `CallRecordings: Lettura`.
    RecordingsList,
    RecordingGet {
        id: String,
    },
    /// Cancella file e metadati: `CallRecordings: Scrittura`.
    RecordingDelete {
        id: String,
    },
    /// Opzioni di registrazione di un oggetto, con il permesso
    /// dell'oggetto (`Lettura`).
    RecordOptionsGet {
        target: RecordTarget,
        key: String,
    },
    /// Cambia le opzioni di registrazione di un oggetto, con il permesso
    /// dell'oggetto (`Scrittura`).
    RecordOptionsSet {
        target: RecordTarget,
        key: String,
        options: RecordOptions,
    },
    /// Salva un oggetto con `save` e poi le sue opzioni di registrazione:
    /// i moduli della TUI portano i valori attuali in ogni salvataggio,
    /// anche se non li hai toccati. Se `save` fallisce le opzioni restano
    /// quelle salvate.
    RecordedSave {
        save: Box<Op>,
        target: RecordTarget,
        key: String,
        options: RecordOptions,
    },
    /// Telefoni del tenant (Fase 3, pezzo 1): elenco `[{mac, model,
    /// extension, last_fetch_at, …}]`, che è anche la forma di `--raw`.
    PhonesList,
    /// Dettaglio con l'anteprima mascherata (`preview`): mai la password
    /// SIP né il token.
    PhoneGet {
        mac: String,
    },
    PhoneCreate {
        input: PhoneForm,
    },
    /// Il MAC è quello dell'operazione, non quello del modulo.
    PhoneUpdate {
        mac: String,
        input: PhoneForm,
    },
    PhoneDelete {
        mac: String,
    },
    /// Impostazioni del provisioning del tenant; il token nell'URL solo con
    /// `Phones: Scrittura`.
    ProvisioningGet,
    ProvisioningSet {
        input: ProvisioningForm,
    },
    /// Token nuovo; con `immediate` il vecchio smette subito.
    ProvisioningRotate {
        immediate: bool,
    },
    ProvisioningUnknownList,
    ProvisioningUnknownDelete {
        mac: String,
    },
    /// Provisioning di piattaforma: URL pubblico, host SIP, HTTP in chiaro.
    PlatformProvisioningGet,
    PlatformProvisioningSet {
        input: PlatformProvisioningForm,
    },
    /// TFTP integrato (`{enabled, port, status}`, come la REST di
    /// piattaforma `/platform/tftp`).
    TftpGet,
    /// Accende o spegne il TFTP; `port` assente tiene quella corrente.
    TftpSet {
        enabled: bool,
        #[serde(default)]
        port: Option<u16>,
    },
    /// Catalogo dei modelli (Fase 3, pezzo 2): `[{vendor, model, kind,
    /// lines, keys, line_keys, expansion}]`.
    PhoneModels,
    /// Tasti del telefono: `{mode, keys, effective, warnings}`, lo stesso
    /// JSON della REST.
    PhoneKeysGet {
        mac: String,
    },
    /// `mode` `inherit` (i tasti si ignorano) o `custom`.
    PhoneKeysSet {
        mac: String,
        input: KeysForm,
    },
    /// Modelli dei tasti del tenant: `[{vendor, model, keys, phones}]`.
    PhoneTemplatesList,
    /// Modello dei tasti `{vendor, model, keys, updated_at}`; `null` se il
    /// tenant non ne ha uno.
    PhoneTemplateGet {
        vendor: String,
        model: String,
    },
    PhoneTemplateSet {
        vendor: String,
        model: String,
        keys: Vec<KeyRow>,
    },
    PhoneTemplateDelete {
        vendor: String,
        model: String,
    },
    /// File personalizzati del tenant (Fase 3, pezzo 3): `[{vendor, model,
    /// mode, updated_at, error, phones}]`, senza sorgente (`Phones:
    /// Lettura`), lo stesso JSON di `GET /{slug}/phone-files`.
    PhoneFilesList,
    /// Sorgente del file personalizzato `{vendor, model, mode, source,
    /// updated_at, last_error}`: solo con `Phones: Scrittura`. La TUI la
    /// mostra in sola lettura (spec §14).
    PhoneFileGet {
        vendor: String,
        model: String,
    },
    /// Anteprima del file personalizzato salvato `{text, errors, warnings}`
    /// per il telefono d'esempio (`mac` assente) o per un telefono del
    /// modello, mascherata (`Phones: Scrittura`).
    PhoneFilePreview {
        vendor: String,
        model: String,
        mac: Option<String>,
    },
    /// Ritorno al file generato.
    PhoneFileDelete {
        vendor: String,
        model: String,
    },
    /// Firmware per modello del tenant, lo stesso JSON di `GET
    /// /{slug}/firmware` (`Phones: Lettura`).
    FirmwareList,
    /// Scelta del firmware del tenant per un modello.
    FirmwareChoiceSet {
        vendor: String,
        model: String,
        choice: FirmwareChoice,
    },
    /// Libreria dei firmware della piattaforma: il JSON di `GET
    /// /platform/firmware` più `defaults` (`{"<vendor>/<modello>":
    /// versione}`). Nessun caricamento dalla TUI (spec §14).
    FirmwareLibrary,
    /// Predefinito di piattaforma di un modello; `None` lo toglie.
    FirmwareDefaultSet {
        vendor: String,
        model: String,
        version: Option<String>,
    },
    FirmwareDelete {
        short_id: String,
    },
    /// Rubrica del tenant (Fase 3, pezzo 6): una pagina dell'elenco
    /// (`ContactsView`, `page` da 0), con la ricerca `q`. `Contacts: Elenco`.
    ContactsList {
        q: String,
        page: u64,
    },
    /// Un contatto per la modifica (`ContactDetail`): `Contacts: Lettura`.
    ContactGet {
        id: String,
    },
    /// Crea (`id` assente) o modifica un contatto; `payload`: JSON di
    /// `ContactForm`. Risposta: `SavedContact`. `Contacts: Scrittura`.
    ContactSave {
        id: Option<String>,
        payload: String,
    },
    ContactDelete {
        id: String,
    },
    /// Cancellazione multipla; risposta `{"deleted": n}`.
    ContactsDelete {
        ids: Vec<String>,
    },
    /// Che nome avrebbe `number` (`LookupOutcome`): `Contacts: Elenco`.
    ContactLookup {
        number: String,
    },
    /// Importa il CSV `file` (solo il nome) dalla cartella di importazione
    /// del tenant: il file non viaggia nel canale. Con `dry_run` solo
    /// l'anteprima. Risposta: `ImportSummary`, anche con errori di riga
    /// (in quel caso nulla è scritto).
    ContactsImportPath {
        file: String,
        mode: ImportMode,
        dry_run: bool,
    },
    /// Scrive `rubrica-<AAAAMMGG-hhmmss>.csv` (permessi `0600`) nella
    /// cartella delle esportazioni del tenant
    /// (`/var/lib/yggdrasil/exports/<slug>/`, cartelle `0700` create dal
    /// servizio), con la ricerca `q` come filtro. Risposta: `ExportedFile`.
    /// `Contacts: Lettura`.
    ContactsExportPath {
        q: String,
    },
    ContactsSettingsGet,
    ContactsSettingsSet {
        caller_name: CallerNameMode,
    },
    /// Rubrica sui telefoni del tenant (Fase 3, pezzo 8): la vista della
    /// card del pannello (`DirectorySettingsView`), con il token negli URL
    /// d'esempio solo per `Phones: Scrittura`. `Phones: Lettura`.
    DirectorySettingsGet,
    /// Salva la rubrica sui telefoni con i campi del modulo del pannello;
    /// stessi errori della REST e del pannello. `Phones: Scrittura`.
    DirectorySettingsSet {
        settings: DirectoryForm,
    },
    // Utenti, ruoli e cambio password (Fase 4, pezzo 1). Le password
    // viaggiano come `Secret`: mai nel `Debug` né nel log.
    /// Ricerca `q` (vuota: tutti) e pagina dopo il cursore `after`.
    UsersList {
        q: String,
        after: String,
    },
    UserGet {
        id: String,
    },
    UserCreate {
        input: UserInput,
    },
    UserUpdate {
        id: String,
        input: UserUpdateInput,
    },
    UserDelete {
        id: String,
    },
    UserSetRoles {
        id: String,
        roles: Vec<String>,
    },
    /// Password scelta; vuota: la genera il servizio.
    UserResetPassword {
        id: String,
        password: Secret,
    },
    RolesList,
    RoleGet {
        slug: String,
    },
    RoleCreate {
        input: RoleInput,
    },
    RoleUpdate {
        input: RoleInput,
    },
    RoleDelete {
        slug: String,
    },
    ModuleCatalog,
    /// Cambio della propria password: ammesso anche con la sessione
    /// limitata.
    PasswordChange {
        current_password: Secret,
        new_password: Secret,
    },
    /// Utenti del tenant `slug` (sessione di piattaforma).
    PlatformTenantUsersList {
        slug: String,
    },
    PlatformTenantUserCreate {
        slug: String,
        input: UserInput,
    },
    PlatformTenantUserSetRoles {
        slug: String,
        id: String,
        roles: Vec<String>,
    },
    PlatformTenantUserResetPassword {
        slug: String,
        id: String,
        password: Secret,
    },
    // Applicazioni del tenant e loro token (Fase 4, pezzo 2): le stesse
    // funzioni del pannello (`ApplicationsBackend`). Il valore di un token
    // esce solo nella risposta di `ApplicationTokenCreate`.
    /// Ricerca `q` (vuota: tutte) e pagina dopo il cursore `after`.
    /// `Applications: Elenco`.
    ApplicationsList {
        q: String,
        after: String,
    },
    /// Scheda con i token (mai i valori). `Applications: Lettura`.
    ApplicationGet {
        id: String,
    },
    /// `Applications: Scrittura`, come le seguenti.
    ApplicationCreate {
        input: ApplicationInput,
    },
    ApplicationUpdate {
        id: String,
        input: ApplicationUpdateInput,
    },
    ApplicationDelete {
        id: String,
    },
    /// Token nuovo dell'applicazione `id`: la risposta
    /// (`CreatedTokenView`) è l'unica con il valore.
    ApplicationTokenCreate {
        id: String,
        input: TokenInput,
    },
    ApplicationTokenRevoke {
        id: String,
        token_id: String,
    },
    // Token personali (Fase 4, pezzo 10): le stesse funzioni del pannello
    // (`PersonalTokensBackend`). Le «mie» valgono per l'utente della
    // sessione, mai per un utente passato; il valore di un token esce solo
    // nella risposta di `MyTokenCreate`.
    /// I token dell'utente della sessione, dopo il cursore `after` (vuoto: la
    /// prima pagina). Ogni utente del tenant.
    MyTokensList {
        after: String,
    },
    /// Scheda di un token proprio (mai il valore).
    MyTokenGet {
        id: String,
    },
    /// Token proprio nuovo: la risposta (`CreatedPersonalTokenView`) è
    /// l'unica con il valore. Serve `PersonalTokens: Scrittura`.
    MyTokenCreate {
        input: NewPersonalTokenInput,
    },
    MyTokenRevoke {
        id: String,
    },
    /// Token personali del tenant (`user_id` e `status` vuoti: tutti), dopo
    /// il cursore `after`. `Users: Elenco`.
    PersonalTokensList {
        user_id: String,
        status: String,
        after: String,
    },
    /// Scheda di un token qualunque del tenant. `Users: Lettura`.
    PersonalTokenGet {
        id: String,
    },
    /// Revoca di un token altrui. `Users: Scrittura`.
    PersonalTokenRevoke {
        id: String,
    },
    // Webhook delle applicazioni e reti interne aperte ai webhook (Fase 4,
    // pezzo 9): le stesse funzioni del pannello (`WebhooksBackend` e
    // `SecurityBackend`). Il segreto `whsec_…` esce solo nelle risposte di
    // `WebhookCreate` e `WebhookRotateSecret`; il corpo di una consegna solo
    // a chi ha `Dati personali`.
    /// Webhook dell'applicazione con le scelte degli eventi.
    /// `Applications: Lettura`, come le tre seguenti.
    WebhooksList {
        app_id: String,
    },
    WebhookGet {
        app_id: String,
        webhook_id: String,
    },
    /// `Applications: Scrittura`, come le altre che cambiano qualcosa.
    WebhookCreate {
        app_id: String,
        input: WebhookInput,
    },
    WebhookUpdate {
        app_id: String,
        webhook_id: String,
        input: WebhookUpdateInput,
    },
    WebhookDelete {
        app_id: String,
        webhook_id: String,
    },
    /// Segreto nuovo; con `keep_previous` il vecchio vale ancora 24 ore.
    WebhookRotateSecret {
        app_id: String,
        webhook_id: String,
        keep_previous: bool,
    },
    /// Prova: un tentativo subito, anche a webhook spento.
    WebhookPing {
        app_id: String,
        webhook_id: String,
    },
    /// Registro: `status` vuoto per tutte, `after` il cursore della pagina
    /// (vuoto: la prima).
    WebhookDeliveries {
        app_id: String,
        webhook_id: String,
        status: String,
        after: String,
    },
    WebhookDelivery {
        app_id: String,
        webhook_id: String,
        delivery_id: String,
    },
    /// Rimette in coda una consegna fallita, scartata o annullata.
    WebhookDeliveryRetry {
        app_id: String,
        webhook_id: String,
        delivery_id: String,
    },
    /// Reti interne aperte ai webhook (piattaforma).
    PlatformWebhookNetworksGet,
    /// Sostituisce l'elenco intero; risponde con quello riletto.
    PlatformWebhookNetworksSet {
        networks: Vec<WebhookNetworkRow>,
    },
    /// Indirizzi non pubblici ammessi per i database degli script
    /// (piattaforma, Fase 5, pezzo 6). Sul filo con il prefisso
    /// `platform_`, come ogni operazione della piattaforma.
    #[serde(rename = "platform_script_db_networks_get")]
    ScriptDbNetworksGet,
    /// Sostituisce la lista intera; risponde con quella riletta.
    #[serde(rename = "platform_script_db_networks_set")]
    ScriptDbNetworksSet {
        networks: Vec<yggdrasil_wire::security::ScriptDbNetworkRow>,
    },
    // Approvazioni degli script (Fase 5, pezzo 4b, spec degli script
    // §16.3): le stesse funzioni del pannello (`PlatformScriptsBackend`),
    // solo per la sessione della piattaforma. Nessuna esegue un programma.
    /// Richieste di una scheda (`pending`, `approved`, `refused`), a pagine.
    PlatformScriptApprovals {
        tab: String,
        after: String,
    },
    /// Una richiesta con il codice completo (se è ancora quello della
    /// richiesta), i controlli sul file e le impronte.
    PlatformScriptApproval {
        id: String,
    },
    /// Approva una richiesta in attesa (nota facoltativa).
    PlatformScriptApprove {
        id: String,
        note: String,
    },
    /// Rifiuta una richiesta in attesa (nota obbligatoria).
    PlatformScriptRefuse {
        id: String,
        note: String,
    },
    /// Revoca un'approvazione concessa (nota facoltativa).
    PlatformScriptRevoke {
        id: String,
        note: String,
    },
    // Portafoglio credenziali (Fase 5, pezzo 1, spec §15): le stesse
    // funzioni del pannello (`VaultBackend`). Il valore di un segreto
    // viaggia solo in `VaultSecretCreate` e `VaultSecretSetValue` e non
    // torna mai: nessuna risposta lo porta, nessun `Debug` lo scrive.
    /// Segreti del tenant, dal più recente, a pagine (`Vault: Elenco`).
    VaultSecretsList {
        after: String,
    },
    /// Dettaglio con `decryptable` e `used_by` (`Vault: Lettura`).
    VaultSecretGet {
        id: String,
    },
    /// Segreto nuovo (`Vault: Scrittura`).
    VaultSecretCreate {
        input: NewSecretInput,
    },
    /// Nome, descrizione e utente; il tipo e il valore non cambiano.
    VaultSecretUpdate {
        id: String,
        input: SecretUpdateInput,
    },
    /// Sostituisce il valore, anche di un segreto non decifrabile.
    VaultSecretSetValue {
        id: String,
        value: Secret,
    },
    VaultSecretDelete {
        id: String,
    },
    // Attuatori (Fase 5, pezzo 2, spec §19): le stesse funzioni del pannello
    // (`ActuatorsBackend`). Nessuna operazione esegue un passo e nessuna
    // porta o restituisce il valore di un segreto: i passi citano solo
    // l'identificatore della credenziale.
    /// Attuatori del tenant, per numero, a pagine (`Actuators: Elenco`).
    ActuatorsList {
        after: String,
    },
    /// Un attuatore con i dati dell'editor (`Actuators: Lettura`); `id` è
    /// l'identificatore o il numero.
    ActuatorGet {
        id: String,
    },
    /// Attuatore nuovo con il solo riaggancio (`Actuators: Scrittura`).
    ActuatorCreate {
        number: String,
        name: String,
        description: String,
    },
    /// Modifica parziale; `steps` è la lista intera dei passi. Risponde
    /// con le righe del 422 dei passi (vuote: salvato).
    ActuatorUpdate {
        id: String,
        patch: ActuatorPatchInput,
    },
    ActuatorDelete {
        id: String,
    },
    /// Registro delle esecuzioni, dalla più recente; `outcome` vuoto: tutti.
    ActuatorRunsList {
        id: String,
        after: String,
        outcome: String,
    },
    /// Un'esecuzione con i passi (`Actuators: Lettura`).
    ActuatorRunGet {
        id: String,
        run_id: String,
    },
    // Instradamenti dinamici (Fase 5, pezzo 3, spec §18): le stesse
    // funzioni del pannello (`DynamicRoutesBackend`). Come per gli
    // attuatori nessuna operazione esegue un passo e nessuna porta il valore
    // di un segreto. `id` è l'identificatore o il nome.
    /// Instradamenti del tenant, per nome, a pagine (`DynamicRoutes:
    /// Elenco`).
    DynamicRoutesList {
        after: String,
    },
    /// Un instradamento con i dati dell'editor (`DynamicRoutes: Lettura`).
    DynamicRouteGet {
        id: String,
    },
    /// Instradamento nuovo (`DynamicRoutes: Scrittura`; con un `auth` nei
    /// passi anche `Vault: Scrittura`).
    DynamicRouteCreate {
        input: DynamicRouteInput,
    },
    /// Modifica parziale; `steps` è la lista intera dei passi, il nome non
    /// cambia. Risponde con le righe del 422 dei passi (vuote: salvato).
    DynamicRouteUpdate {
        id: String,
        patch: DynamicRoutePatchInput,
    },
    /// Cancellazione; citato da altri: `in_use` con l'elenco.
    DynamicRouteDelete {
        id: String,
    },
    /// Registro delle esecuzioni, dalla più recente; `outcome` vuoto: tutti.
    DynamicRouteRunsList {
        id: String,
        after: String,
        outcome: String,
    },
    /// Un'esecuzione con i passi e la destinazione finale
    /// (`DynamicRoutes: Lettura`).
    DynamicRouteRunGet {
        id: String,
        run_id: String,
    },
    // Script (Fase 5, pezzo 4a, spec degli script §24): le stesse funzioni
    // del pannello (`ScriptsBackend`). Nessuna operazione esegue uno script
    // (la verifica compila soltanto) e nessuna porta il valore di un
    // segreto: un permesso di credenziale cita solo l'identificatore. Le
    // approvazioni dei programmi (pezzo 4b) non ci sono.
    /// Script del tenant, per nome, senza codice, con lo stato
    /// dell'isolamento (`Scripts: Elenco`).
    ScriptsList {
        after: String,
    },
    /// Uno script con il codice e i dati dell'editor; `new`: nessuno script,
    /// solo i dati dell'editor (`Scripts: Lettura`).
    ScriptGet {
        id: String,
    },
    /// Script nuovo (`Scripts: Scrittura`; con credenziali o database anche
    /// `Vault: Scrittura`). `databases` (pezzo 6) ha `serde(default)` in
    /// `ScriptInput`: assente, nessun database. Errori di sintassi e righe
    /// dei permessi tornano come dati.
    ScriptCreate {
        input: ScriptInput,
    },
    /// Modifica parziale (liste intere; campo assente: invariato, anche
    /// `databases`). Per le credenziali, i database e gli host che citano
    /// anche `Vault: Scrittura`.
    ScriptUpdate {
        id: String,
        patch: ScriptPatchInput,
    },
    /// Cancellazione; usato da un passo: `in_use` con l'elenco.
    ScriptDelete {
        id: String,
    },
    /// Verifica della sintassi di un codice non salvato: compila senza
    /// eseguire (`Scripts: Scrittura`).
    ScriptCheck {
        code: String,
        /// Il linguaggio del codice (JavaScript se manca).
        #[serde(default)]
        language: yggdrasil_wire::scripts::Language,
    },
    /// Stato dell'isolamento (esito dell'ultima sonda) e limiti
    /// (`Scripts: Elenco`).
    ScriptSandbox,
}

/// File scritto da `ContactsExportPath`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExportedFile {
    /// Solo il nome, dentro la cartella delle esportazioni del tenant.
    pub file: String,
    /// Percorso completo del file sulla macchina del servizio.
    pub path: String,
}

/// Scelta del firmware del tenant per un modello, come il corpo di `PUT
/// /{slug}/firmware/{vendor}/{model}`: `{"type": "platform"}` (segue il
/// predefinito della piattaforma), `{"type": "off"}`, `{"type": "version",
/// "version": …}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum FirmwareChoice {
    Platform,
    Off,
    Version { version: String },
}

/// Oggetto che si può registrare.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RecordTarget {
    InboundRoute,
    OutboundRoute,
    Queue,
    Extension,
    Room,
}

/// Opzioni di registrazione di un oggetto. Non tutti i campi valgono per
/// ogni oggetto: rotte e code usano `enabled`, `announce` e
/// `announce_sound`; la sala `enabled` e `announce_sound`; l'interno `mode`
/// e `on_demand`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RecordOptions {
    pub enabled: bool,
    /// Avviso a chi chiama (acceso di base).
    pub announce: bool,
    /// Audio dell'avviso; vuoto: quello del tenant, o il bip.
    pub announce_sound: String,
    /// Interno: `none`, `inbound`, `outbound` o `all`.
    pub mode: String,
    /// Interno: può registrare a richiesta con `*1`.
    pub on_demand: bool,
}

impl Default for RecordOptions {
    fn default() -> Self {
        Self {
            enabled: false,
            announce: true,
            announce_sound: String::new(),
            mode: "none".to_string(),
            on_demand: false,
        }
    }
}

/// Opzioni lette, con l'avviso sul tenant senza audio dell'avviso.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct RecordOptionsView {
    pub options: RecordOptions,
    /// Il tenant non ha scelto l'audio dell'avviso: dove l'avviso è acceso
    /// si sente un bip.
    pub announce_missing: bool,
}

/// Riga di un messaggio su cui agire: cartella, indice e id insieme (se la
/// casella cambia, il server risponde con un conflitto).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MessageRef {
    pub folder: Folder,
    pub index: u32,
    pub id: String,
}

/// Comando su un partecipante.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ParticipantAction {
    Mute,
    Unmute,
    Kick,
}

/// Comando sulla sala.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RoomAction {
    Lock,
    Unlock,
    End,
}

/// Attesa massima di un caricamento: la conversione di un file da 20 MB
/// può durare ben più delle chiamate normali.
pub const UPLOAD_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(180);

/// Attesa della risposta di un ripristino di un tenant: prima c'è il backup
/// di sicurezza dell'intero sistema. Se scade, il ripristino arriva
/// comunque alla fine sul servizio (con l'audit).
pub const RESTORE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30 * 60);

impl Op {
    /// Attesa della risposta oltre quella normale (`None`: quella normale).
    pub fn long_timeout(&self) -> Option<std::time::Duration> {
        match self {
            Self::SoundUploadPath { .. }
            | Self::ContactsImportPath { .. }
            | Self::ContactsExportPath { .. } => Some(UPLOAD_TIMEOUT),
            Self::PlatformBackupRestore { .. } => Some(RESTORE_TIMEOUT),
            _ => None,
        }
    }

    /// Nome dell'operazione nel protocollo (il campo `op`, per esempio
    /// `extension_create`): per il log e per i percorsi. Senza
    /// serializzare gli argomenti (la password di un trunk, per esempio).
    pub fn name(&self) -> &'static str {
        match self {
            Self::TenantSystemStatus => "tenant_system_status",
            Self::PlatformSystemStatus => "platform_system_status",
            Self::AsteriskStart => "asterisk_start",
            Self::AsteriskStop => "asterisk_stop",
            Self::ExtensionsList => "extensions_list",
            Self::ExtensionGet { .. } => "extension_get",
            Self::ExtensionBlockers { .. } => "extension_blockers",
            Self::ExtensionCreate { .. } => "extension_create",
            Self::ExtensionUpdate { .. } => "extension_update",
            Self::ExtensionDelete { .. } => "extension_delete",
            Self::ExtensionRegeneratePassword { .. } => "extension_regenerate_password",
            Self::ExtensionFormOptions => "extension_form_options",
            Self::ExtensionSave { .. } => "extension_save",
            Self::ExtensionSetPin { .. } => "extension_set_pin",
            Self::ExtensionClearPin { .. } => "extension_clear_pin",
            Self::ExtensionLinkableUsers => "extension_linkable_users",
            Self::ExtensionLinkSet { .. } => "extension_link_set",
            Self::ExtensionSaveLinked { .. } => "extension_save_linked",
            Self::DeskLogin { .. } => "desk_login",
            Self::DeskLogout { .. } => "desk_logout",
            Self::ClassesList => "classes_list",
            Self::ClassGet { .. } => "class_get",
            Self::ClassRouteOptions => "class_route_options",
            Self::ClassCreate { .. } => "class_create",
            Self::ClassUpdate { .. } => "class_update",
            Self::ClassDelete { .. } => "class_delete",
            Self::QueuesList => "queues_list",
            Self::QueueGet { .. } => "queue_get",
            Self::QueueBlockers { .. } => "queue_blockers",
            Self::QueueMemberOptions => "queue_member_options",
            Self::QueueCreate { .. } => "queue_create",
            Self::QueueUpdate { .. } => "queue_update",
            Self::QueueDelete { .. } => "queue_delete",
            Self::TrunksList => "trunks_list",
            Self::TrunkGet { .. } => "trunk_get",
            Self::TrunkBlockers { .. } => "trunk_blockers",
            Self::TrunkCreate { .. } => "trunk_create",
            Self::TrunkUpdate { .. } => "trunk_update",
            Self::TrunkDelete { .. } => "trunk_delete",
            Self::TrunkRequestApproval { .. } => "trunk_request_approval",
            Self::TrunkPricing { .. } => "trunk_pricing",
            Self::TrunkTariffSet { .. } => "trunk_tariff_set",
            Self::TrunkLimitSet { .. } => "trunk_limit_set",
            Self::SchedulesList => "schedules_list",
            Self::ScheduleGet { .. } => "schedule_get",
            Self::SchedulePreview { .. } => "schedule_preview",
            Self::ScheduleCreate { .. } => "schedule_create",
            Self::ScheduleUpdate { .. } => "schedule_update",
            Self::ScheduleDelete { .. } => "schedule_delete",
            Self::ScheduleCreateHolidays { .. } => "schedule_create_holidays",
            Self::OutboundRoutesList => "outbound_routes_list",
            Self::OutboundRouteGet { .. } => "outbound_route_get",
            Self::OutboundRouteOptions => "outbound_route_options",
            Self::OutboundRouteCreate { .. } => "outbound_route_create",
            Self::OutboundRouteUpdate { .. } => "outbound_route_update",
            Self::OutboundRouteDelete { .. } => "outbound_route_delete",
            Self::OutboundRouteMove { .. } => "outbound_route_move",
            Self::InboundRoutesList => "inbound_routes_list",
            Self::InboundRouteGet { .. } => "inbound_route_get",
            Self::InboundRouteOptions => "inbound_route_options",
            Self::InboundRouteCreate { .. } => "inbound_route_create",
            Self::InboundRouteUpdate { .. } => "inbound_route_update",
            Self::InboundRouteDelete { .. } => "inbound_route_delete",
            Self::InboundRouteRules { .. } => "inbound_route_rules",
            Self::InboundRulesSet { .. } => "inbound_rules_set",
            Self::InboundRulesReorder { .. } => "inbound_rules_reorder",
            Self::OutboundRouteRules { .. } => "outbound_route_rules",
            Self::OutboundRulesSet { .. } => "outbound_rules_set",
            Self::OutboundRulesReorder { .. } => "outbound_rules_reorder",
            Self::OutboundFallbackSet { .. } => "outbound_fallback_set",
            Self::ActiveCallsList => "active_calls_list",
            Self::PlatformActiveCalls => "platform_active_calls",
            Self::TenantDashboardCounts => "tenant_dashboard_counts",
            Self::PlatformDashboardCounts => "platform_dashboard_counts",
            Self::PlatformIpTrunks => "platform_ip_trunks",
            Self::PlatformTrunkApprove { .. } => "platform_trunk_approve",
            Self::PlatformTrunkReject { .. } => "platform_trunk_reject",
            Self::PlatformTrunkRevoke { .. } => "platform_trunk_revoke",
            Self::PlatformSecurityNetworks => "platform_security_networks",
            Self::PlatformSecurityNetworkAdd { .. } => "platform_security_network_add",
            Self::PlatformSecurityNetworkRemove { .. } => "platform_security_network_remove",
            Self::PlatformSecurityAccessSet { .. } => "platform_security_access_set",
            Self::PlatformSecurityBans { .. } => "platform_security_bans",
            Self::PlatformSecurityBanAdd { .. } => "platform_security_ban_add",
            Self::PlatformSecurityBanRemove { .. } => "platform_security_ban_remove",
            Self::PlatformSecurityEvents => "platform_security_events",
            Self::PlatformSecuritySettingsSet { .. } => "platform_security_settings_set",
            Self::PlatformSecurityCheck => "platform_security_check",
            Self::PlatformBackupStatus => "platform_backup_status",
            Self::PlatformBackupSettingsSet { .. } => "platform_backup_settings_set",
            Self::PlatformBackupRun => "platform_backup_run",
            Self::PlatformBackupDelete { .. } => "platform_backup_delete",
            Self::PlatformBackupRestore { .. } => "platform_backup_restore",
            Self::SipTlsGet => "sip_tls_get",
            Self::SipTlsSet { .. } => "sip_tls_set",
            Self::SipTlsReload => "sip_tls_reload",
            Self::CdrSearch { .. } => "cdr_search",
            Self::CdrSetView { .. } => "cdr_set_view",
            Self::TenantSettingsGet => "tenant_settings_get",
            Self::TenantSettingsUpdate { .. } => "tenant_settings_update",
            Self::TenantTimezoneGet => "tenant_timezone_get",
            Self::TenantTimezoneSet { .. } => "tenant_timezone_set",
            Self::SoundsList => "sounds_list",
            Self::SoundGet { .. } => "sound_get",
            Self::SoundCreate { .. } => "sound_create",
            Self::SoundUpdate { .. } => "sound_update",
            Self::SoundDelete { .. } => "sound_delete",
            Self::SoundUploadPath { .. } => "sound_upload_path",
            Self::IvrsList => "ivrs_list",
            Self::IvrGet { .. } => "ivr_get",
            Self::IvrOptions => "ivr_options",
            Self::IvrSave { .. } => "ivr_save",
            Self::IvrDelete { .. } => "ivr_delete",
            Self::RingGroupsList => "ring_groups_list",
            Self::RingGroupGet { .. } => "ring_group_get",
            Self::RingGroupOptions => "ring_group_options",
            Self::RingGroupSave { .. } => "ring_group_save",
            Self::RingGroupDelete { .. } => "ring_group_delete",
            Self::QueueAppGet { .. } => "queue_app_get",
            Self::QueueAppOptions => "queue_app_options",
            Self::QueueAppSave { .. } => "queue_app_save",
            Self::QueueLive { .. } => "queue_live",
            Self::QueueAgentAction { .. } => "queue_agent_action",
            Self::FollowMeGet { .. } => "follow_me_get",
            Self::FollowMeOptions => "follow_me_options",
            Self::FollowMeSave { .. } => "follow_me_save",
            Self::FollowMeClear { .. } => "follow_me_clear",
            Self::FollowMeSetActive { .. } => "follow_me_set_active",
            Self::PresenceList => "presence_list",
            Self::PresenceGet { .. } => "presence_get",
            Self::PresenceSetDnd { .. } => "presence_set_dnd",
            Self::PresenceSetStatus { .. } => "presence_set_status",
            Self::ParkingLotsList => "parking_lots_list",
            Self::ParkingLotGet { .. } => "parking_lot_get",
            Self::ParkingLotOptions => "parking_lot_options",
            Self::ParkingLotSave { .. } => "parking_lot_save",
            Self::ParkingLotDelete { .. } => "parking_lot_delete",
            Self::ParkingLive { .. } => "parking_live",
            Self::PageGroupsList => "page_groups_list",
            Self::PageGroupGet { .. } => "page_group_get",
            Self::PageGroupOptions => "page_group_options",
            Self::PageGroupSave { .. } => "page_group_save",
            Self::PageGroupDelete { .. } => "page_group_delete",
            Self::SecretaryFilterGet { .. } => "secretary_filter_get",
            Self::SecretaryFilterSave { .. } => "secretary_filter_save",
            Self::SecretaryFilterClear { .. } => "secretary_filter_clear",
            Self::SecretaryFilterSetActive { .. } => "secretary_filter_set_active",
            Self::TrunkForeignCliSet { .. } => "trunk_foreign_cli_set",
            Self::TenantLanguageGet => "tenant_language_get",
            Self::TenantLanguageSet { .. } => "tenant_language_set",
            Self::InboundRouteRefused { .. } => "inbound_route_refused",
            Self::VoicemailBoxesList => "voicemail_boxes_list",
            Self::VoicemailMessages { .. } => "voicemail_messages",
            Self::VoicemailMarkRead { .. } => "voicemail_mark_read",
            Self::VoicemailMessageDelete { .. } => "voicemail_message_delete",
            Self::ConferenceRoomsList => "conference_rooms_list",
            Self::ConferenceLive { .. } => "conference_live",
            Self::ConferenceParticipant { .. } => "conference_participant",
            Self::ConferenceRoomAction { .. } => "conference_room_action",
            Self::RecordingsList => "recordings_list",
            Self::RecordingGet { .. } => "recording_get",
            Self::RecordingDelete { .. } => "recording_delete",
            Self::RecordOptionsGet { .. } => "record_options_get",
            Self::RecordOptionsSet { .. } => "record_options_set",
            Self::RecordedSave { .. } => "recorded_save",
            Self::PhonesList => "phones_list",
            Self::PhoneGet { .. } => "phone_get",
            Self::PhoneCreate { .. } => "phone_create",
            Self::PhoneUpdate { .. } => "phone_update",
            Self::PhoneDelete { .. } => "phone_delete",
            Self::ProvisioningGet => "provisioning_get",
            Self::ProvisioningSet { .. } => "provisioning_set",
            Self::ProvisioningRotate { .. } => "provisioning_rotate",
            Self::ProvisioningUnknownList => "provisioning_unknown_list",
            Self::ProvisioningUnknownDelete { .. } => "provisioning_unknown_delete",
            Self::PlatformProvisioningGet => "platform_provisioning_get",
            Self::PlatformProvisioningSet { .. } => "platform_provisioning_set",
            Self::TftpGet => "tftp_get",
            Self::TftpSet { .. } => "tftp_set",
            Self::PhoneModels => "phone_models",
            Self::PhoneKeysGet { .. } => "phone_keys_get",
            Self::PhoneKeysSet { .. } => "phone_keys_set",
            Self::PhoneTemplatesList => "phone_templates_list",
            Self::PhoneTemplateGet { .. } => "phone_template_get",
            Self::PhoneTemplateSet { .. } => "phone_template_set",
            Self::PhoneTemplateDelete { .. } => "phone_template_delete",
            Self::PhoneFilesList => "phone_files_list",
            Self::PhoneFileGet { .. } => "phone_file_get",
            Self::PhoneFilePreview { .. } => "phone_file_preview",
            Self::PhoneFileDelete { .. } => "phone_file_delete",
            Self::FirmwareList => "firmware_list",
            Self::FirmwareChoiceSet { .. } => "firmware_choice_set",
            Self::FirmwareLibrary => "firmware_library",
            Self::FirmwareDefaultSet { .. } => "firmware_default_set",
            Self::FirmwareDelete { .. } => "firmware_delete",
            Self::ContactsList { .. } => "contacts_list",
            Self::ContactGet { .. } => "contact_get",
            Self::ContactSave { .. } => "contact_save",
            Self::ContactDelete { .. } => "contact_delete",
            Self::ContactsDelete { .. } => "contacts_delete",
            Self::ContactLookup { .. } => "contact_lookup",
            Self::ContactsImportPath { .. } => "contacts_import_path",
            Self::ContactsExportPath { .. } => "contacts_export_path",
            Self::ContactsSettingsGet => "contacts_settings_get",
            Self::ContactsSettingsSet { .. } => "contacts_settings_set",
            Self::DirectorySettingsGet => "directory_settings_get",
            Self::DirectorySettingsSet { .. } => "directory_settings_set",
            Self::UsersList { .. } => "users_list",
            Self::UserGet { .. } => "user_get",
            Self::UserCreate { .. } => "user_create",
            Self::UserUpdate { .. } => "user_update",
            Self::UserDelete { .. } => "user_delete",
            Self::UserSetRoles { .. } => "user_set_roles",
            Self::UserResetPassword { .. } => "user_reset_password",
            Self::RolesList => "roles_list",
            Self::RoleGet { .. } => "role_get",
            Self::RoleCreate { .. } => "role_create",
            Self::RoleUpdate { .. } => "role_update",
            Self::RoleDelete { .. } => "role_delete",
            Self::ModuleCatalog => "module_catalog",
            Self::PasswordChange { .. } => "password_change",
            Self::PlatformTenantUsersList { .. } => "platform_tenant_users_list",
            Self::PlatformTenantUserCreate { .. } => "platform_tenant_user_create",
            Self::PlatformTenantUserSetRoles { .. } => "platform_tenant_user_set_roles",
            Self::PlatformTenantUserResetPassword { .. } => "platform_tenant_user_reset_password",
            Self::ApplicationsList { .. } => "applications_list",
            Self::ApplicationGet { .. } => "application_get",
            Self::ApplicationCreate { .. } => "application_create",
            Self::ApplicationUpdate { .. } => "application_update",
            Self::ApplicationDelete { .. } => "application_delete",
            Self::ApplicationTokenCreate { .. } => "application_token_create",
            Self::ApplicationTokenRevoke { .. } => "application_token_revoke",
            Self::MyTokensList { .. } => "my_tokens_list",
            Self::MyTokenGet { .. } => "my_token_get",
            Self::MyTokenCreate { .. } => "my_token_create",
            Self::MyTokenRevoke { .. } => "my_token_revoke",
            Self::PersonalTokensList { .. } => "personal_tokens_list",
            Self::PersonalTokenGet { .. } => "personal_token_get",
            Self::PersonalTokenRevoke { .. } => "personal_token_revoke",
            Self::WebhooksList { .. } => "webhooks_list",
            Self::WebhookGet { .. } => "webhook_get",
            Self::WebhookCreate { .. } => "webhook_create",
            Self::WebhookUpdate { .. } => "webhook_update",
            Self::WebhookDelete { .. } => "webhook_delete",
            Self::WebhookRotateSecret { .. } => "webhook_rotate_secret",
            Self::WebhookPing { .. } => "webhook_ping",
            Self::WebhookDeliveries { .. } => "webhook_deliveries",
            Self::WebhookDelivery { .. } => "webhook_delivery",
            Self::WebhookDeliveryRetry { .. } => "webhook_delivery_retry",
            Self::PlatformWebhookNetworksGet => "platform_webhook_networks_get",
            Self::PlatformWebhookNetworksSet { .. } => "platform_webhook_networks_set",
            Self::ScriptDbNetworksGet => "platform_script_db_networks_get",
            Self::ScriptDbNetworksSet { .. } => "platform_script_db_networks_set",
            Self::PlatformScriptApprovals { .. } => "platform_script_approvals",
            Self::PlatformScriptApproval { .. } => "platform_script_approval",
            Self::PlatformScriptApprove { .. } => "platform_script_approve",
            Self::PlatformScriptRefuse { .. } => "platform_script_refuse",
            Self::PlatformScriptRevoke { .. } => "platform_script_revoke",
            Self::VaultSecretsList { .. } => "vault_secrets_list",
            Self::VaultSecretGet { .. } => "vault_secret_get",
            Self::VaultSecretCreate { .. } => "vault_secret_create",
            Self::VaultSecretUpdate { .. } => "vault_secret_update",
            Self::VaultSecretSetValue { .. } => "vault_secret_set_value",
            Self::VaultSecretDelete { .. } => "vault_secret_delete",
            Self::ActuatorsList { .. } => "actuators_list",
            Self::ActuatorGet { .. } => "actuator_get",
            Self::ActuatorCreate { .. } => "actuator_create",
            Self::ActuatorUpdate { .. } => "actuator_update",
            Self::ActuatorDelete { .. } => "actuator_delete",
            Self::ActuatorRunsList { .. } => "actuator_runs_list",
            Self::ActuatorRunGet { .. } => "actuator_run_get",
            Self::DynamicRoutesList { .. } => "dynamic_routes_list",
            Self::DynamicRouteGet { .. } => "dynamic_route_get",
            Self::DynamicRouteCreate { .. } => "dynamic_route_create",
            Self::DynamicRouteUpdate { .. } => "dynamic_route_update",
            Self::DynamicRouteDelete { .. } => "dynamic_route_delete",
            Self::DynamicRouteRunsList { .. } => "dynamic_route_runs_list",
            Self::DynamicRouteRunGet { .. } => "dynamic_route_run_get",
            Self::ScriptsList { .. } => "scripts_list",
            Self::ScriptGet { .. } => "script_get",
            Self::ScriptCreate { .. } => "script_create",
            Self::ScriptUpdate { .. } => "script_update",
            Self::ScriptDelete { .. } => "script_delete",
            Self::ScriptCheck { .. } => "script_check",
            Self::ScriptSandbox => "script_sandbox",
        }
    }

    /// Operazione della piattaforma (le altre sono del tenant della
    /// sessione). Esaustiva: una variante nuova va classificata qui.
    pub fn is_platform(&self) -> bool {
        match self {
            Self::PlatformSystemStatus
            | Self::AsteriskStart
            | Self::AsteriskStop
            | Self::PlatformActiveCalls
            | Self::PlatformDashboardCounts
            | Self::PlatformIpTrunks
            | Self::PlatformTrunkApprove { .. }
            | Self::PlatformTrunkReject { .. }
            | Self::PlatformTrunkRevoke { .. }
            | Self::PlatformSecurityNetworks
            | Self::PlatformSecurityNetworkAdd { .. }
            | Self::PlatformSecurityNetworkRemove { .. }
            | Self::PlatformSecurityAccessSet { .. }
            | Self::PlatformSecurityBans { .. }
            | Self::PlatformSecurityBanAdd { .. }
            | Self::PlatformSecurityBanRemove { .. }
            | Self::PlatformSecurityEvents
            | Self::PlatformSecuritySettingsSet { .. }
            | Self::PlatformSecurityCheck
            | Self::PlatformWebhookNetworksGet
            | Self::PlatformWebhookNetworksSet { .. }
            | Self::ScriptDbNetworksGet
            | Self::ScriptDbNetworksSet { .. }
            | Self::PlatformScriptApprovals { .. }
            | Self::PlatformScriptApproval { .. }
            | Self::PlatformScriptApprove { .. }
            | Self::PlatformScriptRefuse { .. }
            | Self::PlatformScriptRevoke { .. }
            | Self::PlatformBackupStatus
            | Self::PlatformBackupSettingsSet { .. }
            | Self::PlatformBackupRun
            | Self::PlatformBackupDelete { .. }
            | Self::PlatformBackupRestore { .. }
            | Self::SipTlsGet
            | Self::SipTlsSet { .. }
            | Self::SipTlsReload
            | Self::PlatformProvisioningGet
            | Self::PlatformProvisioningSet { .. }
            | Self::TftpGet
            | Self::TftpSet { .. }
            | Self::FirmwareLibrary
            | Self::FirmwareDefaultSet { .. }
            | Self::FirmwareDelete { .. }
            | Self::PlatformTenantUsersList { .. }
            | Self::PlatformTenantUserCreate { .. }
            | Self::PlatformTenantUserSetRoles { .. }
            | Self::PlatformTenantUserResetPassword { .. } => true,
            Self::TenantSystemStatus
            | Self::ExtensionsList
            | Self::ExtensionGet { .. }
            | Self::ExtensionBlockers { .. }
            | Self::ExtensionCreate { .. }
            | Self::ExtensionUpdate { .. }
            | Self::ExtensionDelete { .. }
            | Self::ExtensionRegeneratePassword { .. }
            | Self::ExtensionFormOptions
            | Self::ExtensionSave { .. }
            | Self::ExtensionSetPin { .. }
            | Self::ExtensionClearPin { .. }
            | Self::ExtensionLinkableUsers
            | Self::ExtensionLinkSet { .. }
            | Self::ExtensionSaveLinked { .. }
            | Self::DeskLogin { .. }
            | Self::DeskLogout { .. }
            | Self::ClassesList
            | Self::ClassGet { .. }
            | Self::ClassRouteOptions
            | Self::ClassCreate { .. }
            | Self::ClassUpdate { .. }
            | Self::ClassDelete { .. }
            | Self::QueuesList
            | Self::QueueGet { .. }
            | Self::QueueBlockers { .. }
            | Self::QueueMemberOptions
            | Self::QueueCreate { .. }
            | Self::QueueUpdate { .. }
            | Self::QueueDelete { .. }
            | Self::TrunksList
            | Self::TrunkGet { .. }
            | Self::TrunkBlockers { .. }
            | Self::TrunkCreate { .. }
            | Self::TrunkUpdate { .. }
            | Self::TrunkDelete { .. }
            | Self::TrunkRequestApproval { .. }
            | Self::TrunkPricing { .. }
            | Self::TrunkTariffSet { .. }
            | Self::TrunkLimitSet { .. }
            | Self::SchedulesList
            | Self::ScheduleGet { .. }
            | Self::SchedulePreview { .. }
            | Self::ScheduleCreate { .. }
            | Self::ScheduleUpdate { .. }
            | Self::ScheduleDelete { .. }
            | Self::ScheduleCreateHolidays { .. }
            | Self::OutboundRoutesList
            | Self::OutboundRouteGet { .. }
            | Self::OutboundRouteOptions
            | Self::OutboundRouteCreate { .. }
            | Self::OutboundRouteUpdate { .. }
            | Self::OutboundRouteDelete { .. }
            | Self::OutboundRouteMove { .. }
            | Self::InboundRoutesList
            | Self::InboundRouteGet { .. }
            | Self::InboundRouteOptions
            | Self::InboundRouteCreate { .. }
            | Self::InboundRouteUpdate { .. }
            | Self::InboundRouteDelete { .. }
            | Self::InboundRouteRules { .. }
            | Self::InboundRulesSet { .. }
            | Self::InboundRulesReorder { .. }
            | Self::OutboundRouteRules { .. }
            | Self::OutboundRulesSet { .. }
            | Self::OutboundRulesReorder { .. }
            | Self::OutboundFallbackSet { .. }
            | Self::ActiveCallsList
            | Self::TenantDashboardCounts
            | Self::CdrSearch { .. }
            | Self::CdrSetView { .. }
            | Self::TenantSettingsGet
            | Self::TenantSettingsUpdate { .. }
            | Self::TenantTimezoneGet
            | Self::TenantTimezoneSet { .. }
            | Self::SoundsList
            | Self::SoundGet { .. }
            | Self::SoundCreate { .. }
            | Self::SoundUpdate { .. }
            | Self::SoundDelete { .. }
            | Self::SoundUploadPath { .. }
            | Self::IvrsList
            | Self::IvrGet { .. }
            | Self::IvrOptions
            | Self::IvrSave { .. }
            | Self::IvrDelete { .. }
            | Self::RingGroupsList
            | Self::RingGroupGet { .. }
            | Self::RingGroupOptions
            | Self::RingGroupSave { .. }
            | Self::RingGroupDelete { .. }
            | Self::QueueAppGet { .. }
            | Self::QueueAppOptions
            | Self::QueueAppSave { .. }
            | Self::QueueLive { .. }
            | Self::QueueAgentAction { .. }
            | Self::FollowMeGet { .. }
            | Self::FollowMeOptions
            | Self::FollowMeSave { .. }
            | Self::FollowMeClear { .. }
            | Self::FollowMeSetActive { .. }
            | Self::PresenceList
            | Self::PresenceGet { .. }
            | Self::PresenceSetDnd { .. }
            | Self::PresenceSetStatus { .. }
            | Self::ParkingLotsList
            | Self::ParkingLotGet { .. }
            | Self::ParkingLotOptions
            | Self::ParkingLotSave { .. }
            | Self::ParkingLotDelete { .. }
            | Self::ParkingLive { .. }
            | Self::PageGroupsList
            | Self::PageGroupGet { .. }
            | Self::PageGroupOptions
            | Self::PageGroupSave { .. }
            | Self::PageGroupDelete { .. }
            | Self::SecretaryFilterGet { .. }
            | Self::SecretaryFilterSave { .. }
            | Self::SecretaryFilterClear { .. }
            | Self::SecretaryFilterSetActive { .. }
            | Self::TrunkForeignCliSet { .. }
            | Self::TenantLanguageGet
            | Self::TenantLanguageSet { .. }
            | Self::InboundRouteRefused { .. }
            | Self::VoicemailBoxesList
            | Self::VoicemailMessages { .. }
            | Self::VoicemailMarkRead { .. }
            | Self::VoicemailMessageDelete { .. }
            | Self::ConferenceRoomsList
            | Self::ConferenceLive { .. }
            | Self::ConferenceParticipant { .. }
            | Self::ConferenceRoomAction { .. }
            | Self::RecordingsList
            | Self::RecordingGet { .. }
            | Self::RecordingDelete { .. }
            | Self::RecordOptionsGet { .. }
            | Self::RecordOptionsSet { .. }
            | Self::RecordedSave { .. }
            | Self::PhonesList
            | Self::PhoneGet { .. }
            | Self::PhoneCreate { .. }
            | Self::PhoneUpdate { .. }
            | Self::PhoneDelete { .. }
            | Self::ProvisioningGet
            | Self::ProvisioningSet { .. }
            | Self::ProvisioningRotate { .. }
            | Self::ProvisioningUnknownList
            | Self::ProvisioningUnknownDelete { .. }
            | Self::PhoneModels
            | Self::PhoneKeysGet { .. }
            | Self::PhoneKeysSet { .. }
            | Self::PhoneTemplatesList
            | Self::PhoneTemplateGet { .. }
            | Self::PhoneTemplateSet { .. }
            | Self::PhoneTemplateDelete { .. }
            | Self::PhoneFilesList
            | Self::PhoneFileGet { .. }
            | Self::PhoneFilePreview { .. }
            | Self::PhoneFileDelete { .. }
            | Self::FirmwareList
            | Self::FirmwareChoiceSet { .. }
            | Self::ContactsList { .. }
            | Self::ContactGet { .. }
            | Self::ContactSave { .. }
            | Self::ContactDelete { .. }
            | Self::ContactsDelete { .. }
            | Self::ContactLookup { .. }
            | Self::ContactsImportPath { .. }
            | Self::ContactsExportPath { .. }
            | Self::ContactsSettingsGet
            | Self::ContactsSettingsSet { .. }
            | Self::DirectorySettingsGet
            | Self::DirectorySettingsSet { .. }
            | Self::UsersList { .. }
            | Self::UserGet { .. }
            | Self::UserCreate { .. }
            | Self::UserUpdate { .. }
            | Self::UserDelete { .. }
            | Self::UserSetRoles { .. }
            | Self::UserResetPassword { .. }
            | Self::RolesList
            | Self::RoleGet { .. }
            | Self::RoleCreate { .. }
            | Self::RoleUpdate { .. }
            | Self::RoleDelete { .. }
            | Self::ModuleCatalog
            | Self::PasswordChange { .. }
            | Self::ApplicationsList { .. }
            | Self::ApplicationGet { .. }
            | Self::ApplicationCreate { .. }
            | Self::ApplicationUpdate { .. }
            | Self::ApplicationDelete { .. }
            | Self::ApplicationTokenCreate { .. }
            | Self::ApplicationTokenRevoke { .. }
            | Self::MyTokensList { .. }
            | Self::MyTokenGet { .. }
            | Self::MyTokenCreate { .. }
            | Self::MyTokenRevoke { .. }
            | Self::PersonalTokensList { .. }
            | Self::PersonalTokenGet { .. }
            | Self::PersonalTokenRevoke { .. }
            | Self::WebhooksList { .. }
            | Self::WebhookGet { .. }
            | Self::WebhookCreate { .. }
            | Self::WebhookUpdate { .. }
            | Self::WebhookDelete { .. }
            | Self::WebhookRotateSecret { .. }
            | Self::WebhookPing { .. }
            | Self::WebhookDeliveries { .. }
            | Self::WebhookDelivery { .. }
            | Self::WebhookDeliveryRetry { .. }
            | Self::VaultSecretsList { .. }
            | Self::VaultSecretGet { .. }
            | Self::VaultSecretCreate { .. }
            | Self::VaultSecretUpdate { .. }
            | Self::VaultSecretSetValue { .. }
            | Self::VaultSecretDelete { .. }
            | Self::ActuatorsList { .. }
            | Self::ActuatorGet { .. }
            | Self::ActuatorCreate { .. }
            | Self::ActuatorUpdate { .. }
            | Self::ActuatorDelete { .. }
            | Self::ActuatorRunsList { .. }
            | Self::ActuatorRunGet { .. }
            | Self::DynamicRoutesList { .. }
            | Self::DynamicRouteGet { .. }
            | Self::DynamicRouteCreate { .. }
            | Self::DynamicRouteUpdate { .. }
            | Self::DynamicRouteDelete { .. }
            | Self::DynamicRouteRunsList { .. }
            | Self::DynamicRouteRunGet { .. }
            | Self::ScriptsList { .. }
            | Self::ScriptGet { .. }
            | Self::ScriptCreate { .. }
            | Self::ScriptUpdate { .. }
            | Self::ScriptDelete { .. }
            | Self::ScriptCheck { .. }
            | Self::ScriptSandbox => false,
        }
    }
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ClientMsg {
    Hello {
        version: u32,
    },
    Login {
        tenant: Option<String>,
        username: String,
        password: String,
    },
    Logout,
    Call {
        id: u64,
        op: Op,
    },
    SubscribeLog {
        kind: LogKind,
    },
    UnsubscribeLog {
        kind: LogKind,
    },
}

impl fmt::Debug for ClientMsg {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Hello { version } => f.debug_struct("Hello").field("version", version).finish(),
            Self::Login {
                tenant, username, ..
            } => f
                .debug_struct("Login")
                .field("tenant", tenant)
                .field("username", username)
                .field("password", &"<oscurata>")
                .finish(),
            Self::Logout => f.write_str("Logout"),
            Self::Call { id, op } => f
                .debug_struct("Call")
                .field("id", id)
                .field("op", op)
                .finish(),
            Self::SubscribeLog { kind } => {
                f.debug_struct("SubscribeLog").field("kind", kind).finish()
            }
            Self::UnsubscribeLog { kind } => f
                .debug_struct("UnsubscribeLog")
                .field("kind", kind)
                .finish(),
        }
    }
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub enum ServerMsg {
    Hello {
        version: u32,
        mode: ServiceMode,
    },
    LoginOk {
        identity: Identity,
    },
    LoginFailed {
        message: String,
    },
    Reply {
        id: u64,
        result: Result<serde_json::Value, ManageError>,
    },
    LogLines {
        kind: LogKind,
        lines: Vec<String>,
        reset: bool,
    },
    Bye {
        message: String,
    },
}

/// Senza il contenuto di `Reply.result` (può contenere una password SIP) né
/// le righe dei log: solo quante sono.
impl fmt::Debug for ServerMsg {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Hello { version, mode } => f
                .debug_struct("Hello")
                .field("version", version)
                .field("mode", mode)
                .finish(),
            Self::LoginOk { identity } => f
                .debug_struct("LoginOk")
                .field("identity", identity)
                .finish(),
            Self::LoginFailed { message } => f
                .debug_struct("LoginFailed")
                .field("message", message)
                .finish(),
            Self::Reply { id, result } => {
                let result: Result<&str, &ManageError> = match result {
                    Ok(_) => Ok("<value>"),
                    Err(error) => Err(error),
                };
                f.debug_struct("Reply")
                    .field("id", id)
                    .field("result", &result)
                    .finish()
            }
            Self::LogLines { kind, lines, reset } => f
                .debug_struct("LogLines")
                .field("kind", kind)
                .field("lines", &lines.len())
                .field("reset", reset)
                .finish(),
            Self::Bye { message } => f.debug_struct("Bye").field("message", message).finish(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::BufReader;
    use yggdrasil_ui::server::RuleSettings;
    use yggdrasil_wire::destination::{Destination, DestinationKind};

    fn ext() -> ExtensionInput {
        ExtensionInput {
            encryption: "nessuna".into(),
            number: "101".into(),
            display_name: "Anna".into(),
            outbound_caller_id: String::new(),
        }
    }

    fn target() -> PlatformTrunkTarget {
        PlatformTrunkTarget {
            tenant: "acme".into(),
            name: "t1".into(),
            host: "sip.example.com".into(),
            port: "5060".into(),
        }
    }

    fn client_samples() -> Vec<ClientMsg> {
        vec![
            ClientMsg::Hello { version: 1 },
            ClientMsg::Login {
                tenant: Some("acme".into()),
                username: "admin".into(),
                password: "segreto".into(),
            },
            ClientMsg::Login {
                tenant: None,
                username: "root".into(),
                password: "x".into(),
            },
            ClientMsg::Logout,
            ClientMsg::Call {
                id: 7,
                op: Op::ExtensionCreate { input: ext() },
            },
            ClientMsg::Call {
                id: 8,
                op: Op::ExtensionsList,
            },
            ClientMsg::Call {
                id: 9,
                op: Op::OutboundRouteMove {
                    name: "r".into(),
                    direction: "up".into(),
                },
            },
            ClientMsg::Call {
                id: 10,
                op: Op::PlatformTrunkReject {
                    target: target(),
                    reason: "no".into(),
                },
            },
            ClientMsg::Call {
                id: 11,
                op: Op::TrunkCreate {
                    input: TrunkInput {
                        transport: "udp".into(),
                        encryption: "nessuna".into(),
                        name: "t".into(),
                        display_name: "T".into(),
                        host: "h".into(),
                        port: "5060".into(),
                        auth_mode: "registration".into(),
                        username: "u".into(),
                        password: "p".into(),
                        caller_id: String::new(),
                    },
                },
            },
            ClientMsg::Call {
                id: 12,
                op: Op::AsteriskStart,
            },
            ClientMsg::SubscribeLog {
                kind: LogKind::Asterisk,
            },
            ClientMsg::UnsubscribeLog {
                kind: LogKind::Yggdrasil,
            },
        ]
    }

    fn server_samples() -> Vec<ServerMsg> {
        vec![
            ServerMsg::Hello {
                version: 1,
                mode: ServiceMode::Setup,
            },
            ServerMsg::LoginOk {
                identity: Identity::Platform {
                    username: "root".into(),
                },
            },
            ServerMsg::LoginOk {
                identity: Identity::Tenant {
                    tenant: "acme".into(),
                    username: "admin".into(),
                    permissions: Permissions::default(),
                    must_change_password: false,
                },
            },
            ServerMsg::LoginFailed {
                message: "no".into(),
            },
            ServerMsg::Reply {
                id: 1,
                result: Ok(serde_json::json!({"a": [1, 2]})),
            },
            ServerMsg::Reply {
                id: 2,
                result: Err(ManageError::general("errore")),
            },
            ServerMsg::LogLines {
                kind: LogKind::Yggdrasil,
                lines: vec!["a".into(), "b".into()],
                reset: true,
            },
            ServerMsg::Bye {
                message: "ciao".into(),
            },
        ]
    }

    #[tokio::test]
    async fn round_trip_client_msgs() {
        let mut wire = Vec::new();
        for m in client_samples() {
            write_frame(&mut wire, &m).await.unwrap();
        }
        let mut r = BufReader::new(wire.as_slice());
        for m in client_samples() {
            let got: ClientMsg = read_frame(&mut r).await.unwrap().unwrap();
            assert_eq!(got, m);
        }
        assert!(read_frame::<_, ClientMsg>(&mut r).await.unwrap().is_none());
    }

    #[tokio::test]
    async fn round_trip_server_msgs() {
        let mut wire = Vec::new();
        for m in server_samples() {
            write_frame(&mut wire, &m).await.unwrap();
        }
        assert_eq!(wire.iter().filter(|b| **b == b'\n').count(), 8);
        let mut r = BufReader::new(wire.as_slice());
        for m in server_samples() {
            let got: ServerMsg = read_frame(&mut r).await.unwrap().unwrap();
            assert_eq!(got, m);
        }
    }

    /// Le operazioni di orari, regole, listini e fuso orario hanno il nome
    /// della server function della web (il servizio esegue quella).
    #[test]
    fn routing_ops_have_the_names_of_the_web_functions() {
        let wire = serde_json::to_value(Op::InboundRulesReorder {
            name: "centralino".into(),
            rules: "[]".into(),
        })
        .unwrap();
        assert_eq!(
            wire,
            serde_json::json!({"op": "inbound_rules_reorder", "name": "centralino", "rules": "[]"})
        );
        let names: Vec<&str> = all_ops().iter().map(Op::name).collect();
        for name in [
            "schedules_list",
            "schedule_get",
            "schedule_preview",
            "schedule_create",
            "schedule_update",
            "schedule_delete",
            "schedule_create_holidays",
            "inbound_route_rules",
            "inbound_rules_set",
            "inbound_rules_reorder",
            "outbound_route_rules",
            "outbound_rules_set",
            "outbound_rules_reorder",
            "outbound_fallback_set",
            "trunk_pricing",
            "trunk_tariff_set",
            "trunk_limit_set",
            "tenant_timezone_get",
            "tenant_timezone_set",
        ] {
            assert!(names.contains(&name), "{name}");
        }
    }

    /// Le operazioni delle applicazioni di chiamata hanno il nome della
    /// server function; solo il caricamento aspetta più a lungo.
    #[test]
    fn call_app_ops_have_the_names_of_the_web_functions() {
        let names: Vec<&str> = all_ops().iter().map(Op::name).collect();
        for name in [
            "sounds_list",
            "sound_create",
            "ivr_save",
            "ring_group_save",
            "queue_app_save",
            "queue_live",
            "queue_agent_action",
            "follow_me_save",
            "follow_me_set_active",
            "parking_lot_save",
            "parking_live",
            "page_group_save",
            "secretary_filter_save",
            "secretary_filter_set_active",
            "trunk_foreign_cli_set",
            "tenant_language_set",
            "inbound_route_refused",
        ] {
            assert!(names.contains(&name), "{name}");
        }
        for op in all_ops() {
            assert_eq!(
                op.long_timeout().is_some(),
                matches!(
                    op.name(),
                    "sound_upload_path"
                        | "platform_backup_restore"
                        | "contacts_import_path"
                        | "contacts_export_path"
                ),
                "{}",
                op.name()
            );
        }
    }

    #[test]
    fn op_wire_format() {
        let v = serde_json::to_value(Op::ExtensionGet { number: "1".into() }).unwrap();
        assert_eq!(v, serde_json::json!({"op": "extension_get", "number": "1"}));
        let v = serde_json::to_value(Op::AsteriskStop).unwrap();
        assert_eq!(v, serde_json::json!({"op": "asterisk_stop"}));
    }

    fn s() -> String {
        String::new()
    }

    /// Una `Op` per variante (con `password` del trunk valorizzata).
    fn all_ops() -> Vec<Op> {
        let queue = || QueueInput {
            number: s(),
            display_name: s(),
            strategy: s(),
            members: s(),
        };
        let trunk = || TrunkInput {
            transport: "udp".into(),
            encryption: "nessuna".into(),
            name: s(),
            display_name: s(),
            host: s(),
            port: s(),
            auth_mode: s(),
            username: s(),
            password: "segretissimo".into(),
            caller_id: s(),
        };
        let outbound = || OutboundRouteInput {
            name: s(),
            priority: s(),
            pattern: s(),
            strip: s(),
            prepend: s(),
            trunk: s(),
            caller_id: s(),
        };
        let settings = || ExtensionSettingsInput {
            encryption: "nessuna".into(),
            number: s(),
            display_name: s(),
            outbound_caller_id: s(),
            class_of_service: s(),
            max_devices: s(),
            mobile_number: s(),
            mobile_mode: s(),
            mobile_delay: s(),
            hot_desk: s(),
            can_record_sounds: s(),
            allowed_networks: Some(s()),
            webrtc: Some(true),
        };
        let class = || ClassInput {
            name: s(),
            description: s(),
            allowed_routes: s(),
        };
        let schedule = || ScheduleInput {
            name: s(),
            description: s(),
            rules: s(),
        };
        let inbound = || InboundRouteInput {
            name: s(),
            trunk: s(),
            did: s(),
            destination_type: s(),
            destination_number: s(),
            destination_priority: None,
            external_class: None,
            full_editor: false,
        };
        vec![
            Op::TenantSystemStatus,
            Op::PlatformSystemStatus,
            Op::AsteriskStart,
            Op::AsteriskStop,
            Op::ExtensionsList,
            Op::ExtensionGet { number: s() },
            Op::ExtensionBlockers { number: s() },
            Op::ExtensionCreate { input: ext() },
            Op::ExtensionUpdate { input: ext() },
            Op::ExtensionDelete { number: s() },
            Op::ExtensionRegeneratePassword { number: s() },
            Op::ExtensionFormOptions,
            Op::ExtensionSave {
                input: Box::new(settings()),
            },
            Op::ExtensionSetPin {
                number: s(),
                pin: Pin("4321".into()),
            },
            Op::ExtensionClearPin { number: s() },
            Op::ExtensionLinkableUsers,
            Op::ExtensionLinkSet {
                number: s(),
                user_id: Some(s()),
            },
            Op::ExtensionSaveLinked {
                save: Box::new(Op::ExtensionsList),
                number: s(),
                user_id: None,
            },
            Op::DeskLogin {
                desk: s(),
                user: s(),
            },
            Op::DeskLogout { desk: s() },
            Op::ClassesList,
            Op::ClassGet { name: s() },
            Op::ClassRouteOptions,
            Op::ClassCreate { input: class() },
            Op::ClassUpdate { input: class() },
            Op::ClassDelete { name: s() },
            Op::QueuesList,
            Op::QueueGet { number: s() },
            Op::QueueBlockers { number: s() },
            Op::QueueMemberOptions,
            Op::QueueCreate { input: queue() },
            Op::QueueUpdate { input: queue() },
            Op::QueueDelete { number: s() },
            Op::TrunksList,
            Op::TrunkGet { name: s() },
            Op::TrunkBlockers { name: s() },
            Op::TrunkCreate { input: trunk() },
            Op::TrunkUpdate { input: trunk() },
            Op::TrunkDelete { name: s() },
            Op::TrunkRequestApproval { name: s() },
            Op::TrunkPricing { name: s() },
            Op::TrunkTariffSet {
                name: s(),
                tariff: s(),
            },
            Op::TrunkLimitSet {
                name: s(),
                max_channels: s(),
            },
            Op::SchedulesList,
            Op::ScheduleGet { name: s() },
            Op::SchedulePreview { name: s() },
            Op::ScheduleCreate { input: schedule() },
            Op::ScheduleUpdate { input: schedule() },
            Op::ScheduleDelete { name: s() },
            Op::ScheduleCreateHolidays { name: s() },
            Op::OutboundRoutesList,
            Op::OutboundRouteGet { name: s() },
            Op::OutboundRouteOptions,
            Op::OutboundRouteCreate { input: outbound() },
            Op::OutboundRouteUpdate { input: outbound() },
            Op::OutboundRouteDelete { name: s() },
            Op::OutboundRouteMove {
                name: s(),
                direction: s(),
            },
            Op::InboundRoutesList,
            Op::InboundRouteGet { name: s() },
            Op::InboundRouteOptions,
            Op::InboundRouteCreate { input: inbound() },
            Op::InboundRouteUpdate { input: inbound() },
            Op::InboundRouteDelete { name: s() },
            Op::InboundRouteRules { name: s() },
            Op::InboundRulesSet {
                name: s(),
                rules: s(),
            },
            Op::InboundRulesReorder {
                name: s(),
                rules: s(),
            },
            Op::OutboundRouteRules { name: s() },
            Op::OutboundRulesSet {
                name: s(),
                rules: s(),
            },
            Op::OutboundRulesReorder {
                name: s(),
                rules: s(),
            },
            Op::OutboundFallbackSet {
                name: s(),
                trunks: s(),
                strategy: s(),
            },
            Op::ActiveCallsList,
            Op::PlatformActiveCalls,
            Op::TenantDashboardCounts,
            Op::PlatformDashboardCounts,
            Op::PlatformIpTrunks,
            Op::PlatformTrunkApprove { target: target() },
            Op::PlatformTrunkReject {
                target: target(),
                reason: s(),
            },
            Op::PlatformTrunkRevoke {
                target: target(),
                reason: s(),
            },
            Op::PlatformSecurityNetworks,
            Op::PlatformSecurityNetworkAdd {
                entry: NetworkInput {
                    network: s(),
                    zone: s(),
                    note: s(),
                },
            },
            Op::PlatformSecurityNetworkRemove { network: s() },
            Op::PlatformSecurityAccessSet {
                access: AccessView {
                    sip: s(),
                    web_tenant: s(),
                    web_piattaforma: s(),
                    provisioning: "tutti".into(),
                },
            },
            Op::PlatformSecurityBans { history: true },
            Op::PlatformSecurityBanAdd {
                ip: s(),
                duration_s: 3600,
                scope: s(),
            },
            Op::PlatformSecurityBanRemove { id: s() },
            Op::PlatformSecurityEvents,
            Op::PlatformSecuritySettingsSet {
                input: DetectionSettings {
                    sip_password: RuleSettings {
                        enabled: true,
                        threshold: 5,
                        window_min: 10,
                    },
                    sip_scan: RuleSettings {
                        enabled: true,
                        threshold: 10,
                        window_min: 10,
                    },
                    web_login: RuleSettings {
                        enabled: false,
                        threshold: 8,
                        window_min: 10,
                    },
                    prov_scan: RuleSettings::default(),
                    ban_base_s: 3600,
                    ban_max_s: 86_400,
                    recidive_s: 604_800,
                },
            },
            Op::PlatformSecurityCheck,
            Op::PlatformBackupStatus,
            Op::PlatformBackupSettingsSet {
                input: BackupSettingsView::default(),
            },
            Op::PlatformBackupRun,
            Op::PlatformBackupDelete { name: s() },
            Op::PlatformBackupRestore {
                name: s(),
                tenant: s(),
            },
            Op::SipTlsGet,
            Op::SipTlsSet {
                enabled: true,
                restart: false,
            },
            Op::SipTlsReload,
            Op::CdrSearch {
                query: CdrQuery::default(),
            },
            Op::CdrSetView {
                view: PathViewChoice::Table,
            },
            Op::TenantSettingsGet,
            Op::TenantSettingsUpdate {
                input: TenantSettingsForm {
                    retention_months: 12,
                    mask_external_names: false,
                    default_country: s(),
                    countries: Vec::new(),
                },
            },
            Op::TenantTimezoneGet,
            Op::TenantTimezoneSet { timezone: s() },
            Op::SoundsList,
            Op::SoundGet { name: s() },
            Op::SoundCreate {
                name: s(),
                description: s(),
                phone_code: s(),
            },
            Op::SoundUpdate {
                name: s(),
                description: s(),
                phone_code: s(),
            },
            Op::SoundDelete { name: s() },
            Op::SoundUploadPath {
                name: s(),
                file: s(),
            },
            Op::IvrsList,
            Op::IvrGet { name: s() },
            Op::IvrOptions,
            Op::IvrSave {
                creating: true,
                payload: s(),
            },
            Op::IvrDelete { name: s() },
            Op::RingGroupsList,
            Op::RingGroupGet { name: s() },
            Op::RingGroupOptions,
            Op::RingGroupSave {
                creating: true,
                payload: s(),
            },
            Op::RingGroupDelete { name: s() },
            Op::QueueAppGet { number: s() },
            Op::QueueAppOptions,
            Op::QueueAppSave {
                number: s(),
                payload: s(),
            },
            Op::QueueLive { number: s() },
            Op::QueueAgentAction {
                number: s(),
                extension: s(),
                action: s(),
            },
            Op::FollowMeGet { number: s() },
            Op::FollowMeOptions,
            Op::FollowMeSave {
                number: s(),
                payload: s(),
            },
            Op::FollowMeClear { number: s() },
            Op::PresenceList,
            Op::PresenceGet { number: s() },
            Op::PresenceSetDnd {
                number: s(),
                dnd: true,
            },
            Op::PresenceSetStatus {
                number: s(),
                status: s(),
            },
            Op::FollowMeSetActive {
                number: s(),
                active: true,
            },
            Op::ParkingLotsList,
            Op::ParkingLotGet { name: s() },
            Op::ParkingLotOptions,
            Op::ParkingLotSave {
                creating: true,
                payload: s(),
            },
            Op::ParkingLotDelete { name: s() },
            Op::ParkingLive { name: s() },
            Op::PageGroupsList,
            Op::PageGroupGet { name: s() },
            Op::PageGroupOptions,
            Op::PageGroupSave {
                creating: true,
                payload: s(),
            },
            Op::PageGroupDelete { name: s() },
            Op::SecretaryFilterGet { number: s() },
            Op::SecretaryFilterSave {
                number: s(),
                payload: s(),
            },
            Op::SecretaryFilterClear { number: s() },
            Op::SecretaryFilterSetActive {
                number: s(),
                active: true,
            },
            Op::TrunkForeignCliSet {
                name: s(),
                accepts: true,
            },
            Op::TenantLanguageGet,
            Op::TenantLanguageSet { language: s() },
            Op::InboundRouteRefused { name: s() },
            Op::VoicemailBoxesList,
            Op::VoicemailMessages { number: s() },
            Op::VoicemailMarkRead {
                number: s(),
                message: MessageRef {
                    folder: Folder::Inbox,
                    index: 0,
                    id: s(),
                },
            },
            Op::VoicemailMessageDelete {
                number: s(),
                message: MessageRef {
                    folder: Folder::Old,
                    index: 1,
                    id: s(),
                },
            },
            Op::ConferenceRoomsList,
            Op::ConferenceLive { number: s() },
            Op::ConferenceParticipant {
                number: s(),
                channel: s(),
                action: ParticipantAction::Kick,
            },
            Op::ConferenceRoomAction {
                number: s(),
                action: RoomAction::End,
            },
            Op::RecordingsList,
            Op::RecordingGet { id: s() },
            Op::RecordingDelete { id: s() },
            Op::RecordOptionsGet {
                target: RecordTarget::Queue,
                key: s(),
            },
            Op::RecordOptionsSet {
                target: RecordTarget::Extension,
                key: s(),
                options: RecordOptions::default(),
            },
            Op::RecordedSave {
                save: Box::new(Op::QueuesList),
                target: RecordTarget::InboundRoute,
                key: s(),
                options: RecordOptions::default(),
            },
            Op::PhonesList,
            Op::PhoneGet { mac: s() },
            Op::PhoneCreate {
                input: PhoneForm::default(),
            },
            Op::PhoneUpdate {
                mac: s(),
                input: PhoneForm::default(),
            },
            Op::PhoneDelete { mac: s() },
            Op::ProvisioningGet,
            Op::ProvisioningSet {
                input: ProvisioningForm::default(),
            },
            Op::ProvisioningRotate { immediate: true },
            Op::ProvisioningUnknownList,
            Op::ProvisioningUnknownDelete { mac: s() },
            Op::PlatformProvisioningGet,
            Op::PlatformProvisioningSet {
                input: PlatformProvisioningForm::default(),
            },
            Op::TftpGet,
            Op::TftpSet {
                enabled: true,
                port: Some(6969),
            },
            Op::PhoneModels,
            Op::PhoneKeysGet { mac: s() },
            Op::PhoneKeysSet {
                mac: s(),
                input: KeysForm::default(),
            },
            Op::PhoneTemplatesList,
            Op::PhoneTemplateGet {
                vendor: s(),
                model: s(),
            },
            Op::PhoneTemplateSet {
                vendor: s(),
                model: s(),
                keys: vec![KeyRow::default()],
            },
            Op::PhoneTemplateDelete {
                vendor: s(),
                model: s(),
            },
            Op::PhoneFilesList,
            Op::PhoneFileGet {
                vendor: s(),
                model: s(),
            },
            Op::PhoneFilePreview {
                vendor: s(),
                model: s(),
                mac: Some(s()),
            },
            Op::PhoneFileDelete {
                vendor: s(),
                model: s(),
            },
            Op::FirmwareList,
            Op::FirmwareChoiceSet {
                vendor: s(),
                model: s(),
                choice: FirmwareChoice::Version { version: s() },
            },
            Op::FirmwareLibrary,
            Op::FirmwareDefaultSet {
                vendor: s(),
                model: s(),
                version: None,
            },
            Op::FirmwareDelete { short_id: s() },
            Op::ContactsList { q: s(), page: 0 },
            Op::ContactGet { id: s() },
            Op::ContactSave {
                id: Some(s()),
                payload: s(),
            },
            Op::ContactDelete { id: s() },
            Op::ContactsDelete { ids: vec![s()] },
            Op::ContactLookup { number: s() },
            Op::ContactsImportPath {
                file: s(),
                mode: ImportMode::Sostituisci,
                dry_run: true,
            },
            Op::ContactsExportPath { q: s() },
            Op::ContactsSettingsGet,
            Op::ContactsSettingsSet {
                caller_name: CallerNameMode::SeManca,
            },
            Op::DirectorySettingsGet,
            Op::DirectorySettingsSet {
                settings: DirectoryForm::default(),
            },
            Op::UsersList { q: s(), after: s() },
            Op::UserGet { id: s() },
            Op::UserCreate {
                input: UserInput::default(),
            },
            Op::UserUpdate {
                id: s(),
                input: UserUpdateInput::default(),
            },
            Op::UserDelete { id: s() },
            Op::UserSetRoles {
                id: s(),
                roles: vec![s()],
            },
            Op::UserResetPassword {
                id: s(),
                password: Secret(s()),
            },
            Op::RolesList,
            Op::RoleGet { slug: s() },
            Op::RoleCreate {
                input: RoleInput::default(),
            },
            Op::RoleUpdate {
                input: RoleInput::default(),
            },
            Op::RoleDelete { slug: s() },
            Op::ModuleCatalog,
            Op::PasswordChange {
                current_password: Secret(s()),
                new_password: Secret(s()),
            },
            Op::PlatformTenantUsersList { slug: s() },
            Op::PlatformTenantUserCreate {
                slug: s(),
                input: UserInput::default(),
            },
            Op::PlatformTenantUserSetRoles {
                slug: s(),
                id: s(),
                roles: vec![s()],
            },
            Op::PlatformTenantUserResetPassword {
                slug: s(),
                id: s(),
                password: Secret(s()),
            },
            Op::ApplicationsList { q: s(), after: s() },
            Op::ApplicationGet { id: s() },
            Op::ApplicationCreate {
                input: ApplicationInput::default(),
            },
            Op::ApplicationUpdate {
                id: s(),
                input: ApplicationUpdateInput::default(),
            },
            Op::ApplicationDelete { id: s() },
            Op::ApplicationTokenCreate {
                id: s(),
                input: TokenInput::default(),
            },
            Op::ApplicationTokenRevoke {
                id: s(),
                token_id: s(),
            },
            Op::WebhooksList { app_id: s() },
            Op::WebhookGet {
                app_id: s(),
                webhook_id: s(),
            },
            Op::WebhookCreate {
                app_id: s(),
                input: WebhookInput::default(),
            },
            Op::WebhookUpdate {
                app_id: s(),
                webhook_id: s(),
                input: WebhookUpdateInput::default(),
            },
            Op::WebhookDelete {
                app_id: s(),
                webhook_id: s(),
            },
            Op::WebhookRotateSecret {
                app_id: s(),
                webhook_id: s(),
                keep_previous: true,
            },
            Op::WebhookPing {
                app_id: s(),
                webhook_id: s(),
            },
            Op::WebhookDeliveries {
                app_id: s(),
                webhook_id: s(),
                status: s(),
                after: s(),
            },
            Op::WebhookDelivery {
                app_id: s(),
                webhook_id: s(),
                delivery_id: s(),
            },
            Op::WebhookDeliveryRetry {
                app_id: s(),
                webhook_id: s(),
                delivery_id: s(),
            },
            Op::PlatformWebhookNetworksGet,
            Op::PlatformWebhookNetworksSet {
                networks: vec![WebhookNetworkRow {
                    network: s(),
                    tenants: None,
                }],
            },
            Op::ScriptDbNetworksGet,
            Op::ScriptDbNetworksSet {
                networks: vec![yggdrasil_wire::security::ScriptDbNetworkRow {
                    network: s(),
                    ports: vec![5432],
                    tenants: None,
                }],
            },
            Op::PlatformScriptApprovals {
                tab: s(),
                after: s(),
            },
            Op::PlatformScriptApproval { id: s() },
            Op::PlatformScriptApprove { id: s(), note: s() },
            Op::PlatformScriptRefuse { id: s(), note: s() },
            Op::PlatformScriptRevoke { id: s(), note: s() },
            Op::VaultSecretsList { after: s() },
            Op::VaultSecretGet { id: s() },
            Op::VaultSecretCreate {
                input: NewSecretInput {
                    name: s(),
                    description: s(),
                    kind: s(),
                    username: s(),
                    value: s(),
                },
            },
            Op::VaultSecretUpdate {
                id: s(),
                input: SecretUpdateInput {
                    name: s(),
                    description: s(),
                    username: s(),
                },
            },
            Op::VaultSecretSetValue {
                id: s(),
                value: Secret(s()),
            },
            Op::VaultSecretDelete { id: s() },
            Op::ActuatorsList { after: s() },
            Op::ActuatorGet { id: s() },
            Op::ActuatorCreate {
                number: s(),
                name: s(),
                description: s(),
            },
            Op::ActuatorUpdate {
                id: s(),
                patch: ActuatorPatchInput::default(),
            },
            Op::ActuatorDelete { id: s() },
            Op::ActuatorRunsList {
                id: s(),
                after: s(),
                outcome: s(),
            },
            Op::ActuatorRunGet {
                id: s(),
                run_id: s(),
            },
            Op::DynamicRoutesList { after: s() },
            Op::DynamicRouteGet { id: s() },
            Op::DynamicRouteCreate {
                input: DynamicRouteInput {
                    name: s(),
                    description: s(),
                    enabled: true,
                    fallback: Destination::new(DestinationKind::Hangup, ""),
                    external_class: None,
                    limits: None,
                    steps: Vec::new(),
                },
            },
            Op::DynamicRouteUpdate {
                id: s(),
                patch: DynamicRoutePatchInput::default(),
            },
            Op::DynamicRouteDelete { id: s() },
            Op::DynamicRouteRunsList {
                id: s(),
                after: s(),
                outcome: s(),
            },
            Op::DynamicRouteRunGet {
                id: s(),
                run_id: s(),
            },
            Op::ScriptsList { after: s() },
            Op::ScriptGet { id: s() },
            Op::ScriptCreate {
                input: ScriptInput {
                    name: s(),
                    description: s(),
                    language: Default::default(),
                    code: s(),
                    network: Vec::new(),
                    credentials: Vec::new(),
                    exec: Vec::new(),
                    databases: Vec::new(),
                },
            },
            Op::ScriptUpdate {
                id: s(),
                patch: ScriptPatchInput::default(),
            },
            Op::ScriptDelete { id: s() },
            Op::ScriptCheck {
                code: s(),
                language: Default::default(),
            },
            Op::ScriptSandbox,
            Op::MyTokensList { after: s() },
            Op::MyTokenGet { id: s() },
            Op::MyTokenCreate {
                input: NewPersonalTokenInput {
                    label: s(),
                    days: 90,
                    all_permissions: true,
                    grants: Vec::new(),
                    me_access: true,
                },
            },
            Op::MyTokenRevoke { id: s() },
            Op::PersonalTokensList {
                user_id: s(),
                status: s(),
                after: s(),
            },
            Op::PersonalTokenGet { id: s() },
            Op::PersonalTokenRevoke { id: s() },
        ]
    }

    #[test]
    fn op_name_is_the_wire_tag_for_every_variant() {
        let ops = all_ops();
        assert_eq!(ops.len(), 285);
        let mut names = std::collections::HashSet::new();
        for op in ops {
            let wire = serde_json::to_value(&op).unwrap();
            assert_eq!(Some(op.name()), wire["op"].as_str(), "{op:?}");
            assert!(names.insert(op.name()), "nome ripetuto: {}", op.name());
        }
    }

    fn webhook_row() -> yggdrasil_ui::server::WebhookRow {
        yggdrasil_ui::server::WebhookRow {
            id: "w1".to_string(),
            url_display: "https://crm.example.com/hook".to_string(),
            events_count: 3,
            groups: vec!["call".to_string()],
            status: "active".to_string(),
            last_delivery_at: Some(1_700_000_000),
            last_delivery_ok: Some(true),
        }
    }

    /// Il segreto `whsec_…` esiste solo nelle risposte di creazione e
    /// rotazione (`CreatedSecretView`): scheda, elenco, registro, consegne e
    /// reti serializzati non hanno nemmeno il campo; l'URL con la query e
    /// il corpo di una consegna non finiscono in nessun `Debug` di `Op`.
    #[test]
    fn secret_only_in_create_and_rotate() {
        use yggdrasil_ui::server::{
            AttemptView, CreatedSecretView, DeliveriesPage, DeliveryDetailView, DeliveryRow,
            EventChoice, WebhookDetail, WebhooksView,
        };
        let delivery = DeliveryRow {
            id: "d1".to_string(),
            kind: "event".to_string(),
            event_type: "call.ended".to_string(),
            status: "failed".to_string(),
            created_at: 1_700_000_000,
            next_attempt_at: None,
            attempts_count: 1,
            last_status_code: Some(500),
            last_error: Some("http_status".to_string()),
        };
        let choices = vec![EventChoice {
            name: "call.ended".to_string(),
            allowed: true,
            reason: None,
        }];
        let others = [
            serde_json::to_value(WebhooksView {
                webhooks: vec![webhook_row()],
                choices: choices.clone(),
                can_act: true,
            }),
            serde_json::to_value(WebhookDetail {
                row: webhook_row(),
                application_name: "crm".to_string(),
                url: "https://crm.example.com/hook?k=1".to_string(),
                description: None,
                events: vec!["*".to_string()],
                enabled: true,
                suspended_at: None,
                previous_secret_expires_at: Some(1_700_086_400),
                choices,
                can_act: true,
            }),
            serde_json::to_value(DeliveriesPage {
                items: vec![delivery.clone()],
                next_after: None,
            }),
            serde_json::to_value(DeliveryDetailView {
                row: delivery,
                attempts: vec![AttemptView {
                    at: 1_700_000_000,
                    duration_ms: 12,
                    status_code: Some(500),
                    error: None,
                }],
                error: None,
                payload: Some("{}".to_string()),
                payload_hidden: false,
                can_retry: true,
            }),
            serde_json::to_value(vec![WebhookNetworkRow {
                network: "10.0.0.0/8".to_string(),
                tenants: None,
            }]),
        ];
        for value in others {
            let text = value.unwrap().to_string();
            assert!(!text.contains("\"secret\""), "{text}");
            assert!(!text.contains("whsec_"), "{text}");
        }
        let created = serde_json::to_value(CreatedSecretView {
            webhook: webhook_row(),
            secret: "whsec_ABC".to_string(),
        })
        .unwrap();
        assert_eq!(created["secret"], "whsec_ABC");
        // Nessun `Debug` di un'operazione mostra la query o le credenziali.
        let create = Op::WebhookCreate {
            app_id: s(),
            input: WebhookInput {
                url: "https://u:pw@crm.example.com/hook?token=querysegreta".to_string(),
                description: String::new(),
                events: vec!["*".to_string()],
            },
        };
        let debug = format!("{create:?}");
        for hidden in ["querysegreta", "token=", "pw@", "u:pw"] {
            assert!(!debug.contains(hidden), "{debug}");
        }
    }

    fn token_row() -> yggdrasil_ui::server::PersonalTokenRow {
        yggdrasil_ui::server::PersonalTokenRow {
            id: "0123456789abcdef".to_string(),
            label: Some("cron".to_string()),
            prefix: "yggp_acme_0123456789abcdef".to_string(),
            user_id: "u1".to_string(),
            username: "mrossi".to_string(),
            display_name: "Mario Rossi".to_string(),
            grants_label: "Tutti i miei permessi".to_string(),
            me_access: true,
            expires_at: 1_800_000_000,
            last_used_at: None,
            status: "active".to_string(),
            can_revoke: true,
        }
    }

    /// Il valore `yggp_…` esiste solo nella risposta di creazione
    /// (`CreatedPersonalTokenView`): elenchi e schede serializzati non hanno
    /// nemmeno il campo, e nessun `Debug` lo mostra.
    #[test]
    fn value_only_in_create() {
        use yggdrasil_ui::server::{
            CreatedPersonalTokenView, MyTokensPage, PersonalTokenDetailView, PersonalTokensPage,
            TokenGrantChoice,
        };
        let others = [
            serde_json::to_value(MyTokensPage {
                items: vec![token_row()],
                next_after: None,
                can_create: true,
                choices: vec![TokenGrantChoice {
                    module: "Cdr".to_string(),
                    label: "CDR".to_string(),
                    max_level: "Lettura".to_string(),
                }],
            }),
            serde_json::to_value(PersonalTokensPage {
                items: vec![token_row()],
                next_after: Some("c".to_string()),
                users: vec![("u1".to_string(), "Mario Rossi (mrossi)".to_string())],
            }),
            serde_json::to_value(PersonalTokenDetailView {
                row: token_row(),
                usable: true,
                unusable_reason: None,
                permissions: vec![("CDR".to_string(), "Lettura".to_string())],
            }),
            serde_json::to_value(token_row()),
            serde_json::to_value(()),
            serde_json::to_value(vec![token_row()]),
        ];
        for value in others {
            let text = value.unwrap().to_string();
            assert!(!text.contains("\"value\""), "{text}");
            assert!(!text.contains("yggp_acme_0123456789abcdef_"), "{text}");
        }
        let created = CreatedPersonalTokenView {
            token: token_row(),
            value: "yggp_acme_0123456789abcdef_SEGRETO".to_string(),
        };
        let wire = serde_json::to_value(&created).unwrap();
        assert_eq!(wire["value"], "yggp_acme_0123456789abcdef_SEGRETO");
        assert!(!format!("{created:?}").contains("SEGRETO"));
        // Le operazioni portano solo i dati del modulo: nessun valore.
        let op = Op::MyTokenCreate {
            input: NewPersonalTokenInput {
                label: "cron".to_string(),
                days: 30,
                all_permissions: false,
                grants: vec![("Cdr".to_string(), "Lettura".to_string())],
                me_access: false,
            },
        };
        assert!(!format!("{op:?}").contains("yggp_"));
    }

    /// Nomi di filo dei token personali e forma di una creazione.
    #[test]
    fn personal_token_ops_wire_shape() {
        let wire = serde_json::to_value(Op::PersonalTokensList {
            user_id: "u".into(),
            status: "active".into(),
            after: String::new(),
        })
        .unwrap();
        assert_eq!(
            wire,
            serde_json::json!({"op": "personal_tokens_list", "user_id": "u",
                "status": "active", "after": ""})
        );
        let names: Vec<&str> = all_ops()
            .iter()
            .map(Op::name)
            .filter(|name| name.contains("token") && !name.starts_with("application"))
            .collect();
        assert_eq!(
            names,
            [
                "my_tokens_list",
                "my_token_get",
                "my_token_create",
                "my_token_revoke",
                "personal_tokens_list",
                "personal_token_get",
                "personal_token_revoke",
            ]
        );
        assert!(all_ops().iter().all(|op| !op.is_platform()
            || !op.name().contains("token")
            || op.name().starts_with("platform")));
    }

    /// Nomi di filo del portafoglio credenziali; il valore non finisce in
    /// nessun `Debug` di `Op`.
    #[test]
    fn vault_ops_wire_shape_and_debug_hides_value() {
        let names: Vec<&str> = all_ops()
            .iter()
            .map(Op::name)
            .filter(|name| name.starts_with("vault_"))
            .collect();
        assert_eq!(
            names,
            [
                "vault_secrets_list",
                "vault_secret_get",
                "vault_secret_create",
                "vault_secret_update",
                "vault_secret_set_value",
                "vault_secret_delete",
            ]
        );
        let create = Op::VaultSecretCreate {
            input: NewSecretInput {
                name: "crm".into(),
                description: String::new(),
                kind: "token".into(),
                username: String::new(),
                value: "marcatore-segreto-ABCD".into(),
            },
        };
        let set = Op::VaultSecretSetValue {
            id: "i".into(),
            value: Secret("marcatore-segreto-ABCD".into()),
        };
        for op in [&create, &set] {
            assert!(!format!("{op:?}").contains("marcatore"), "{op:?}");
        }
        assert_eq!(
            serde_json::to_value(&set).unwrap(),
            serde_json::json!({"op": "vault_secret_set_value", "id": "i",
                "value": "marcatore-segreto-ABCD"})
        );
        assert!(
            all_ops()
                .iter()
                .all(|op| !op.name().starts_with("vault_") || !op.is_platform())
        );
    }

    /// Nomi di filo degli attuatori; nessuna operazione della piattaforma, e
    /// la modifica parziale viaggia come la v1 (campo assente: invariato).
    #[test]
    fn actuator_ops_wire_shape() {
        let names: Vec<&str> = all_ops()
            .iter()
            .map(Op::name)
            .filter(|name| name.starts_with("actuator"))
            .collect();
        assert_eq!(
            names,
            [
                "actuators_list",
                "actuator_get",
                "actuator_create",
                "actuator_update",
                "actuator_delete",
                "actuator_runs_list",
                "actuator_run_get",
            ]
        );
        assert!(
            all_ops()
                .iter()
                .all(|op| !op.name().starts_with("actuator") || !op.is_platform())
        );
        let update = Op::ActuatorUpdate {
            id: "a1".into(),
            patch: ActuatorPatchInput {
                enabled: Some(false),
                error_sound: Some(None),
                ..ActuatorPatchInput::default()
            },
        };
        assert_eq!(
            serde_json::to_value(&update).unwrap(),
            serde_json::json!({"op": "actuator_update", "id": "a1",
                "patch": {"enabled": false, "error_sound": null}})
        );
        let back: Op = serde_json::from_value(serde_json::to_value(&update).unwrap()).unwrap();
        assert_eq!(back, update);
    }

    /// Nomi di filo degli instradamenti dinamici, gemello del test degli
    /// attuatori: nessuna operazione della piattaforma, e la modifica
    /// parziale viaggia come la v1 (campo assente: invariato).
    #[test]
    fn dynamic_route_ops_wire_shape() {
        let names: Vec<&str> = all_ops()
            .iter()
            .map(Op::name)
            .filter(|name| name.starts_with("dynamic_route"))
            .collect();
        assert_eq!(
            names,
            [
                "dynamic_routes_list",
                "dynamic_route_get",
                "dynamic_route_create",
                "dynamic_route_update",
                "dynamic_route_delete",
                "dynamic_route_runs_list",
                "dynamic_route_run_get",
            ]
        );
        assert!(
            all_ops()
                .iter()
                .all(|op| !op.name().starts_with("dynamic_route") || !op.is_platform())
        );
        let update = Op::DynamicRouteUpdate {
            id: "r1".into(),
            patch: DynamicRoutePatchInput {
                enabled: Some(false),
                external_class: Some(None),
                ..DynamicRoutePatchInput::default()
            },
        };
        assert_eq!(
            serde_json::to_value(&update).unwrap(),
            serde_json::json!({"op": "dynamic_route_update", "id": "r1",
                "patch": {"enabled": false, "external_class": null}})
        );
        let back: Op = serde_json::from_value(serde_json::to_value(&update).unwrap()).unwrap();
        assert_eq!(back, update);
    }

    /// Nomi di filo degli script, gemello del test degli instradamenti:
    /// nessuna operazione della piattaforma (le approvazioni del pezzo 4b
    /// hanno il prefisso `platform_`), la modifica parziale viaggia come la
    /// v1 e la verifica porta solo il codice.
    #[test]
    fn script_ops_wire_shape() {
        let names: Vec<&str> = all_ops()
            .iter()
            .map(Op::name)
            .filter(|name| name.starts_with("script"))
            .collect();
        assert_eq!(
            names,
            [
                "scripts_list",
                "script_get",
                "script_create",
                "script_update",
                "script_delete",
                "script_check",
                "script_sandbox",
            ]
        );
        assert!(
            all_ops()
                .iter()
                .all(|op| !op.name().starts_with("script") || !op.is_platform())
        );
        let update = Op::ScriptUpdate {
            id: "s1".into(),
            patch: ScriptPatchInput {
                code: Some("function main() {}".into()),
                ..ScriptPatchInput::default()
            },
        };
        assert_eq!(
            serde_json::to_value(&update).unwrap(),
            serde_json::json!({"op": "script_update", "id": "s1",
                "patch": {"code": "function main() {}"}})
        );
        let back: Op = serde_json::from_value(serde_json::to_value(&update).unwrap()).unwrap();
        assert_eq!(back, update);
        assert_eq!(
            serde_json::to_value(Op::ScriptSandbox).unwrap(),
            serde_json::json!({"op": "script_sandbox"})
        );
        assert_eq!(
            serde_json::to_value(Op::ScriptCheck {
                code: "x".into(),
                language: Default::default(),
            })
            .unwrap(),
            serde_json::json!({"op": "script_check", "code": "x", "language": "javascript"})
        );
        // Senza `language` (TUI più vecchia) vale JavaScript.
        let old: Op =
            serde_json::from_value(serde_json::json!({"op": "script_check", "code": "x"})).unwrap();
        assert_eq!(
            old,
            Op::ScriptCheck {
                code: "x".into(),
                language: Default::default(),
            }
        );
    }

    /// Le cinque operazioni delle approvazioni degli script: solo della
    /// piattaforma, con i nomi di filo della v1 del pannello.
    #[test]
    fn script_approval_ops_are_platform_only() {
        let ops: Vec<Op> = all_ops()
            .into_iter()
            // La lista dei database degli script (pezzo 6) ha lo stesso
            // prefisso ma non è un'approvazione.
            .filter(|op| {
                op.name().starts_with("platform_script_") && !op.name().contains("db_networks")
            })
            .collect();
        let names: Vec<&str> = ops.iter().map(Op::name).collect();
        assert_eq!(
            names,
            [
                "platform_script_approvals",
                "platform_script_approval",
                "platform_script_approve",
                "platform_script_refuse",
                "platform_script_revoke",
            ]
        );
        assert!(ops.iter().all(Op::is_platform));
        assert_eq!(
            serde_json::to_value(Op::PlatformScriptRefuse {
                id: "a1".into(),
                note: "no".into()
            })
            .unwrap(),
            serde_json::json!({"op": "platform_script_refuse", "id": "a1", "note": "no"})
        );
        assert_eq!(
            serde_json::to_value(Op::PlatformScriptApprovals {
                tab: "pending".into(),
                after: String::new()
            })
            .unwrap(),
            serde_json::json!({"op": "platform_script_approvals", "tab": "pending", "after": ""})
        );
    }

    /// Nomi di filo dei webhook e forma di una rotazione.
    #[test]
    fn webhook_ops_wire_shape() {
        let wire = serde_json::to_value(Op::WebhookRotateSecret {
            app_id: "a".into(),
            webhook_id: "w".into(),
            keep_previous: true,
        })
        .unwrap();
        assert_eq!(
            wire,
            serde_json::json!({"op": "webhook_rotate_secret", "app_id": "a",
                "webhook_id": "w", "keep_previous": true})
        );
        let names: Vec<&str> = all_ops()
            .iter()
            .map(Op::name)
            .filter(|name| name.contains("webhook"))
            .collect();
        assert_eq!(
            names,
            [
                "webhooks_list",
                "webhook_get",
                "webhook_create",
                "webhook_update",
                "webhook_delete",
                "webhook_rotate_secret",
                "webhook_ping",
                "webhook_deliveries",
                "webhook_delivery",
                "webhook_delivery_retry",
                "platform_webhook_networks_get",
                "platform_webhook_networks_set",
            ]
        );
    }

    /// Piattaforma: le operazioni `platform_*`, l'avvio/arresto di
    /// Asterisk e la libreria dei firmware (pezzo 3: i nomi della spec);
    /// tutte le altre sono del tenant.
    #[test]
    fn platform_ops_are_classified_for_every_variant() {
        for op in all_ops() {
            let name = op.name();
            let expected = name.starts_with("platform_")
                || name.starts_with("asterisk_")
                || name.starts_with("sip_tls_")
                || name.starts_with("tftp_")
                || matches!(
                    name,
                    "firmware_library" | "firmware_default_set" | "firmware_delete"
                );
            assert_eq!(op.is_platform(), expected, "{name}");
        }
    }

    /// File personalizzati e firmware nella TUI: niente scrittura della
    /// sorgente e niente caricamento (spec §14).
    #[test]
    fn files_and_firmware_never_write_the_source_nor_upload() {
        let names: Vec<&str> = all_ops()
            .iter()
            .map(Op::name)
            .filter(|name| name.starts_with("phone_file") || name.starts_with("firmware"))
            .collect();
        assert_eq!(names.len(), 9);
        for name in names {
            assert!(!name.contains("upload"), "{name}");
            assert!(
                !name.ends_with("_set") || name.starts_with("firmware_"),
                "{name}"
            );
        }
        let wire = serde_json::to_value(Op::FirmwareChoiceSet {
            vendor: "yealink".into(),
            model: "T54W".into(),
            choice: FirmwareChoice::Version {
                version: "96.86.0.70".into(),
            },
        })
        .unwrap();
        assert_eq!(
            wire,
            serde_json::json!({"op": "firmware_choice_set", "vendor": "yealink", "model": "T54W",
                "choice": {"type": "version", "version": "96.86.0.70"}})
        );
    }

    /// Backup nella TUI: niente download e niente chiave di recupero
    /// (§8.4 della spec); il ripristino aspetta più del normale.
    #[test]
    fn backup_ops_never_download_nor_read_the_key() {
        let backup: Vec<Op> = all_ops()
            .into_iter()
            .filter(|op| op.name().starts_with("platform_backup"))
            .collect();
        assert_eq!(backup.len(), 5);
        for op in &backup {
            let name = op.name();
            for word in ["download", "scarica", "key", "chiave", "reveal"] {
                assert!(!name.contains(word), "{name}");
            }
            let wanted = matches!(op, Op::PlatformBackupRestore { .. }).then_some(RESTORE_TIMEOUT);
            assert_eq!(op.long_timeout(), wanted, "{name}");
        }
    }

    #[test]
    fn debug_hides_password() {
        let m = ClientMsg::Login {
            tenant: None,
            username: "admin".into(),
            password: "segretissimo".into(),
        };
        let s = format!("{m:?}");
        assert!(!s.contains("segretissimo"), "{s}");
        assert!(s.contains("admin"));
        let c = ClientMsg::Call {
            id: 1,
            op: Op::TrunkUpdate {
                input: TrunkInput {
                    transport: "udp".into(),
                    encryption: "nessuna".into(),
                    name: "t".into(),
                    display_name: "T".into(),
                    host: "h".into(),
                    port: "1".into(),
                    auth_mode: "a".into(),
                    username: "u".into(),
                    password: "segretissimo".into(),
                    caller_id: String::new(),
                },
            },
        };
        assert!(!format!("{c:?}").contains("segretissimo"));
    }

    /// Il PIN viaggia solo nel JSON verso il servizio: mai nel `Debug` del
    /// messaggio né nel nome dell'operazione, che il servizio scrive nel
    /// log (Review Focus 5).
    #[test]
    fn debug_and_log_name_hide_the_pin() {
        let c = ClientMsg::Call {
            id: 1,
            op: Op::ExtensionSetPin {
                number: "101".into(),
                pin: Pin("97531".into()),
            },
        };
        let debug = format!("{c:?}");
        assert!(!debug.contains("97531"), "{debug}");
        assert!(debug.contains("101"), "{debug}");
        let ClientMsg::Call { op, .. } = &c else {
            unreachable!()
        };
        assert_eq!(op.name(), "extension_set_pin");
        let wire = serde_json::to_value(op).unwrap();
        assert_eq!(
            wire,
            serde_json::json!({"op": "extension_set_pin", "number": "101", "pin": "97531"})
        );
    }

    #[test]
    fn debug_hides_reply_values() {
        let m = ServerMsg::Reply {
            id: 3,
            result: Ok(serde_json::json!({"sip_password": "segretissimo"})),
        };
        let s = format!("{m:?}");
        assert!(!s.contains("segretissimo"), "{s}");
        assert!(s.contains("<value>"), "{s}");
        let e = ServerMsg::Reply {
            id: 4,
            result: Err(ManageError::general("Accesso negato")),
        };
        assert!(format!("{e:?}").contains("Accesso negato"));
        let l = ServerMsg::LogLines {
            kind: LogKind::Asterisk,
            lines: vec!["password=segretissimo".into()],
            reset: false,
        };
        assert!(!format!("{l:?}").contains("segretissimo"));
    }

    #[tokio::test]
    async fn malformed_error_does_not_echo_input() {
        // serde riporterebbe la stringa ricevuta al posto del numero
        let wire = b"{\"Hello\":{\"version\":\"segretissimo\"}}\n";
        let mut r = BufReader::new(&wire[..]);
        let err = read_frame::<_, ClientMsg>(&mut r).await.unwrap_err();
        assert!(!err.to_string().contains("segretissimo"), "{err}");
        assert!(!format!("{err:?}").contains("segretissimo"), "{err:?}");
    }

    #[tokio::test]
    async fn too_long_frame_is_rejected() {
        let mut wire = vec![b'a'; MAX_FRAME + 1];
        wire.push(b'\n');
        let mut r = BufReader::new(wire.as_slice());
        let err = read_frame::<_, ClientMsg>(&mut r).await.unwrap_err();
        assert!(matches!(err, FrameError::TooLong), "{err:?}");

        // senza newline, flusso che continua oltre il limite
        let wire = vec![b'a'; MAX_FRAME + 10];
        let mut r = BufReader::new(wire.as_slice());
        let err = read_frame::<_, ClientMsg>(&mut r).await.unwrap_err();
        assert!(matches!(err, FrameError::TooLong), "{err:?}");
    }

    #[tokio::test]
    async fn write_rejects_oversized() {
        let msg = ServerMsg::Bye {
            message: "x".repeat(MAX_FRAME),
        };
        let mut wire = Vec::new();
        let err = write_frame(&mut wire, &msg).await.unwrap_err();
        assert!(matches!(err, FrameError::TooLong), "{err:?}");
        assert!(wire.is_empty());
    }

    #[tokio::test]
    async fn frame_at_limit_is_accepted_by_framing() {
        // MAX_FRAME esatti: non è TooLong (poi è JSON rotto)
        let mut wire = vec![b'a'; MAX_FRAME];
        wire.push(b'\n');
        let mut r = BufReader::new(wire.as_slice());
        let err = read_frame::<_, ClientMsg>(&mut r).await.unwrap_err();
        assert!(matches!(err, FrameError::Malformed), "{err:?}");
    }

    #[tokio::test]
    async fn malformed_json() {
        for wire in [
            &b"{rotto\n"[..],
            &b"\n"[..],
            &b"{\"Logout\":1}\n"[..],
            &b"\"Logout\""[..],
        ] {
            let mut r = BufReader::new(wire);
            let res = read_frame::<_, ClientMsg>(&mut r).await;
            if wire == b"\"Logout\"" {
                // ultima riga senza newline ma valida
                assert_eq!(res.unwrap(), Some(ClientMsg::Logout));
            } else {
                assert!(matches!(res, Err(FrameError::Malformed)), "{res:?}");
            }
        }
    }
}
