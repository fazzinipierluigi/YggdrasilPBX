//! Tipi condivisi delle pagine di gestione (interni, code, trunk, rotte,
//! chiamate attive, trunk IP della piattaforma): permessi dell'utente per la
//! navigazione, errore dei moduli con il campo responsabile e backend delle
//! server function.
//!
//! Come per le altre server function, la logica sta in `yggdrasil-server`
//! (strato di servizio `services`, lo stesso delle API REST), raggiunta
//! tramite [`ManageBackend`] nel contesto di Leptos.

use leptos::prelude::ServerFnError;
use leptos::server_fn::codec::JsonEncoding;
use leptos::server_fn::error::{FromServerFnError, ServerFnErrorErr};
use leptos::server_fn::{Bytes, Decodes, Encodes};
use serde::{Deserialize, Serialize};

use super::{KNOWN_ERROR_MESSAGES, SERVICE_UNAVAILABLE};

/// Livello di permesso di un modulo, come `yggdrasil_acl::Level` (che non
/// si compila per il browser): il server converte l'uno nell'altro.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Serialize, Deserialize,
)]
pub enum AccessLevel {
    #[default]
    Nessuno,
    Elenco,
    Lettura,
    Scrittura,
}

/// Livelli dei moduli dell'utente del tenant della pagina corrente,
/// calcolati dalla guardia del server (ruoli effettivi e breakglass, la
/// stessa valutazione dei permessi) e messi nel contesto di Leptos. La UI li
/// usa solo per mostrare o nascondere voci e pulsanti: ogni pagina e ogni
/// server function controllano comunque il permesso sul server.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Permissions {
    /// Stato del sistema (dashboard).
    pub stato: AccessLevel,
    pub extensions: AccessLevel,
    pub queues: AccessLevel,
    pub trunks: AccessLevel,
    /// Rotte in uscita e in entrata.
    pub routes: AccessLevel,
    pub active_calls: AccessLevel,
    /// Registro chiamate e impostazioni del tenant.
    pub cdr: AccessLevel,
    /// Libreria di audio.
    pub sounds: AccessLevel,
    pub ivr: AccessLevel,
    pub ring_groups: AccessLevel,
    /// Lotti di parcheggio.
    pub parking: AccessLevel,
    /// Gruppi di paging.
    pub paging: AccessLevel,
    /// Caselle vocali e messaggi.
    pub voicemail: AccessLevel,
    /// Sale di conferenza.
    pub conferences: AccessLevel,
    /// Registrazioni delle chiamate: elenco, ascolto, cancellazione e
    /// conservazione.
    pub call_recordings: AccessLevel,
    /// Telefoni e provisioning.
    #[serde(default)]
    pub phones: AccessLevel,
    /// Rubrica condivisa.
    #[serde(default)]
    pub contacts: AccessLevel,
    /// Utenti e ruoli del tenant (Fase 4).
    #[serde(default)]
    pub users: AccessLevel,
    /// Applicazioni del tenant e loro token (Fase 4, pezzo 2).
    #[serde(default)]
    pub applications: AccessLevel,
    /// Token personali: creazione e uso dei propri (Fase 4, pezzo 10).
    #[serde(default)]
    pub personal_tokens: AccessLevel,
    /// Non disturbare e stato manuale degli interni (Fase 4, pezzo 6).
    #[serde(default)]
    pub presence: AccessLevel,
    /// Pagina «Il mio telefono» dell'utente (Fase 4, pezzo 11): solo
    /// `Scrittura` ha effetto.
    #[serde(default)]
    pub web_cti: AccessLevel,
    /// Portafoglio credenziali (Fase 5, pezzo 1).
    #[serde(default)]
    pub vault: AccessLevel,
    /// Attuatori (Fase 5, pezzo 2).
    #[serde(default)]
    pub actuators: AccessLevel,
    /// Instradamenti dinamici (Fase 5, pezzo 3).
    #[serde(default)]
    pub dynamic_routes: AccessLevel,
    /// Script (Fase 5, pezzo 4a).
    #[serde(default)]
    pub scripts: AccessLevel,
}

impl Permissions {
    /// Lo stesso livello su ogni modulo.
    pub const fn all(level: AccessLevel) -> Self {
        Self {
            stato: level,
            extensions: level,
            queues: level,
            trunks: level,
            routes: level,
            active_calls: level,
            cdr: level,
            sounds: level,
            ivr: level,
            ring_groups: level,
            parking: level,
            paging: level,
            voicemail: level,
            conferences: level,
            call_recordings: level,
            phones: level,
            contacts: level,
            users: level,
            applications: level,
            personal_tokens: level,
            presence: level,
            web_cti: level,
            vault: level,
            actuators: level,
            dynamic_routes: level,
            scripts: level,
        }
    }
}

/// Permessi della pagina corrente ([`Permissions`] dal contesto, messi dal
/// server dopo la guardia). Calcolati sul server e serializzati nella pagina
/// per l'idratazione; senza (pagine della piattaforma) nessun permesso.
pub fn current_permissions() -> Permissions {
    leptos::prelude::SharedValue::new(|| {
        leptos::prelude::use_context::<Permissions>().unwrap_or_default()
    })
    .into_inner()
}

// --- Errori ---------------------------------------------------------------

/// Errore di una server function di gestione: il messaggio da mostrare e,
/// se l'errore riguarda un campo del modulo, il suo nome (per mostrarlo
/// accanto al campo).
///
/// Verso il browser vanno solo messaggi di [`MANAGE_MESSAGES`] o di
/// [`KNOWN_ERROR_MESSAGES`], con parametri che sono identificatori o numeri
/// già validati, e campi di [`MANAGE_FIELDS`]; [`ManageError::sanitized`]
/// riduce qualunque altro errore (anche uno costruito nell'URL di un form
/// senza JavaScript) al messaggio generico.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ManageError {
    pub field: Option<String>,
    pub message: String,
    /// Chi blocca l'operazione, uno per voce («Attuatore 600 Cancello»):
    /// solo con [`crate::vault::IN_USE`], [`crate::dynamic_routes::IN_USE`]
    /// o [`crate::scripts::IN_USE`], mostrato come elenco dall'avviso
    /// ([`ManageError::sanitized`] lo toglie da ogni altro messaggio).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub users: Vec<String>,
}

impl ManageError {
    /// Errore senza campo.
    pub fn general(message: &str) -> Self {
        Self {
            field: None,
            message: message.to_string(),
            users: Vec::new(),
        }
    }

    /// Errore del campo `field`.
    pub fn at(field: &str, message: &str) -> Self {
        Self {
            field: Some(field.to_string()),
            message: message.to_string(),
            users: Vec::new(),
        }
    }

    /// Lo stesso errore con l'elenco di chi blocca l'operazione (vedi
    /// [`ManageError::users`]).
    pub fn with_users(mut self, users: Vec<String>) -> Self {
        self.users = users;
        self
    }

    /// Messaggio da un modello di [`MANAGE_MESSAGES`] con un segnaposto `{}`,
    /// sostituito dai parametri separati da `, `. Se il modello non è
    /// nell'elenco, se manca un parametro o se uno non è un identificatore o
    /// un numero (vedi [`is_safe_parameter`]): il messaggio generico.
    pub fn with_params(field: Option<&str>, template: &str, params: &[&str]) -> Self {
        let valid = MANAGE_MESSAGES.contains(&template)
            && template.matches("{}").count() == 1
            && !params.is_empty()
            && params.len() <= MAX_PARAMETERS
            && params.iter().all(|param| is_safe_parameter(param));
        if !valid {
            return Self::general(SERVICE_UNAVAILABLE);
        }
        Self {
            field: field.map(str::to_string),
            message: template.replacen("{}", &params.join(", "), 1),
            users: Vec::new(),
        }
    }

    /// L'errore se il messaggio è nell'elenco chiuso (campo tolto se non è
    /// in [`MANAGE_FIELDS`]); altrimenti il messaggio generico senza campo.
    pub fn sanitized(&self) -> Self {
        if !is_manage_message(&self.message) {
            return Self::general(SERVICE_UNAVAILABLE);
        }
        // L'elenco di chi blocca viaggia solo con il suo messaggio, in poche
        // voci di testo corto senza caratteri di controllo.
        let users = if self.message == crate::vault::IN_USE
            || self.message == crate::dynamic_routes::IN_USE
            || self.message == crate::scripts::IN_USE
        {
            self.users
                .iter()
                .filter(|user| {
                    !user.is_empty()
                        && user.chars().count() <= MAX_USER_LABEL
                        && !user.chars().any(char::is_control)
                })
                .take(MAX_PARAMETERS)
                .cloned()
                .collect()
        } else {
            Vec::new()
        };
        Self {
            field: self
                .field
                .clone()
                .filter(|field| MANAGE_FIELDS.contains(&field.as_str())),
            message: self.message.clone(),
            users,
        }
    }
}

impl std::fmt::Display for ManageError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl FromServerFnError for ManageError {
    type Encoder = JsonEncoding;

    /// Errori del trasporto o degli argomenti: il messaggio generico;
    /// l'errore di un'altra server function (per esempio "Accesso negato"
    /// dal controllo d'accesso) solo se il messaggio è noto.
    fn from_server_fn_error(value: ServerFnErrorErr) -> Self {
        match value {
            ServerFnErrorErr::ServerError(message) => Self::general(&message).sanitized(),
            _ => Self::general(SERVICE_UNAVAILABLE),
        }
    }

    /// Codifica verso il client sempre filtrata ([`ManageError::sanitized`]):
    /// l'elenco chiuso vale anche per un errore costruito con un testo
    /// qualunque, non solo per convenzione.
    fn ser(&self) -> Bytes {
        Self::Encoder::encode(&self.sanitized()).unwrap_or_else(|_| generic_bytes())
    }

    /// Decodifica nel client, filtrata come la codifica (un corpo che non è
    /// passato da [`Self::ser`] non mostra testo scelto da altri).
    fn de(data: Bytes) -> Self {
        Self::Encoder::decode(data)
            .map(|error: Self| error.sanitized())
            .unwrap_or_else(|_| Self::general(SERVICE_UNAVAILABLE))
    }
}

/// Codifica del messaggio generico, scritta a mano: non può fallire.
fn generic_bytes() -> Bytes {
    Bytes::from(format!(
        "{{\"field\":null,\"message\":\"{SERVICE_UNAVAILABLE}\"}}"
    ))
}

impl From<ServerFnError> for ManageError {
    fn from(error: ServerFnError) -> Self {
        match error {
            ServerFnError::ServerError(message) => Self::general(&message).sanitized(),
            _ => Self::general(SERVICE_UNAVAILABLE),
        }
    }
}

/// Parametri al più in un messaggio.
const MAX_PARAMETERS: usize = 64;
/// Lunghezza massima di una voce di [`ManageError::users`], in caratteri.
const MAX_USER_LABEL: usize = 160;
/// Lunghezza massima di un parametro (identificatori: 64, slug e nomi
/// composti `tenant/trunk`: meno di 128).
const MAX_PARAMETER_LEN: usize = 128;

/// Parametro ammesso in un messaggio: identificatore, numero o slug (lettere
/// ASCII, cifre, `_ - . + / :`), non vuoto. Mai spazi: un testo libero non può
/// passare per un parametro.
pub fn is_safe_parameter(param: &str) -> bool {
    !param.is_empty()
        && param.len() <= MAX_PARAMETER_LEN
        && param
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "_-.+/:".contains(c))
}

/// `message` è uno dei messaggi d'errore che la UI mostra: uno di
/// [`KNOWN_ERROR_MESSAGES`], uno di [`MANAGE_MESSAGES`] senza segnaposto,
/// oppure un modello con il segnaposto sostituito da parametri ammessi
/// ([`is_safe_parameter`]) separati da `, `.
pub fn is_manage_message(message: &str) -> bool {
    KNOWN_ERROR_MESSAGES.contains(&message)
        || MANAGE_MESSAGES
            .iter()
            .any(|template| matches_template(template, message))
}

fn matches_template(template: &str, message: &str) -> bool {
    let Some((prefix, suffix)) = template.split_once("{}") else {
        return template == message;
    };
    let Some(params) = message
        .strip_prefix(prefix)
        .and_then(|rest| rest.strip_suffix(suffix))
    else {
        return false;
    };
    let params: Vec<&str> = params.split(", ").collect();
    params.len() <= MAX_PARAMETERS && params.iter().all(|param| is_safe_parameter(param))
}

// --- Messaggi -------------------------------------------------------------
//
// Un messaggio per ogni rifiuto del dominio, mai il testo del dominio: quello
// può contenere il valore inserito (per la password di un trunk, la
// password). `{}`: parametri ammessi da `is_safe_parameter`.

/// L'elemento della pagina non esiste (più).
pub const NOT_FOUND: &str =
    "L'elemento non esiste: potrebbe essere stato eliminato. Ricaricare la pagina";
/// L'elemento è cambiato fra la lettura e la scrittura.
pub const MODIFIED: &str =
    "L'elemento è stato modificato nel frattempo: ricaricare la pagina e riprovare";
/// Valore non valido di un campo senza un messaggio dedicato.
pub const INVALID_VALUE: &str = "Valore non valido";

/// Numero di un interno o di una coda: `new` è il percorso della pagina di
/// creazione (`/{t}/admin/extensions/new`), quindi è riservato.
pub const INVALID_NUMBER: &str =
    "Numero non valido: solo lettere, cifre e _, al massimo 64 caratteri, e diverso da new";
/// Nome di un trunk o di una rotta: `new` è il percorso della pagina di
/// creazione (`/{t}/admin/trunks/new`), quindi è riservato.
pub const INVALID_NAME: &str =
    "Nome non valido: solo lettere, cifre e _, al massimo 64 caratteri, e diverso da new";
pub const INVALID_CALLER_ID: &str =
    "Numero presentato non valido: solo cifre e +, da 1 a 20 caratteri";
pub const INVALID_PATTERN: &str = "Pattern non valido: un numero (cifre, *, # e +) oppure _ seguito da cifre e X Z N . ! [ ] -, da 1 a 40 caratteri";
pub const INVALID_STRIP: &str = "Cifre da togliere non valide: al massimo 20";
pub const INVALID_PREPEND: &str =
    "Prefisso non valido: solo cifre, +, * e #, al massimo 20 caratteri";
pub const INVALID_DID: &str =
    "Numero chiamato (DID) non valido: da 1 a 20 cifre con + facoltativo, oppure qualsiasi numero";
pub const INVALID_DESTINATION: &str = "Destinazione non valida";
pub const INVALID_HOST: &str = "Host non valido: un nome (lettere, cifre, - e .) oppure un singolo indirizzo IP; un trunk autenticato per IP richiede un indirizzo IP";
pub const INVALID_USERNAME: &str = "Nome utente obbligatorio per un trunk con registrazione; non può contenere a capo, [, ], ; o =";
pub const INVALID_PASSWORD: &str =
    "Password obbligatoria per un trunk con registrazione; non può contenere a capo, [, ], ; o =";
pub const INVALID_MEMBERS: &str =
    "Membri non validi: ogni membro è il numero di un interno (lettere, cifre e _)";
pub const INVALID_STRATEGY: &str = "Strategia non valida: sceglierne una dell'elenco";
pub const INVALID_PORT: &str = "Porta non valida: un numero intero da 1 a 65535";
pub const INVALID_AUTH_MODE: &str =
    "Modo di autenticazione non valido: con registrazione oppure per indirizzo IP";
pub const INVALID_PRIORITY: &str =
    "Priorità non valida: un numero intero da 0 a 4294967295 (più bassa = provata prima)";
pub const INVALID_DESTINATION_TYPE: &str = "Tipo di destinazione non valido: interno oppure coda";
/// La rotta porta a una destinazione che il pannello non gestisce ancora
/// (IVR, ring group, audio, riaggancio, numero esterno): non si salva da qui,
/// così non viene riscritta.
pub const UNSUPPORTED_DESTINATION: &str =
    "La destinazione di questa rotta non è ancora gestita dal pannello: la modifica non è salvata";
/// Il riordino delle rotte in uscita non è riuscito perché l'elenco è
/// cambiato nel frattempo.
pub const LIST_CHANGED: &str = "L'elenco è cambiato nel frattempo: ricaricare la pagina";
/// Spostamento di una rotta in uscita con un verso sconosciuto.
pub const INVALID_DIRECTION: &str = "Spostamento non valido: su oppure giù";
/// Motivo del rifiuto di un trunk troppo lungo (`{}`: il massimo).
pub const REASON_TOO_LONG: &str = "Il motivo supera i {} caratteri";
/// Il tenant chiede di nuovo l'approvazione di un trunk che non è rifiutato.
pub const APPROVAL_NOT_REJECTED: &str =
    "Solo un trunk per IP rifiutato può chiedere di nuovo l'approvazione";
/// La piattaforma agisce su un trunk che il tenant ha cambiato (host, porta
/// o modo) o eliminato dopo che la pagina l'ha mostrato.
pub const TRUNK_MODIFIED: &str = "Il trunk è stato modificato dal tenant, ricaricare la pagina";
/// La piattaforma agisce su un trunk che non è nello stato richiesto.
pub const APPROVAL_STATE: &str =
    "Il trunk non è nello stato richiesto da questa operazione: ricaricare la pagina";

/// Interni e code condividono la numerazione: il numero può essere preso
/// dall'una o dall'altra.
pub const DUPLICATE_EXTENSION: &str = "Il numero è già usato da un altro interno o da una coda";
pub const DUPLICATE_QUEUE: &str = "Il numero è già usato da un'altra coda o da un interno";
pub const DUPLICATE_TRUNK: &str = "Esiste già un trunk con questo nome";
pub const DUPLICATE_ROUTE: &str = "Esiste già una rotta con questo nome";
pub const DUPLICATE_PRIORITY: &str = "Esiste già una rotta in uscita con questa priorità";
pub const DUPLICATE_DID: &str =
    "Questo numero chiamato ha già una rotta in entrata sullo stesso trunk";
/// Valore già usato di un campo senza un messaggio dedicato.
pub const DUPLICATE_VALUE: &str = "Valore già usato";

pub const MISSING_TRUNK: &str = "Il trunk scelto non esiste";
pub const MISSING_DESTINATION: &str = "La destinazione scelta non esiste";

/// Cancellazione bloccata (`{}`: i nomi delle rotte).
pub const IN_USE_BY_EXTENSION: &str = "L'interno è usato dalle rotte: {}";
pub const IN_USE_BY_QUEUE: &str = "La coda è usata dalle rotte: {}";
pub const IN_USE_BY_TRUNK: &str = "Il trunk è usato dalle rotte: {}";
pub const IN_USE: &str = "È usato dalle rotte: {}";
/// Cancellazione bloccata vista da chi non ha `Routes: Elenco`: quante
/// rotte, non quali (`{}`: il numero, sempre almeno 2; con una sola rotta il
/// messaggio `_ONE`).
pub const IN_USE_BY_EXTENSION_HIDDEN: &str = "L'interno è usato da {} rotte che non puoi vedere";
pub const IN_USE_BY_EXTENSION_HIDDEN_ONE: &str =
    "L'interno è usato da una rotta che non puoi vedere";
pub const IN_USE_BY_QUEUE_HIDDEN: &str = "La coda è usata da {} rotte che non puoi vedere";
pub const IN_USE_BY_QUEUE_HIDDEN_ONE: &str = "La coda è usata da una rotta che non puoi vedere";
pub const IN_USE_BY_TRUNK_HIDDEN: &str = "Il trunk è usato da {} rotte che non puoi vedere";
pub const IN_USE_BY_TRUNK_HIDDEN_ONE: &str = "Il trunk è usato da una rotta che non puoi vedere";

/// Host del trunk occupato (verso il tenant: non nomina altri tenant).
pub const HOST_UNAVAILABLE: &str = "L'host è già usato da un altro trunk";
/// Solo verso la piattaforma (`{}`: `tenant/trunk` che occupano l'host).
pub const HOST_HELD: &str = "L'host è già usato dai trunk: {}";

/// Conservazione del registro chiamate fuori intervallo (o non numerica).
pub const INVALID_RETENTION: &str = "Conservazione non valida: un numero intero di mesi da 1 a 60";
/// Paese predefinito che non è nell'elenco.
pub const INVALID_COUNTRY: &str = "Paese non valido: sceglierne uno dell'elenco";
/// Data di un filtro del registro chiamate non valida.
pub const INVALID_DATE: &str = "Data non valida: usare il formato AAAA-MM-GG";

/// Classi di servizio (Fase 2).
pub const DUPLICATE_CLASS: &str = "Esiste già una classe di servizio con questo nome";
pub const INVALID_ROUTES: &str =
    "Rotte non valide: ogni rotta è il nome di una rotta in uscita del tenant";
/// Una delle rotte scelte è stata eliminata (o rinominata) nel frattempo.
pub const MISSING_ROUTE: &str = "Una delle rotte scelte non esiste più: ricaricare la pagina";
/// Cancellazione bloccata (`{}`: i numeri degli interni).
pub const IN_USE_BY_CLASS: &str = "La classe è usata dagli interni: {}";
/// Come [`IN_USE_BY_CLASS`] per chi non ha `Extensions: Elenco` (`{}`: il
/// numero, sempre almeno 2; con un solo interno il messaggio `_ONE`).
pub const IN_USE_BY_CLASS_HIDDEN: &str = "La classe è usata da {} interni che non puoi vedere";
pub const IN_USE_BY_CLASS_HIDDEN_ONE: &str = "La classe è usata da un interno che non puoi vedere";

/// Dispositivi e reperibilità dell'interno (Fase 2).
pub const INVALID_CLASS: &str = "Classe di servizio non valida: sceglierne una dell'elenco";
pub const MISSING_CLASS: &str = "La classe di servizio scelta non esiste";
pub const INVALID_MAX_DEVICES: &str = "Telefoni non validi: un numero intero da 1 a 5";
pub const INVALID_MOBILE: &str =
    "Cellulare non valido: un numero esatto (cifre, *, # e +), da 1 a 40 caratteri";
pub const INVALID_MOBILE_DELAY: &str = "Il cellulare squilla solo insieme ai telefoni: per farlo squillare dopo un ritardo usa il follow-me";
pub const INVALID_MOBILE_MODE: &str =
    "Modalità del cellulare non valida: sceglierne una dell'elenco";
pub const INVALID_CAN_RECORD: &str = "Registrazione degli audio: scegli sì o no";
pub const INVALID_HOT_DESK: &str = "Una postazione condivisa ha un numero di sole cifre, un solo telefono, nessun PIN e nessun cellulare";
/// Telefono nel browser su una postazione o un interno con lettere (spec 12
/// §8.2 e §20; lo stesso testo di `WEBRTC_NOT_ALLOWED` del dominio).
pub const INVALID_WEBRTC: &str =
    "Una postazione condivisa o un interno con lettere non può avere il telefono nel browser.";
pub const INVALID_PIN: &str = "PIN non valido: da 4 a 8 cifre, solo per un interno con un numero di sole cifre che non è una postazione condivisa";
pub const INVALID_DESK_USER: &str = "Interno non valido: sceglierne uno dell'elenco (con un numero di sole cifre, non una postazione condivisa)";
pub const MISSING_DESK_USER: &str = "L'interno scelto non esiste";
pub const NOT_A_DESK: &str = "L'interno non è una postazione condivisa";
/// Orari e regole delle rotte, listini e limite dei trunk, fuso orario
/// (Fase 2, pezzo 2).
pub const DUPLICATE_SCHEDULE: &str = "Esiste già un orario con questo nome";
pub const INVALID_SCHEDULE_RULES: &str = "Regole non valide: controlla fasce orarie, giorni e date, e che gli orari non si richiamino a vicenda";
pub const MISSING_SCHEDULE_REF: &str =
    "Un orario richiamato dalle regole non esiste: sceglierne uno dell'elenco";
/// Cancellazione bloccata (`{}`: rotte e orari che usano l'orario).
pub const IN_USE_BY_SCHEDULE: &str = "L'orario è usato da: {}";
pub const INVALID_ROUTE_RULES: &str = "Regole non valide: al massimo 100, con prefissi di sole cifre e gruppi da 1 a 20 trunk diversi";
pub const MISSING_RULE_REFERENCE: &str = "Una regola cita un orario, una destinazione, una classe, un interno o un trunk che non esiste più: ricaricare la pagina";
pub const INVALID_FALLBACK: &str =
    "Gruppo «altrimenti» non valido: da 1 a 20 trunk diversi e una strategia dell'elenco";
pub const INVALID_TARIFF: &str =
    "Listino non valido: prefissi di sole cifre senza ripetizioni, importi da 0 a 1000";
pub const INVALID_MAX_CHANNELS: &str =
    "Limite non valido: un numero intero da 1 a 1000, oppure vuoto per nessun limite";
pub const INVALID_TIMEZONE: &str =
    "Fuso orario non valido: un nome IANA come Europe/Rome o America/New_York";

/// Asterisk non risponde a un'operazione sulle postazioni (AstDB).
pub const ASTERISK_DOWN: &str = "Asterisk non raggiungibile: l'operazione sulle postazioni non è stata completata. Riprova tra poco";

/// Elenco chiuso dei messaggi delle pagine di gestione (oltre a
/// [`KNOWN_ERROR_MESSAGES`]).
/// Valore non valido in un modulo di audio, IVR, ring group, coda o follow-me.
pub const INVALID_CALL_APP: &str = "Valore non valido: controlla questo campo";
/// Uscita esterna senza classe di servizio.
pub const EXTERNAL_CLASS_REQUIRED: &str =
    "Scegli la classe per le uscite esterne: senza classe la chiamata non può uscire";
/// Giro chiuso fatto di soli passi automatici (Ruling 4).
pub const DESTINATION_CYCLE: &str = "Questa destinazione chiude un giro automatico: la chiamata girerebbe in tondo. Scegline un'altra";
/// Destinazione o audio che non esiste più.
pub const MISSING_APP_REFERENCE: &str =
    "Un elemento scelto non esiste più: controlla le destinazioni e gli audio";
/// Due opzioni dell'IVR sullo stesso tasto.
pub const DUPLICATE_IVR_KEY: &str =
    "Lo stesso tasto è usato da più opzioni: ogni tasto porta a una sola destinazione";
/// Eliminazione rifiutata da chi usa l'elemento.
pub const ELEMENT_IN_USE: &str =
    "È ancora usato da altri elementi: ricarica la pagina per vedere quali";
/// Nome o numero già usato.
pub const DUPLICATE_CALL_APP: &str = "Già in uso: il numero vale per interni, code, IVR e ring group, il nome per gli elementi dello stesso tipo";

/// Parcheggio, paging e filtro segretaria (Fase 2, pezzo 4).
pub const INVALID_FIRST_SLOT: &str =
    "Primo slot non valido: un numero da 1 a 999999, con l'ultimo slot non oltre 999999";
pub const INVALID_SLOT_COUNT: &str = "Numero di slot non valido: da 1 a 100";
pub const INVALID_PARK_TIMEOUT: &str = "Timeout non valido: da 10 a 3600 secondi";
pub const INVALID_PAGE_MEMBERS: &str = "Membri non validi: da 1 a 100 interni, senza ripetizioni";
pub const INVALID_PAGE_SECONDS: &str = "Durata non valida: da 10 a 3600 secondi";
pub const INVALID_SECRETARIES: &str =
    "Segretarie non valide: da 1 a 20 interni, diversi dall'interno filtrato";
pub const INVALID_FILTER_RING: &str = "Squillo non valido: da 5 a 120 secondi";
/// Riduzione o cancellazione di un lotto con chiamate sugli slot (`{}`: gli
/// slot).
pub const SLOTS_IN_USE: &str = "Ci sono chiamate sugli slot: {}. Riprova quando sono liberi";
/// Asterisk non risponde a un'operazione sul filtro segretaria (AstDB).
pub const FILTER_ASTERISK_DOWN: &str =
    "Asterisk non raggiungibile: il filtro segretaria non è cambiato. Riprova tra poco";
/// Asterisk non risponde a un cambio del non disturbare (Fase 4, pezzo 6):
/// il testo di [`ASTERISK_DOWN`] delle postazioni, per la presenza.
pub const PRESENCE_ASTERISK_DOWN: &str =
    "Asterisk non raggiungibile: il non disturbare non è cambiato. Riprova tra poco";

/// Caselle vocali, conferenze ed email (Fase 2, pezzo 5).
pub const INVALID_VM_PIN: &str = "PIN non valido: da 4 a 10 cifre";
pub const VM_PIN_REQUIRED: &str =
    "Una casella attiva ha bisogno di un PIN: scrivine uno di 4-10 cifre";
pub const INVALID_EMAIL: &str = "Indirizzo email non valido: uno solo, senza spazi";
pub const INVALID_VM_SECONDS: &str = "Durata non valida: da 10 a 600 secondi";
pub const INVALID_VM_MESSAGES: &str = "Messaggi non validi: da 1 a 1000";
/// La casella è la destinazione di altri elementi e non si spegne.
pub const VOICEMAIL_IN_USE: &str =
    "La casella è la destinazione di altri elementi: toglila da lì prima di spegnerla";
/// La riga del messaggio non è più quella (409).
pub const MESSAGE_CHANGED: &str =
    "Il messaggio è cambiato nel frattempo: aggiorna l'elenco e riprova";
/// Lo spool della casella è occupato da Asterisk.
pub const VOICEMAIL_BUSY: &str = "Casella occupata da Asterisk: riprova fra poco";
pub const INVALID_ROOM_NUMBER: &str =
    "Numero non valido: solo cifre, al massimo 64 (si compone da un telefono)";
pub const INVALID_ROOM_NAME: &str = "Nome non valido: da 1 a 64 caratteri";
pub const INVALID_ROOM_MEMBERS: &str = "Partecipanti non validi: da 2 a 200";
pub const ROOM_PIN_REQUIRED: &str =
    "Una sala raggiungibile da trunk ha bisogno del PIN dei partecipanti";
/// La sala è raggiungibile da trunk e non si spegne finché una rotta ci
/// porta.
pub const ROOM_TRUNK_IN_USE: &str = "Una rotta in entrata porta a questa sala: resta raggiungibile da trunk finché la rotta non cambia";
/// Applicazione ARI non collegata (503).
pub const CONFERENCE_ARI_DOWN: &str =
    "Il servizio delle conferenze non è collegato ad Asterisk: riprova tra poco";
/// Il partecipante (o la sala) non c'è più.
pub const PARTICIPANT_GONE: &str =
    "Non è più in sala: l'elenco si aggiorna da solo fra pochi secondi";
pub const INVALID_SMTP_HOST: &str = "Host non valido: un nome o un indirizzo IP";
pub const INVALID_SMTP_FROM: &str = "Mittente non valido: un indirizzo email";
pub const INVALID_SMTP_USER: &str = "Utente non valido";
pub const INVALID_TEMPLATE: &str = "L'oggetto dell'email non può essere vuoto";
/// Host, porta, utente o sicurezza cambiati senza una password nuova: quella
/// salvata non va mai a un altro server.
pub const SMTP_PASSWORD_REQUIRED: &str =
    "Server cambiato: scrivi di nuovo la password, quella salvata non vale per un altro server";
/// Il tenant non ha un server SMTP da togliere.
pub const SMTP_NOT_SET: &str = "Il tenant non ha un server SMTP suo";

/// Registrazioni delle chiamate (Fase 2, pezzo 6). Il testo della
/// conservazione è quello condiviso con la TUI
/// ([`crate::recordings::INVALID_RETENTION_DAYS`]).
pub const INVALID_RECORDING_RETENTION: &str = crate::recordings::INVALID_RETENTION_DAYS;
pub const INVALID_RECORD_MODE: &str =
    "Regola di registrazione non valida: scegline una dell'elenco";
pub const MISSING_ANNOUNCE_SOUND: &str =
    "L'audio scelto non esiste più nella libreria: sceglierne un altro o lasciare vuoto";

pub const MANAGE_MESSAGES: &[&str] = &[
    // Sicurezza di piattaforma (Fase 2, pezzo 7): testi condivisi con la TUI.
    crate::security::BAN_TRUSTED_REFUSED,
    crate::security::INVALID_NETWORK,
    crate::security::TOO_MANY_NETWORKS,
    crate::security::INVALID_IP,
    crate::security::INVALID_BAN_DURATION,
    crate::security::LOCKOUT_TEMPLATE,
    crate::security::DUPLICATE_NETWORK,
    crate::security::NOTE_TOO_LONG,
    crate::security::NETWORK_LIST_FULL,
    crate::security::INVALID_CHOICE,
    crate::security::INVALID_SETTINGS,
    crate::security::CHECK_UNAVAILABLE,
    // SIP cifrato (Fase 3, pezzo 4): testi condivisi con la TUI.
    crate::security::NO_SOURCE,
    crate::security::RESTART_REQUIRED,
    crate::security::SIP_TLS_IN_USE,
    crate::security::RESTART_UNCONFIRMED,
    crate::security::GENERATION_FAILED,
    crate::security::APPLY_FAILED,
    crate::security::INSTALL_FAILED,
    crate::security::PAIR_INVALID,
    crate::security::ENCRYPTION_OFF,
    crate::security::TRUNK_ENCRYPTION_NEEDS_TLS,
    crate::security::MODEL_NO_SECURE_SIP,
    crate::security::PHONE_NO_SECURE_SIP,
    crate::security::INVALID_ENCRYPTION,
    crate::security::INVALID_TRUNK_TRANSPORT,
    // Backup (Fase 2, pezzo 8): testi condivisi con la TUI.
    crate::backup::INVALID_TIME,
    crate::backup::INVALID_KEEP,
    crate::backup::BUSY,
    crate::backup::TENANT_NOT_IN_BACKUP,
    crate::backup::NEWER_VERSION,
    crate::backup::UNREADABLE_BACKUP,
    crate::backup::SLUG_MISMATCH,
    crate::backup::UNAVAILABLE,
    crate::backup::NO_SPACE,
    crate::backup::SAFETY_BACKUP_FAILED,
    crate::backup::RESTORE_NOTHING_TOUCHED,
    crate::backup::RESTORE_ROLLED_BACK,
    crate::backup::RESTORE_STUCK,
    crate::backup::FAILED,
    crate::backup::CONFIRM_REQUIRED,
    // Telefoni e provisioning (Fase 3, pezzo 1): testi condivisi con la TUI.
    crate::phones::INVALID_MAC,
    crate::phones::INVALID_VENDOR,
    crate::phones::INVALID_MODEL,
    crate::phones::INVALID_TRANSPORT,
    crate::phones::INVALID_LABEL,
    crate::phones::INVALID_RESYNC,
    crate::phones::INVALID_LANGUAGE,
    crate::phones::INVALID_NETWORKS,
    crate::phones::INVALID_SIP_HOST,
    crate::phones::INVALID_PUBLIC_URL,
    crate::phones::MISSING_EXTENSION,
    crate::phones::EXTENSION_FULL,
    crate::phones::MAC_TAKEN,
    // Tasti, linee in più e impostazioni dei telefoni (Fase 3, pezzo 2).
    crate::phones::INVALID_EXTRA_LINES,
    crate::phones::INVALID_EXPANSION,
    crate::phones::INVALID_OVERRIDES,
    crate::phones::INVALID_TIMEZONE,
    crate::phones::INVALID_TIME_FORMAT,
    crate::phones::INVALID_RINGTONE,
    crate::phones::INVALID_KEYS_MODE,
    crate::phones::INVALID_KEYS,
    crate::phones::INVALID_TEMPLATE_MODEL,
    crate::phones::TEMPLATE_MISSING,
    crate::phones::INVALID_KEY_LABEL,
    crate::phones::INVALID_SPEED_DIAL,
    crate::phones::KEY_POSITION_MISSING,
    crate::phones::KEY_DUPLICATE,
    crate::phones::KEY_LINE_MISSING,
    crate::phones::KEY_LINE_NOT_ALLOWED,
    crate::phones::KEY_EXTENSION_MISSING,
    crate::phones::KEY_SLOT_MISSING,
    crate::phones::KEY_VALUE_MISSING,
    crate::phones::KEY_SERVICE_INVALID,
    crate::phones::KEY_KIND_INVALID,
    crate::phones::DECT_NO_KEYS,
    // File personalizzati e firmware (Fase 3, pezzo 3).
    crate::phones::INVALID_FILE_MODE,
    crate::phones::INVALID_FILE_MODEL,
    crate::phones::FILE_TEMPLATE_MISSING,
    crate::phones::SOURCE_TOO_LONG,
    crate::phones::PREVIEW_PHONE_INVALID,
    crate::phones::PREVIEW_PHONE_MISSING,
    crate::phones::INVALID_FIRMWARE_CHOICE,
    crate::phones::INVALID_VERSION,
    crate::phones::INVALID_SHA256,
    crate::phones::INVALID_FIRMWARE_NOTE,
    crate::phones::INVALID_FIRMWARE_MODELS,
    crate::phones::FIRMWARE_ENTRY_MISSING,
    crate::phones::NO_FIRMWARE_VENDOR,
    crate::phones::UPLOAD_NO_MODELS,
    crate::phones::DEFAULT_VERSION_MISSING,
    crate::phones::RENDER_BUSY,
    // TFTP integrato (Fase 3, pezzo 5).
    crate::phones::INVALID_TFTP_PORT,
    crate::phones::TFTP_PORT_IS_SIP,
    // Directory per i telefoni (Fase 3, pezzo 8).
    crate::phones::DIRECTORY_NO_LISTS,
    crate::phones::INVALID_DIRECTORY_MAX_ENTRIES,
    crate::phones::INVALID_DIRECTORY_REFRESH,
    crate::phones::INVALID_OUTSIDE_PREFIX,
    // Rubrica (Fase 3, pezzo 6): testi condivisi con la TUI.
    crate::contacts::NAME_REQUIRED,
    crate::contacts::FIELD_TOO_LONG_100,
    crate::contacts::FIELD_TOO_LONG_150,
    crate::contacts::FIELD_TOO_LONG_254,
    crate::contacts::FIELD_TOO_LONG_2000,
    crate::contacts::FIELD_BAD_CHARS,
    crate::contacts::INVALID_CONTACT_EMAIL,
    crate::contacts::TOO_MANY_NUMBERS,
    crate::contacts::INVALID_CONTACT_NUMBER,
    crate::contacts::DUPLICATE_CONTACT_NUMBER,
    crate::contacts::CONTACTS_FULL,
    crate::contacts::QUERY_TOO_LONG,
    crate::contacts::PAGE_OUT_OF_RANGE,
    crate::contacts::TOO_MANY_IDS,
    crate::contacts::INVALID_CONTACT_ID,
    crate::contacts::INVALID_NUMBER_TYPE,
    crate::contacts::INVALID_CALLER_NAME,
    crate::contacts::INVALID_FORM_PAYLOAD,
    crate::contacts::FILE_TOO_BIG,
    crate::contacts::FILE_EMPTY,
    crate::contacts::FILE_NO_COLUMNS,
    crate::contacts::FILE_UNREADABLE,
    crate::contacts::FILE_TOO_MANY_ROWS,
    crate::contacts::COLUMN_REPEATED,
    crate::contacts::ROW_TOO_WIDE,
    crate::contacts::ID_INVALID,
    crate::contacts::ID_REPEATED,
    crate::contacts::ID_UNKNOWN,
    crate::contacts::UNKNOWN_COLUMN,
    crate::contacts::UNKNOWN_COLUMN_ANY,
    crate::contacts::NOT_UTF8,
    // Contatti personali e legame utente-interno (Fase 3, pezzo 7).
    crate::personal_contacts::LIMIT_REACHED,
    crate::personal_contacts::FILE_TOO_BIG,
    crate::personal_contacts::FILE_TOO_MANY_ROWS,
    crate::extensions::LINK_ALREADY_USED,
    crate::extensions::LINK_EXTENSION_TAKEN,
    crate::extensions::LINK_HOT_DESK,
    crate::extensions::LINK_UNKNOWN_USER,
    // Utenti, ruoli e cambio password (Fase 4, pezzo 1): testi condivisi
    // con la TUI.
    crate::users::FORBIDDEN,
    crate::users::LAST_USER_MANAGER,
    crate::users::PASSWORD_CHANGE_REQUIRED,
    crate::users::UNSUPPORTED_AUTH_SOURCE,
    crate::users::BUSY,
    crate::users::USER_NOT_FOUND,
    crate::users::ROLE_NOT_FOUND,
    crate::users::TENANT_NOT_FOUND,
    crate::users::INVALID_USERNAME,
    crate::users::INVALID_DISPLAY_NAME,
    crate::users::INVALID_USER_EMAIL,
    crate::users::WEAK_PASSWORD,
    crate::users::SAME_PASSWORD,
    crate::users::WRONG_CURRENT_PASSWORD,
    crate::users::UNKNOWN_ROLE,
    crate::users::DUPLICATE_USERNAME,
    crate::users::INVALID_ROLE_SLUG,
    crate::users::INVALID_ROLE_NAME,
    crate::users::INVALID_ROLE_DESCRIPTION,
    crate::users::INVALID_ROLE_PRIORITY,
    crate::users::INVALID_GRANTS,
    crate::users::DUPLICATE_ROLE_SLUG,
    crate::users::DUPLICATE_ROLE_NAME,
    crate::users::ROLE_IN_USE,
    crate::users::PASSWORD_MISMATCH,
    // Applicazioni e token (Fase 4, pezzo 2): testi condivisi con la TUI
    // (nome e descrizione non validi sono quelli dei ruoli, già sopra).
    crate::applications::FORBIDDEN,
    crate::applications::LIMIT_APPLICATIONS,
    crate::applications::LIMIT_TOKENS,
    crate::applications::LIMIT_REACHED,
    crate::applications::DUPLICATE_NAME,
    crate::applications::INVALID_GRANTS,
    crate::applications::INVALID_LABEL,
    crate::applications::INVALID_EXPIRES,
    crate::applications::APPLICATION_NOT_FOUND,
    crate::applications::TOKEN_NOT_FOUND,
    // Token personali (Fase 4, pezzo 10): testi condivisi con la TUI.
    crate::personal_tokens::FORBIDDEN,
    crate::personal_tokens::LIMIT_USER,
    crate::personal_tokens::LIMIT_TENANT,
    crate::personal_tokens::INVALID_LABEL,
    crate::personal_tokens::INVALID_EXPIRES,
    crate::personal_tokens::INVALID_GRANTS,
    crate::personal_tokens::INVALID_STATUS,
    crate::personal_tokens::NOT_FOUND,
    // Web CTI (Fase 4, pezzo 11, §19): i 14 testi chiusi della pagina.
    crate::cti::ERR_NO_EXTENSION,
    crate::cti::ERR_INVALID_NUMBER,
    crate::cti::ERR_EXTENSION_CANNOT_DIAL,
    crate::cti::ERR_DIAL_PENDING,
    crate::cti::ERR_TOO_MANY_PENDING,
    crate::cti::ERR_CALL_GONE,
    crate::cti::ERR_NOT_CONTROLLABLE,
    crate::cti::ERR_INVALID_TRANSFER,
    crate::cti::ERR_PBX_DOWN,
    crate::cti::ERR_INVALID_STATUS,
    crate::cti::ERR_INVALID_FILTER,
    crate::cti::ERR_MESSAGE_GONE,
    crate::cti::ERR_MESSAGE_MODIFIED,
    crate::cti::ERR_NO_ACCESS,
    // Webhook (Fase 4, pezzo 9): testi condivisi con la TUI.
    crate::webhooks::WEBHOOK_NOT_FOUND,
    crate::webhooks::DELIVERY_NOT_FOUND,
    crate::webhooks::LIMIT_WEBHOOKS,
    crate::webhooks::LIMIT_PENDING,
    crate::webhooks::INVALID_URL,
    crate::webhooks::INVALID_EVENTS,
    crate::webhooks::INVALID_NETWORKS,
    crate::webhooks::NETWORK_NEVER_TEMPLATE,
    crate::webhooks::NETWORK_PUBLIC_TEMPLATE,
    crate::webhooks::NETWORK_DUPLICATE_TEMPLATE,
    crate::webhooks::NETWORK_TENANT_TEMPLATE,
    crate::webhooks::NETWORKS_LIMIT,
    crate::webhooks::DB_NETWORKS_INVALID,
    crate::webhooks::DB_NETWORK_CLASS_TEMPLATE,
    crate::webhooks::DB_NETWORK_PORTS_TEMPLATE,
    crate::webhooks::DB_NETWORK_OWN_MONGO_TEMPLATE,
    crate::webhooks::DB_NETWORK_DUPLICATE_TEMPLATE,
    crate::webhooks::DB_NETWORKS_LIMIT,
    crate::webhooks::DB_NETWORKS_OWN_MONGO_UNKNOWN,
    crate::webhooks::INVALID_FILTER,
    crate::webhooks::PING_RUNNING,
    crate::webhooks::RETRY_NOT_ALLOWED,
    crate::webhooks::RETRY_WEBHOOK_OFF,
    crate::webhooks::RETRY_WEBHOOK_SUSPENDED,
    crate::webhooks::RETRY_APPLICATION_OFF,
    crate::webhooks::CONFLICT,
    // Portafoglio credenziali (Fase 5, pezzo 1): testi condivisi con la TUI.
    crate::vault::NOT_FOUND,
    crate::vault::INVALID_NAME,
    crate::vault::INVALID_DESCRIPTION,
    crate::vault::INVALID_USERNAME,
    crate::vault::INVALID_VALUE,
    crate::vault::INVALID_KIND,
    crate::vault::DUPLICATE_NAME,
    crate::vault::LIMIT_REACHED,
    crate::vault::VAULT_UNAVAILABLE,
    crate::vault::IN_USE,
    // Attuatori (Fase 5, pezzo 2): testi condivisi con la TUI.
    crate::actuators::NOT_FOUND,
    crate::actuators::INVALID_NUMBER,
    crate::actuators::INVALID_NAME,
    crate::actuators::INVALID_DESCRIPTION,
    crate::actuators::INVALID_EXTENSIONS,
    crate::actuators::INVALID_ERROR_SOUND,
    crate::actuators::INVALID_TOTAL,
    crate::actuators::INVALID_CLASS,
    crate::actuators::CLASS_REQUIRED,
    crate::actuators::DUPLICATE_NUMBER,
    crate::actuators::DUPLICATE_NAME,
    crate::actuators::LIMIT_REACHED,
    crate::actuators::INVALID_STEPS,
    crate::actuators::INVALID_PAYLOAD,
    crate::actuators::VAULT_WRITE_REQUIRED,
    // Instradamenti dinamici (Fase 5, pezzo 3): testi condivisi con la TUI.
    crate::dynamic_routes::NOT_FOUND,
    crate::dynamic_routes::INVALID_NAME,
    crate::dynamic_routes::CLASS_REQUIRED,
    crate::dynamic_routes::INVALID_FALLBACK,
    crate::dynamic_routes::DUPLICATE_NAME,
    crate::dynamic_routes::LIMIT_REACHED,
    crate::dynamic_routes::CHAIN_TOO_LONG,
    crate::dynamic_routes::IN_USE,
    // Script (Fase 5, pezzo 4a): testi condivisi con la TUI.
    crate::scripts::NOT_FOUND,
    crate::scripts::INVALID_LANGUAGE,
    crate::scripts::INVALID_NAME,
    crate::scripts::DUPLICATE_NAME,
    crate::scripts::LIMIT_REACHED,
    crate::scripts::IN_USE,
    crate::scripts::INVALID_GRANTS,
    crate::scripts::INVALID_PROGRAMS,
    crate::scripts::INVALID_DATABASES,
    crate::scripts::VAULT_WRITE_REQUIRED,
    crate::scripts::SANDBOX_UNAVAILABLE,
    crate::scripts::CHECK_BUSY,
    crate::scripts::MODIFIED,
    // Approvazioni degli script della piattaforma (Fase 5, pezzo 4b).
    crate::platform_scripts::NOT_FOUND,
    crate::platform_scripts::PROGRAM_INVALID,
    crate::platform_scripts::SUPERSEDED,
    crate::platform_scripts::NOT_PENDING,
    crate::platform_scripts::NOTE_REQUIRED,
    crate::platform_scripts::NOTE_TOO_LONG,
    crate::platform_scripts::STORE_DOWN,
    INVALID_RECORDING_RETENTION,
    INVALID_RECORD_MODE,
    MISSING_ANNOUNCE_SOUND,
    INVALID_VM_PIN,
    VM_PIN_REQUIRED,
    INVALID_EMAIL,
    INVALID_VM_SECONDS,
    INVALID_VM_MESSAGES,
    VOICEMAIL_IN_USE,
    MESSAGE_CHANGED,
    VOICEMAIL_BUSY,
    INVALID_ROOM_NUMBER,
    INVALID_ROOM_NAME,
    INVALID_ROOM_MEMBERS,
    ROOM_PIN_REQUIRED,
    ROOM_TRUNK_IN_USE,
    CONFERENCE_ARI_DOWN,
    PARTICIPANT_GONE,
    INVALID_SMTP_HOST,
    INVALID_SMTP_FROM,
    INVALID_SMTP_USER,
    INVALID_TEMPLATE,
    SMTP_PASSWORD_REQUIRED,
    SMTP_NOT_SET,
    INVALID_FIRST_SLOT,
    INVALID_SLOT_COUNT,
    INVALID_PARK_TIMEOUT,
    INVALID_PAGE_MEMBERS,
    INVALID_PAGE_SECONDS,
    INVALID_SECRETARIES,
    INVALID_FILTER_RING,
    SLOTS_IN_USE,
    FILTER_ASTERISK_DOWN,
    PRESENCE_ASTERISK_DOWN,
    INVALID_CALL_APP,
    EXTERNAL_CLASS_REQUIRED,
    DESTINATION_CYCLE,
    MISSING_APP_REFERENCE,
    ELEMENT_IN_USE,
    DUPLICATE_CALL_APP,
    DUPLICATE_IVR_KEY,
    NOT_FOUND,
    MODIFIED,
    INVALID_VALUE,
    INVALID_NUMBER,
    INVALID_NAME,
    INVALID_CALLER_ID,
    INVALID_PATTERN,
    INVALID_STRIP,
    INVALID_PREPEND,
    INVALID_DID,
    INVALID_DESTINATION,
    INVALID_HOST,
    INVALID_USERNAME,
    INVALID_PASSWORD,
    INVALID_MEMBERS,
    INVALID_STRATEGY,
    INVALID_PORT,
    INVALID_AUTH_MODE,
    INVALID_PRIORITY,
    INVALID_DESTINATION_TYPE,
    UNSUPPORTED_DESTINATION,
    INVALID_DIRECTION,
    LIST_CHANGED,
    REASON_TOO_LONG,
    APPROVAL_NOT_REJECTED,
    APPROVAL_STATE,
    TRUNK_MODIFIED,
    DUPLICATE_EXTENSION,
    DUPLICATE_QUEUE,
    DUPLICATE_TRUNK,
    DUPLICATE_ROUTE,
    DUPLICATE_PRIORITY,
    DUPLICATE_DID,
    DUPLICATE_VALUE,
    MISSING_TRUNK,
    MISSING_DESTINATION,
    IN_USE_BY_EXTENSION,
    IN_USE_BY_QUEUE,
    IN_USE_BY_TRUNK,
    IN_USE,
    IN_USE_BY_EXTENSION_HIDDEN,
    IN_USE_BY_EXTENSION_HIDDEN_ONE,
    IN_USE_BY_QUEUE_HIDDEN,
    IN_USE_BY_QUEUE_HIDDEN_ONE,
    IN_USE_BY_TRUNK_HIDDEN,
    IN_USE_BY_TRUNK_HIDDEN_ONE,
    HOST_UNAVAILABLE,
    HOST_HELD,
    INVALID_RETENTION,
    INVALID_COUNTRY,
    INVALID_DATE,
    DUPLICATE_CLASS,
    INVALID_ROUTES,
    MISSING_ROUTE,
    IN_USE_BY_CLASS,
    IN_USE_BY_CLASS_HIDDEN,
    IN_USE_BY_CLASS_HIDDEN_ONE,
    INVALID_CLASS,
    MISSING_CLASS,
    INVALID_MAX_DEVICES,
    INVALID_MOBILE,
    INVALID_MOBILE_DELAY,
    INVALID_MOBILE_MODE,
    INVALID_HOT_DESK,
    INVALID_WEBRTC,
    INVALID_CAN_RECORD,
    INVALID_PIN,
    INVALID_DESK_USER,
    MISSING_DESK_USER,
    NOT_A_DESK,
    ASTERISK_DOWN,
    DUPLICATE_SCHEDULE,
    INVALID_SCHEDULE_RULES,
    MISSING_SCHEDULE_REF,
    IN_USE_BY_SCHEDULE,
    INVALID_ROUTE_RULES,
    MISSING_RULE_REFERENCE,
    INVALID_FALLBACK,
    INVALID_TARIFF,
    INVALID_MAX_CHANNELS,
    INVALID_TIMEZONE,
];

/// Campi dei moduli di gestione (gli stessi nomi dei form REST e di
/// `ServiceError` di `yggdrasil-server`).
pub const MANAGE_FIELDS: &[&str] = &[
    // Telefono nel browser dell'interno (Fase 4, pezzo 12a).
    "webrtc",
    // Stato manuale della presenza (Fase 4, pezzo 6).
    "status",
    // File personalizzati e firmware (Fase 3, pezzo 3).
    "source",
    "choice",
    "version",
    "models",
    "sha256",
    // Backup: i campi di `ServiceError` del servizio dei backup.
    "ora",
    "conserva",
    "tenant",
    "nome",
    "conferma",
    "network",
    "zone",
    "note",
    "encryption",
    "ip",
    "duration_s",
    "scope",
    "service",
    "access",
    "settings",
    "allowed_networks",
    "number",
    "display_name",
    "outbound_caller_id",
    "strategy",
    "members",
    "name",
    "host",
    "port",
    "auth_mode",
    "username",
    "password",
    "caller_id",
    "pattern",
    "strip",
    "prepend",
    "priority",
    "trunk",
    "did",
    "destination_type",
    "destination_number",
    "reason",
    "approval",
    "direction",
    "outcome",
    "retention_months",
    "default_country",
    "from",
    "to",
    "description",
    "allowed_routes",
    "class_of_service",
    "max_devices",
    "mobile_number",
    "mobile_mode",
    "mobile_delay",
    "hot_desk",
    "can_record_sounds",
    "pin",
    "desk",
    "user",
    "rules",
    "fallback",
    "tariff",
    "max_channels",
    "timezone",
    "greeting",
    "options",
    "no_input",
    "invalid",
    "invalid_sound",
    "no_answer",
    "destinations",
    "external_class",
    "queue_exits",
    "steps",
    // Attuatori (Fase 5, pezzo 2).
    "allowed_extensions",
    "error_sound",
    "limits",
    "phone_code",
    "language",
    "active",
    "payload",
    "first_slot",
    "slot_count",
    "timeout_s",
    "on_timeout",
    "fallback",
    "music_class",
    "max_seconds",
    "allowed_classes",
    "secretaries",
    // Script (Fase 5, pezzo 4a).
    "code",
    "credentials",
    "exec",
    "ring_seconds",
    "pass_numbers",
    "pass_extensions",
    "enabled",
    "email",
    "max_messages",
    "user_pin",
    "admin_pin",
    "max_members",
    "trunk_reachable",
    "security",
    "subject",
    "body",
    "retention_days",
    "announce_sound",
    "origin",
    "extension",
    "mode",
    // Telefoni e provisioning (Fase 3, pezzo 1).
    "mac",
    "vendor",
    "model",
    "transport",
    "label",
    "resync_min",
    "networks",
    "sip_host",
    "public_url",
    "allow_plain_http",
    // Rubrica (Fase 3, pezzo 6).
    "first_name",
    "last_name",
    "company",
    "notes",
    "numbers",
    "ids",
    "q",
    "page",
    "file",
    "caller_name",
    "contacts",
    // Contatti personali e legame (Fase 3, pezzo 7).
    "user_id",
    // Tasti, linee in più e impostazioni dei telefoni (Fase 3, pezzo 2).
    "extra_lines",
    "expansion_modules",
    "overrides",
    "time_format",
    "ringtone",
    "keys",
    // Directory per i telefoni (Fase 3, pezzo 8).
    "max_entries",
    "refresh_min",
    "outside_prefix",
    // Utenti e ruoli (Fase 4, pezzo 1).
    "roles",
    "current_password",
    "new_password",
    "slug",
    "grants",
    // Token delle applicazioni (Fase 4, pezzo 2).
    "expires_at",
    // Webhook (Fase 4, pezzo 9): `description`, `enabled`, `networks` e
    // `status` ci sono già.
    "url",
    "events",
    // Portafoglio credenziali (Fase 5, pezzo 1): `name`, `description` e
    // `username` ci sono già.
    "value",
    "kind",
];

// --- Backend --------------------------------------------------------------

#[cfg(feature = "ssr")]
pub use backend::{ManageBackend, ManageFuture, manage_backend};

#[cfg(feature = "ssr")]
mod backend {
    use super::{ManageError, SERVICE_UNAVAILABLE};
    use crate::server::calls::CallsSnapshot;
    use crate::server::cdr::{
        CdrPage, CdrQuery, CdrViewSettings, PathViewChoice, TenantSettingsForm,
    };
    use crate::server::classes::{ClassDetail, ClassInfo, ClassInput, RouteOption};
    use crate::server::dashboard::{PlatformCounts, TenantCounts};
    use crate::server::extensions::{
        ExtensionChoices, ExtensionDetail, ExtensionInput, ExtensionList, ExtensionSettingsInput,
        ExtensionUsage, LinkableUserView, SipCredentials,
    };
    use crate::server::platform_trunks::{PlatformTrunkRow, PlatformTrunkTarget};
    use crate::server::queues::{MemberOption, QueueDetail, QueueInput, QueueRow, QueueUsage};
    use crate::server::routes::{
        InboundFormOptions, InboundRouteInput, InboundRouteList, InboundRouteRow,
        OutboundFormOptions, OutboundRouteDetail, OutboundRouteInput, OutboundRouteList,
    };
    use crate::server::rules::{InboundRulesView, OutboundRulesView};
    use crate::server::schedules::{PreviewDay, ScheduleDetail, ScheduleInput, ScheduleRow};
    use crate::server::security::SecurityBackend;
    use crate::server::trunks::{
        TrunkDetail, TrunkFormChoices, TrunkInput, TrunkList, TrunkPricingView, TrunkUsage,
    };
    use std::future::Future;
    use std::pin::Pin;

    /// Esito di un'operazione di [`ManageBackend`].
    pub type ManageFuture<T> = Pin<Box<dyn Future<Output = Result<T, ManageError>> + Send>>;

    /// Implementazione lato server delle server function delle pagine di
    /// gestione, fornita da `yggdrasil-server` nel contesto di Leptos: una
    /// funzione per operazione, ognuna con il proprio controllo d'accesso
    /// (`require_tenant` con il permesso dichiarato in `UI_SERVER_FNS`, o la
    /// sessione di piattaforma) e lo strato di servizio delle API REST.
    /// Il primo argomento di ogni funzione del tenant è il tenant.
    ///
    /// Le operazioni si aggiungono con le pagine che le usano.
    #[derive(Debug, Clone, Copy)]
    pub struct ManageBackend {
        /// Sicurezza di piattaforma (Fase 2, pezzo 7).
        pub security: SecurityBackend,
        /// Backup della piattaforma (Fase 2, pezzo 8).
        pub backup: crate::server::backup::BackupBackend,
        /// Telefoni e provisioning (Fase 3, pezzo 1).
        pub phones: crate::server::phones::PhonesBackend,
        /// Libreria dei firmware della piattaforma (Fase 3, pezzo 3).
        pub firmware: crate::server::firmware::FirmwareBackend,
        /// SIP cifrato della piattaforma (Fase 3, pezzo 4).
        pub sip_tls: crate::server::sip_tls::SipTlsBackend,
        /// Rubrica condivisa del tenant (Fase 3, pezzo 6).
        pub contacts: crate::server::contacts::ContactsBackend,
        /// Utenti, ruoli e cambio password (Fase 4, pezzo 1).
        pub users: crate::server::users::UsersBackend,
        /// Applicazioni del tenant e loro token (Fase 4, pezzo 2).
        pub applications: crate::server::applications::ApplicationsBackend,
        /// Token personali (Fase 4, pezzo 10).
        pub personal_tokens: crate::server::personal_tokens::PersonalTokensBackend,
        /// Webhook delle applicazioni (Fase 4, pezzo 9).
        pub webhooks: crate::server::webhooks::WebhooksBackend,
        /// Portafoglio credenziali (Fase 5, pezzo 1).
        pub vault: crate::server::vault::VaultBackend,
        /// Attuatori e registro delle esecuzioni (Fase 5, pezzo 2).
        pub actuators: crate::server::actuators::ActuatorsBackend,
        /// Instradamenti dinamici e registro delle esecuzioni (Fase 5,
        /// pezzo 3).
        pub dynamic_routes: crate::server::dynamic_routes::DynamicRoutesBackend,
        /// Script (Fase 5, pezzo 4a).
        pub scripts: crate::server::scripts::ScriptsBackend,
        /// Approvazioni degli script della piattaforma (Fase 5, pezzo 4b).
        pub platform_scripts: crate::server::platform_scripts::PlatformScriptsBackend,
        /// Contatti personali dell'utente (Fase 3, pezzo 7).
        pub personal: crate::server::personal_contacts::PersonalContactsBackend,
        /// Non disturbare e stato manuale (Fase 4, pezzo 6).
        pub presence: crate::server::presence::PresenceBackend,
        /// Web CTI, la pagina «Il mio telefono» (Fase 4, pezzo 11).
        pub cti: crate::server::cti::CtiBackend,
        pub extensions_list: fn(String) -> ManageFuture<ExtensionList>,
        pub extension_get: fn(String, String) -> ManageFuture<Option<ExtensionDetail>>,
        pub extension_blockers: fn(String, String) -> ManageFuture<ExtensionUsage>,
        pub extension_create: fn(String, ExtensionInput) -> ManageFuture<SipCredentials>,
        pub extension_update: fn(String, ExtensionInput) -> ManageFuture<()>,
        pub extension_delete: fn(String, String) -> ManageFuture<()>,
        pub extension_regenerate_password: fn(String, String) -> ManageFuture<SipCredentials>,
        pub extension_form_options: fn(String) -> ManageFuture<ExtensionChoices>,
        pub extension_save: fn(String, ExtensionSettingsInput) -> ManageFuture<()>,
        /// Tenant, numero e PIN (mai nel log).
        pub extension_set_pin: fn(String, String, String) -> ManageFuture<()>,
        pub extension_clear_pin: fn(String, String) -> ManageFuture<()>,
        /// Tenant, postazione e interno che entra.
        pub desk_login: fn(String, String, String) -> ManageFuture<()>,
        pub desk_logout: fn(String, String) -> ManageFuture<()>,
        /// Utenti collegabili a un interno (Fase 3, pezzo 7).
        pub extension_linkable_users: fn(String) -> ManageFuture<Vec<LinkableUserView>>,
        /// Tenant, interno e utente (`None`: scollega).
        pub extension_link_set: fn(String, String, Option<String>) -> ManageFuture<()>,
        pub classes_list: fn(String) -> ManageFuture<Vec<ClassInfo>>,
        pub class_get: fn(String, String) -> ManageFuture<Option<ClassDetail>>,
        pub class_route_options: fn(String) -> ManageFuture<Vec<RouteOption>>,
        pub class_create: fn(String, ClassInput) -> ManageFuture<()>,
        pub class_update: fn(String, ClassInput) -> ManageFuture<()>,
        pub class_delete: fn(String, String) -> ManageFuture<()>,
        pub queues_list: fn(String) -> ManageFuture<Vec<QueueRow>>,
        pub queue_get: fn(String, String) -> ManageFuture<Option<QueueDetail>>,
        pub queue_blockers: fn(String, String) -> ManageFuture<QueueUsage>,
        pub queue_member_options: fn(String) -> ManageFuture<Vec<MemberOption>>,
        pub queue_create: fn(String, QueueInput) -> ManageFuture<()>,
        pub queue_update: fn(String, QueueInput) -> ManageFuture<()>,
        pub queue_delete: fn(String, String) -> ManageFuture<()>,
        /// Audio, IVR, ring group, operatori, follow-me.
        pub call_apps: crate::server::call_apps::CallAppsBackend,
        /// Parcheggio, paging e filtro segretaria.
        pub call_services: crate::server::call_services::CallServicesBackend,
        /// Caselle vocali, conferenze ed email.
        pub voicemail: crate::server::voicemail::VoicemailBackend,
        /// Registrazioni delle chiamate e opzione «Registra».
        pub recordings: crate::server::recordings::RecordingsBackend,
        pub trunks_list: fn(String) -> ManageFuture<TrunkList>,
        pub trunk_form_options: fn(String) -> ManageFuture<TrunkFormChoices>,
        pub trunk_get: fn(String, String) -> ManageFuture<Option<TrunkDetail>>,
        pub trunk_blockers: fn(String, String) -> ManageFuture<TrunkUsage>,
        pub trunk_create: fn(String, TrunkInput) -> ManageFuture<()>,
        pub trunk_update: fn(String, TrunkInput) -> ManageFuture<()>,
        pub trunk_delete: fn(String, String) -> ManageFuture<()>,
        pub trunk_request_approval: fn(String, String) -> ManageFuture<()>,
        pub trunk_pricing: fn(String, String) -> ManageFuture<Option<TrunkPricingView>>,
        /// Tenant, trunk e JSON del listino.
        pub trunk_tariff_set: fn(String, String, String) -> ManageFuture<()>,
        /// Tenant, trunk e testo del limite (vuoto: nessuno).
        pub trunk_limit_set: fn(String, String, String) -> ManageFuture<()>,
        pub schedules_list: fn(String) -> ManageFuture<Vec<ScheduleRow>>,
        pub schedule_get: fn(String, String) -> ManageFuture<Option<ScheduleDetail>>,
        pub schedule_preview: fn(String, String) -> ManageFuture<Vec<PreviewDay>>,
        pub schedule_create: fn(String, ScheduleInput) -> ManageFuture<()>,
        pub schedule_update: fn(String, ScheduleInput) -> ManageFuture<()>,
        pub schedule_delete: fn(String, String) -> ManageFuture<()>,
        pub schedule_create_holidays: fn(String, String) -> ManageFuture<()>,
        pub outbound_routes_list: fn(String) -> ManageFuture<OutboundRouteList>,
        pub outbound_route_get: fn(String, String) -> ManageFuture<Option<OutboundRouteDetail>>,
        pub outbound_route_options: fn(String) -> ManageFuture<OutboundFormOptions>,
        pub outbound_route_create: fn(String, OutboundRouteInput) -> ManageFuture<()>,
        pub outbound_route_update: fn(String, OutboundRouteInput) -> ManageFuture<()>,
        pub outbound_route_delete: fn(String, String) -> ManageFuture<()>,
        pub outbound_route_move: fn(String, String, String) -> ManageFuture<()>,
        pub inbound_routes_list: fn(String) -> ManageFuture<InboundRouteList>,
        pub inbound_route_get: fn(String, String) -> ManageFuture<Option<InboundRouteRow>>,
        pub inbound_route_options: fn(String) -> ManageFuture<InboundFormOptions>,
        pub inbound_route_create: fn(String, InboundRouteInput) -> ManageFuture<()>,
        pub inbound_route_update: fn(String, InboundRouteInput) -> ManageFuture<()>,
        pub inbound_route_delete: fn(String, String) -> ManageFuture<()>,
        pub inbound_route_rules: fn(String, String) -> ManageFuture<Option<InboundRulesView>>,
        /// Tenant, rotta e JSON delle regole.
        pub inbound_rules_set: fn(String, String, String) -> ManageFuture<()>,
        pub inbound_rules_reorder: fn(String, String, String) -> ManageFuture<()>,
        pub outbound_route_rules: fn(String, String) -> ManageFuture<Option<OutboundRulesView>>,
        pub outbound_rules_set: fn(String, String, String) -> ManageFuture<()>,
        pub outbound_rules_reorder: fn(String, String, String) -> ManageFuture<()>,
        /// Tenant, rotta, trunk separati da virgole e strategia.
        pub outbound_fallback_set: fn(String, String, String, String) -> ManageFuture<()>,
        pub active_calls_list: fn(String) -> ManageFuture<CallsSnapshot>,
        pub platform_active_calls: fn() -> ManageFuture<CallsSnapshot>,
        pub tenant_dashboard_counts: fn(String) -> ManageFuture<TenantCounts>,
        pub platform_dashboard_counts: fn() -> ManageFuture<PlatformCounts>,
        pub platform_ip_trunks: fn() -> ManageFuture<Vec<PlatformTrunkRow>>,
        pub platform_trunk_approve: fn(PlatformTrunkTarget) -> ManageFuture<()>,
        pub platform_trunk_reject: fn(PlatformTrunkTarget, String) -> ManageFuture<()>,
        pub platform_trunk_revoke: fn(PlatformTrunkTarget, String) -> ManageFuture<()>,
        pub cdr_search: fn(String, CdrQuery) -> ManageFuture<CdrPage>,
        pub cdr_set_view: fn(String, PathViewChoice) -> ManageFuture<()>,
        pub cdr_clear_view: fn(String) -> ManageFuture<()>,
        pub cdr_view_settings: fn(String) -> ManageFuture<CdrViewSettings>,
        pub cdr_set_default_view: fn(String, PathViewChoice) -> ManageFuture<()>,
        pub tenant_settings_get: fn(String) -> ManageFuture<TenantSettingsForm>,
        pub tenant_settings_update: fn(String, TenantSettingsForm) -> ManageFuture<()>,
        pub tenant_timezone_get: fn(String) -> ManageFuture<String>,
        pub tenant_timezone_set: fn(String, String) -> ManageFuture<()>,
    }

    /// Backend dal contesto; se manca (configurazione sbagliata del server)
    /// il messaggio generico, senza dettagli.
    pub fn manage_backend() -> Result<ManageBackend, ManageError> {
        leptos::prelude::use_context::<ManageBackend>().ok_or_else(|| {
            leptos::logging::error!("ManageBackend assente dal contesto della server function");
            ManageError::general(SERVICE_UNAVAILABLE)
        })
    }
}
