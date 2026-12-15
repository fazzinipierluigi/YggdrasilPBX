//! Dominio della sicurezza (Fase 2, pezzo 7): reti e zone, accesso per
//! servizio, regole di rilevamento, blocchi. Le impostazioni sono il
//! documento `_id: "security"` di `platform_config` (database di controllo),
//! i blocchi la collezione `security_bans`. I CIDR si gestiscono solo con
//! `std`.

use crate::error::TelephonyError;
use crate::settings::PLATFORM_CONFIG_COLLECTION;
use futures::TryStreamExt;
use futures::future::BoxFuture;
use mongodb::bson::oid::ObjectId;
use mongodb::bson::{DateTime, doc};
use mongodb::options::{IndexOptions, ReturnDocument};
use mongodb::{Database, IndexModel};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::fmt;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::time::Duration;
use yggdrasil_db::{DbError, MigrationSet, MigrationStep};

pub use crate::validation::validate_allowed_networks;

/// CIDR ammessi nelle «Reti ammesse» di un interno.
pub const MAX_ALLOWED_NETWORKS: usize = 20;
/// Voci al massimo nell'elenco delle reti di piattaforma.
pub const MAX_NETWORKS: usize = 1000;
/// Lunghezza massima della nota di una rete, in caratteri.
pub const MAX_NOTE_CHARS: usize = 200;

/// `_id` del documento delle impostazioni in `platform_config`.
pub const SECURITY_SETTINGS_ID: &str = "security";
/// Collezione dei blocchi, nel database di controllo.
pub const BANS_COLLECTION: &str = "security_bans";
/// Collezione dell'audit di piattaforma, nel database di controllo.
pub const PLATFORM_AUDIT_COLLECTION: &str = "platform_audit";

/// Giorni di storico dei blocchi dopo la loro fine (`purge_at`).
pub const BAN_HISTORY_DAYS: i64 = 30;

// ---------------------------------------------------------------- CIDR ----

/// Rete scritta male.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CidrError {
    #[error("indirizzo IP non valido: «{0}»")]
    BadAddress(String),
    #[error("prefisso non valido: «{0}»")]
    BadPrefix(String),
}

/// Mappa `::ffff:a.b.c.d` su IPv4; gli altri indirizzi restano come sono.
/// Tutti i confronti passano da qui.
pub fn canonical_ip(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V6(v6) => v6.to_ipv4_mapped().map_or(ip, IpAddr::V4),
        IpAddr::V4(_) => ip,
    }
}

fn mask_v4(prefix: u8) -> u32 {
    if prefix == 0 {
        0
    } else {
        u32::MAX << (32 - u32::from(prefix))
    }
}

fn mask_v6(prefix: u8) -> u128 {
    if prefix == 0 {
        0
    } else {
        u128::MAX << (128 - u32::from(prefix))
    }
}

/// Rete IPv4 o IPv6, sempre normalizzata (i bit oltre il prefisso a zero).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Cidr {
    addr: IpAddr,
    prefix: u8,
}

impl Cidr {
    /// `a.b.c.d/n`, `x::/n` o un IP singolo (`/32` o `/128`). Un
    /// `::ffff:a.b.c.d/n` con `n >= 96` è la rete IPv4 corrispondente.
    pub fn parse(text: &str) -> Result<Cidr, CidrError> {
        let (addr_text, prefix_text) = match text.split_once('/') {
            Some((a, p)) => (a, Some(p)),
            None => (text, None),
        };
        let addr: IpAddr = addr_text
            .parse()
            .map_err(|_| CidrError::BadAddress(text.to_string()))?;
        let max = if addr.is_ipv4() { 32 } else { 128 };
        let prefix = match prefix_text {
            None => max,
            Some(p) => {
                if p.is_empty() || !p.bytes().all(|b| b.is_ascii_digit()) {
                    return Err(CidrError::BadPrefix(text.to_string()));
                }
                p.parse::<u8>()
                    .ok()
                    .filter(|n| *n <= max)
                    .ok_or_else(|| CidrError::BadPrefix(text.to_string()))?
            }
        };
        let (addr, prefix) = match addr {
            IpAddr::V6(v6) if prefix >= 96 => match v6.to_ipv4_mapped() {
                Some(v4) => (IpAddr::V4(v4), prefix - 96),
                None => (addr, prefix),
            },
            _ => (addr, prefix),
        };
        Ok(Cidr::normalized(addr, prefix))
    }

    fn normalized(addr: IpAddr, prefix: u8) -> Cidr {
        let addr = match addr {
            IpAddr::V4(v4) => IpAddr::V4(Ipv4Addr::from(u32::from(v4) & mask_v4(prefix))),
            IpAddr::V6(v6) => IpAddr::V6(Ipv6Addr::from(u128::from(v6) & mask_v6(prefix))),
        };
        Cidr { addr, prefix }
    }

    /// Il solo indirizzo `ip` (`/32` o `/128`).
    pub fn host(ip: IpAddr) -> Cidr {
        let ip = canonical_ip(ip);
        let prefix = if ip.is_ipv4() { 32 } else { 128 };
        Cidr { addr: ip, prefix }
    }

    pub fn addr(&self) -> IpAddr {
        self.addr
    }

    pub fn prefix(&self) -> u8 {
        self.prefix
    }

    pub fn contains(&self, ip: IpAddr) -> bool {
        match (self.addr, canonical_ip(ip)) {
            (IpAddr::V4(net), IpAddr::V4(ip)) => {
                u32::from(net) == u32::from(ip) & mask_v4(self.prefix)
            }
            (IpAddr::V6(net), IpAddr::V6(ip)) => {
                u128::from(net) == u128::from(ip) & mask_v6(self.prefix)
            }
            _ => false,
        }
    }
}

impl fmt::Display for Cidr {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{}", self.addr, self.prefix)
    }
}

impl Serialize for Cidr {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Cidr {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        Cidr::parse(&text).map_err(serde::de::Error::custom)
    }
}

// --------------------------------------------------- zone e accesso ----

/// Zona di una rete.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub enum Zone {
    #[serde(rename = "fidata")]
    Trusted,
    #[serde(rename = "bloccata")]
    Blocked,
}

crate::wire_name::wire_names!(Zone {
    Trusted => "fidata",
    Blocked => "bloccata",
});

/// Voce dell'elenco delle reti di piattaforma.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NetworkEntry {
    pub network: Cidr,
    pub zone: Zone,
    /// Al massimo [`MAX_NOTE_CHARS`] caratteri.
    #[serde(default)]
    pub note: Option<String>,
}

/// Servizio a cui si limita l'accesso.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Service {
    #[serde(rename = "sip")]
    Sip,
    #[serde(rename = "web_tenant")]
    WebTenant,
    #[serde(rename = "web_piattaforma")]
    WebPlatform,
    #[serde(rename = "provisioning")]
    Provisioning,
}

/// Chi può usare un servizio.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub enum Access {
    /// Chiunque, salvo zone bloccate e blocchi (predefinito).
    #[default]
    #[serde(rename = "tutti")]
    All,
    /// Solo le reti fidate.
    #[serde(rename = "solo_fidate")]
    TrustedOnly,
}

crate::wire_name::wire_names!(Access {
    All => "tutti",
    TrustedOnly => "solo_fidate",
});

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServiceAccess {
    #[serde(default)]
    pub sip: Access,
    #[serde(default)]
    pub web_tenant: Access,
    #[serde(default, rename = "web_piattaforma")]
    pub web_platform: Access,
    #[serde(default)]
    pub provisioning: Access,
}

impl ServiceAccess {
    pub fn get(&self, service: Service) -> Access {
        match service {
            Service::Sip => self.sip,
            Service::WebTenant => self.web_tenant,
            Service::WebPlatform => self.web_platform,
            Service::Provisioning => self.provisioning,
        }
    }
}

// --------------------------------------------------------- regole ----

/// Regola di rilevamento.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub enum RuleId {
    #[serde(rename = "sip_password")]
    SipPassword,
    #[serde(rename = "sip_scan")]
    SipScan,
    #[serde(rename = "web_login")]
    WebLogin,
    #[serde(rename = "prov_scan")]
    ProvScan,
}

crate::wire_name::wire_names!(RuleId {
    SipPassword => "sip_password",
    SipScan => "sip_scan",
    WebLogin => "web_login",
    ProvScan => "prov_scan",
});

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct RuleSettings {
    pub enabled: bool,
    /// Eventi (o account distinti, per `sip_scan`) che fanno scattare il blocco.
    pub threshold: u32,
    /// Finestra di conteggio, in minuti.
    pub window_min: u32,
}

impl RuleSettings {
    const fn on(threshold: u32) -> Self {
        Self {
            enabled: true,
            threshold,
            window_min: 10,
        }
    }
}

pub const THRESHOLD_RANGE: std::ops::RangeInclusive<u32> = 1..=1000;
pub const WINDOW_MIN_RANGE: std::ops::RangeInclusive<u32> = 1..=1440;
pub const BAN_BASE_S_RANGE: std::ops::RangeInclusive<u64> = 60..=604_800;
pub const BAN_MAX_S_RANGE: std::ops::RangeInclusive<u64> = 3600..=2_592_000;
pub const RECIDIVE_S_RANGE: std::ops::RangeInclusive<u64> = 3600..=2_592_000;

/// Impostazioni sbagliate.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SecurityError {
    #[error("al massimo {MAX_NETWORKS} reti nell'elenco")]
    TooManyNetworks,
    #[error("la nota di una rete ha al massimo {MAX_NOTE_CHARS} caratteri")]
    NoteTooLong,
    #[error("la rete {0} è già nell'elenco")]
    DuplicateNetwork(String),
    #[error("{0}: soglia fuori limite (da 1 a 1000)")]
    Threshold(&'static str),
    #[error("{0}: finestra fuori limite (da 1 a 1440 minuti)")]
    Window(&'static str),
    #[error("durata base del blocco fuori limite (da 1 minuto a 7 giorni)")]
    BanBase,
    #[error("durata massima del blocco fuori limite (da 1 ora a 30 giorni)")]
    BanMax,
    #[error("memoria delle recidive fuori limite (da 1 ora a 30 giorni)")]
    Recidive,
    #[error("la durata base del blocco supera la durata massima")]
    BanBaseAboveMax,
}

impl From<SecurityError> for TelephonyError {
    fn from(error: SecurityError) -> Self {
        TelephonyError::InvalidValue(error.to_string())
    }
}

/// Impostazioni di sicurezza della piattaforma.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SecuritySettings {
    pub networks: Vec<NetworkEntry>,
    pub access: ServiceAccess,
    pub sip_password: RuleSettings,
    pub sip_scan: RuleSettings,
    pub web_login: RuleSettings,
    pub prov_scan: RuleSettings,
    /// Durata del primo blocco, in secondi.
    pub ban_base_s: u64,
    /// Durata massima di un blocco con recidive, in secondi.
    pub ban_max_s: u64,
    /// Memoria delle recidive dalla fine del blocco precedente, in secondi.
    pub recidive_s: u64,
}

impl Default for SecuritySettings {
    fn default() -> Self {
        Self {
            networks: Vec::new(),
            access: ServiceAccess::default(),
            sip_password: RuleSettings::on(5),
            sip_scan: RuleSettings::on(3),
            web_login: RuleSettings::on(10),
            prov_scan: RuleSettings::on(10),
            ban_base_s: 3600,
            ban_max_s: 7 * 86_400,
            recidive_s: 86_400,
        }
    }
}

impl SecuritySettings {
    /// Limiti dei valori, lunghezza delle note, reti duplicate (stessa rete
    /// normalizzata) e numero di voci.
    pub fn validate(&self) -> Result<(), SecurityError> {
        if self.networks.len() > MAX_NETWORKS {
            return Err(SecurityError::TooManyNetworks);
        }
        for (i, entry) in self.networks.iter().enumerate() {
            if entry
                .note
                .as_ref()
                .is_some_and(|n| n.chars().count() > MAX_NOTE_CHARS)
            {
                return Err(SecurityError::NoteTooLong);
            }
            if self.networks[..i]
                .iter()
                .any(|other| other.network == entry.network)
            {
                return Err(SecurityError::DuplicateNetwork(entry.network.to_string()));
            }
        }
        for (name, rule) in [
            ("sip_password", &self.sip_password),
            ("sip_scan", &self.sip_scan),
            ("web_login", &self.web_login),
            ("prov_scan", &self.prov_scan),
        ] {
            if !THRESHOLD_RANGE.contains(&rule.threshold) {
                return Err(SecurityError::Threshold(name));
            }
            if !WINDOW_MIN_RANGE.contains(&rule.window_min) {
                return Err(SecurityError::Window(name));
            }
        }
        if !BAN_BASE_S_RANGE.contains(&self.ban_base_s) {
            return Err(SecurityError::BanBase);
        }
        if !BAN_MAX_S_RANGE.contains(&self.ban_max_s) {
            return Err(SecurityError::BanMax);
        }
        if !RECIDIVE_S_RANGE.contains(&self.recidive_s) {
            return Err(SecurityError::Recidive);
        }
        // Con la base sopra il massimo ogni blocco durerebbe il massimo,
        // senza che nessuno lo veda.
        if self.ban_base_s > self.ban_max_s {
            return Err(SecurityError::BanBaseAboveMax);
        }
        Ok(())
    }

    pub fn rule(&self, id: RuleId) -> &RuleSettings {
        match id {
            RuleId::SipPassword => &self.sip_password,
            RuleId::SipScan => &self.sip_scan,
            RuleId::WebLogin => &self.web_login,
            RuleId::ProvScan => &self.prov_scan,
        }
    }
}

// --------------------------------------------------------- blocchi ----

/// Famiglia di servizi a cui vale un blocco.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub enum BanScope {
    #[serde(rename = "sip")]
    Sip,
    #[serde(rename = "web")]
    Web,
    #[serde(rename = "tutti")]
    All,
}

crate::wire_name::wire_names!(BanScope {
    Sip => "sip",
    Web => "web",
    All => "tutti",
});

impl BanScope {
    pub fn covers_sip(self) -> bool {
        matches!(self, BanScope::Sip | BanScope::All)
    }

    pub fn covers_web(self) -> bool {
        matches!(self, BanScope::Web | BanScope::All)
    }
}

/// Chi ha messo il blocco.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub enum BanRule {
    #[serde(rename = "sip_password")]
    SipPassword,
    #[serde(rename = "sip_scan")]
    SipScan,
    #[serde(rename = "web_login")]
    WebLogin,
    #[serde(rename = "prov_scan")]
    ProvScan,
    #[serde(rename = "manuale")]
    Manual,
}

crate::wire_name::wire_names!(BanRule {
    SipPassword => "sip_password",
    SipScan => "sip_scan",
    WebLogin => "web_login",
    ProvScan => "prov_scan",
    Manual => "manuale",
});

/// Blocco di un IP (`security_bans`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ban {
    #[serde(rename = "_id")]
    pub id: ObjectId,
    /// IP normalizzato ([`canonical_ip`]), in testo.
    pub ip: String,
    pub rule: BanRule,
    pub scope: BanScope,
    pub start: DateTime,
    pub end: DateTime,
    /// Fine più [`BAN_HISTORY_DAYS`]: l'indice TTL toglie il documento.
    pub purge_at: DateTime,
    /// Quante volte l'IP è stato ribloccato entro la memoria delle recidive.
    pub recidive: u32,
    /// Utente che ha messo un blocco manuale.
    #[serde(default)]
    pub by: Option<String>,
}

// -------------------------------------------------------- decisioni ----

/// Esito della valutazione di un IP.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Trusted,
    Blocked,
    Neutral,
}

/// Valuta `ip`: vince la rete col prefisso più lungo, a parità la fidata.
/// Loopback e `implicit_trusted` (host dei trunk) sono fidati col loro
/// prefisso. Un IP senza rete che lo copra ma con un blocco attivo
/// (`banned`) vale come un `/32` bloccato; un blocco non tocca mai un IP
/// fidato.
pub fn verdict(
    ip: IpAddr,
    networks: &[NetworkEntry],
    implicit_trusted: &[Cidr],
    banned: bool,
) -> Verdict {
    let ip = canonical_ip(ip);
    if ip.is_loopback() {
        return Verdict::Trusted;
    }
    let mut best: Option<(u8, Zone)> = None;
    let candidates = networks
        .iter()
        .map(|e| (e.network, e.zone))
        .chain(implicit_trusted.iter().map(|c| (*c, Zone::Trusted)));
    for (network, zone) in candidates {
        if !network.contains(ip) {
            continue;
        }
        let better = match best {
            None => true,
            Some((prefix, current)) => {
                network.prefix() > prefix
                    || (network.prefix() == prefix
                        && zone == Zone::Trusted
                        && current == Zone::Blocked)
            }
        };
        if better {
            best = Some((network.prefix(), zone));
        }
    }
    match best {
        Some((_, Zone::Trusted)) => Verdict::Trusted,
        Some((_, Zone::Blocked)) => Verdict::Blocked,
        None if banned => Verdict::Blocked,
        None => Verdict::Neutral,
    }
}

/// `ip` può usare `service`? Con «solo fidate» serve [`Verdict::Trusted`]; con
/// «tutti» basta non essere bloccati. Gli host dei trunk
/// (`implicit_trusted`) contano solo per SIP, non per i servizi web.
pub fn admitted(
    ip: IpAddr,
    service: Service,
    access: &ServiceAccess,
    networks: &[NetworkEntry],
    implicit_trusted: &[Cidr],
    banned: bool,
) -> bool {
    let implicit: &[Cidr] = if service == Service::Sip {
        implicit_trusted
    } else {
        &[]
    };
    let outcome = verdict(ip, networks, implicit, banned);
    match access.get(service) {
        Access::All => outcome != Verdict::Blocked,
        Access::TrustedOnly => outcome == Verdict::Trusted,
    }
}

/// `min(base_s · 2^recidive, max_s)`, senza overflow.
pub fn ban_duration(base_s: u64, max_s: u64, recidive: u32) -> u64 {
    1u64.checked_shl(recidive)
        .and_then(|factor| base_s.checked_mul(factor))
        .map_or(max_s, |value| value.min(max_s))
}

// -------------------------------------------------------------- DB ----

/// Impostazioni salvate; [`SecuritySettings::default`] se il documento manca.
pub async fn load_settings(control: &Database) -> Result<SecuritySettings, TelephonyError> {
    let stored = control
        .collection::<StoredSettings>(PLATFORM_CONFIG_COLLECTION)
        .find_one(doc! { "_id": SECURITY_SETTINGS_ID })
        .await?;
    Ok(stored.map(|s| s.settings).unwrap_or_default())
}

/// Valida e salva le impostazioni.
pub async fn save_settings(
    control: &Database,
    settings: &SecuritySettings,
) -> Result<(), TelephonyError> {
    settings.validate()?;
    let stored = StoredSettings {
        id: SECURITY_SETTINGS_ID.to_string(),
        settings: settings.clone(),
    };
    control
        .collection::<StoredSettings>(PLATFORM_CONFIG_COLLECTION)
        .replace_one(doc! { "_id": SECURITY_SETTINGS_ID }, &stored)
        .upsert(true)
        .await?;
    Ok(())
}

#[derive(Serialize, Deserialize)]
struct StoredSettings {
    #[serde(rename = "_id")]
    id: String,
    #[serde(flatten)]
    settings: SecuritySettings,
}

fn scope_bson(scope: BanScope) -> Result<mongodb::bson::Bson, TelephonyError> {
    mongodb::bson::to_bson(&scope).map_err(|e| TelephonyError::InvalidValue(e.to_string()))
}

pub async fn insert_ban(control: &Database, ban: &Ban) -> Result<(), TelephonyError> {
    control
        .collection::<Ban>(BANS_COLLECTION)
        .insert_one(ban)
        .await?;
    Ok(())
}

/// Aggiorna un blocco ancora attivo (`end` dopo `now`) con fine, scadenza di
/// pulizia, regola e autore dati: il blocco manuale su un IP già bloccato
/// nello stesso ambito. `None` se nel frattempo è finito o non c'è.
pub async fn update_active_ban(
    control: &Database,
    id: ObjectId,
    now: DateTime,
    update: &Ban,
) -> Result<Option<Ban>, TelephonyError> {
    let rule = mongodb::bson::to_bson(&update.rule)
        .map_err(|e| TelephonyError::InvalidValue(e.to_string()))?;
    Ok(control
        .collection::<Ban>(BANS_COLLECTION)
        .find_one_and_update(
            doc! { "_id": id, "end": { "$gt": now } },
            doc! { "$set": {
                "end": update.end,
                "purge_at": update.purge_at,
                "rule": rule,
                "by": update.by.clone(),
            } },
        )
        .return_document(ReturnDocument::After)
        .await?)
}

/// Porta la fine del blocco a `now`. `None` se non c'è o è già finito.
pub async fn lift_ban(
    control: &Database,
    id: ObjectId,
    now: DateTime,
) -> Result<Option<Ban>, TelephonyError> {
    Ok(control
        .collection::<Ban>(BANS_COLLECTION)
        .find_one_and_update(
            doc! { "_id": id, "end": { "$gt": now } },
            doc! { "$set": { "end": now } },
        )
        .return_document(ReturnDocument::After)
        .await?)
}

/// Blocchi con `end` dopo `now`, dal più recente (per `start`).
pub async fn active_bans(control: &Database, now: DateTime) -> Result<Vec<Ban>, TelephonyError> {
    Ok(control
        .collection::<Ban>(BANS_COLLECTION)
        .find(doc! { "end": { "$gt": now } })
        .sort(doc! { "start": -1 })
        .await?
        .try_collect()
        .await?)
}

/// Ultimo blocco (per `end`) di `ip` con quell'ambito, attivo o finito.
pub async fn last_ban(
    control: &Database,
    ip: &str,
    scope: BanScope,
) -> Result<Option<Ban>, TelephonyError> {
    Ok(control
        .collection::<Ban>(BANS_COLLECTION)
        .find_one(doc! { "ip": ip, "scope": scope_bson(scope)? })
        .sort(doc! { "end": -1 })
        .await?)
}

/// Blocchi iniziati da `since` in poi, dal più recente.
pub async fn ban_history(control: &Database, since: DateTime) -> Result<Vec<Ban>, TelephonyError> {
    Ok(control
        .collection::<Ban>(BANS_COLLECTION)
        .find(doc! { "start": { "$gte": since } })
        .sort(doc! { "start": -1 })
        .await?
        .try_collect()
        .await?)
}

// ------------------------------------------------------ migrazioni ----

const BANS_TTL_INDEX: &str = "purge_at_1";
const BANS_LOOKUP_INDEX: &str = "ip_1_scope_1_end_1";
const BANS_END_INDEX: &str = "end_1";
const AUDIT_AT_INDEX: &str = "at_1";

fn security_indexes_up(control: &Database) -> BoxFuture<'_, Result<(), DbError>> {
    Box::pin(async move {
        let bans = control.collection::<mongodb::bson::Document>(BANS_COLLECTION);
        bans.create_index(
            IndexModel::builder()
                .keys(doc! { "purge_at": 1 })
                .options(
                    IndexOptions::builder()
                        .expire_after(Duration::ZERO)
                        .name(BANS_TTL_INDEX.to_string())
                        .build(),
                )
                .build(),
        )
        .await?;
        bans.create_index(
            IndexModel::builder()
                .keys(doc! { "ip": 1, "scope": 1, "end": 1 })
                .options(
                    IndexOptions::builder()
                        .name(BANS_LOOKUP_INDEX.to_string())
                        .build(),
                )
                .build(),
        )
        .await?;
        bans.create_index(
            IndexModel::builder()
                .keys(doc! { "end": 1 })
                .options(
                    IndexOptions::builder()
                        .name(BANS_END_INDEX.to_string())
                        .build(),
                )
                .build(),
        )
        .await?;
        control
            .collection::<mongodb::bson::Document>(PLATFORM_AUDIT_COLLECTION)
            .create_index(
                IndexModel::builder()
                    .keys(doc! { "at": 1 })
                    .options(
                        IndexOptions::builder()
                            .name(AUDIT_AT_INDEX.to_string())
                            .build(),
                    )
                    .build(),
            )
            .await?;
        Ok(())
    })
}

fn security_indexes_down(control: &Database) -> BoxFuture<'_, Result<(), DbError>> {
    use crate::migrations::drop_index_if_present;
    Box::pin(async move {
        drop_index_if_present(control, BANS_COLLECTION, BANS_TTL_INDEX).await?;
        drop_index_if_present(control, BANS_COLLECTION, BANS_LOOKUP_INDEX).await?;
        drop_index_if_present(control, BANS_COLLECTION, BANS_END_INDEX).await?;
        drop_index_if_present(control, PLATFORM_AUDIT_COLLECTION, AUDIT_AT_INDEX).await?;
        Ok(())
    })
}

/// Migrazioni del database di controllo per la sicurezza.
pub const SECURITY_MIGRATIONS: MigrationSet = MigrationSet {
    owner: "yggdrasil-security",
    steps: &[MigrationStep {
        version: 1,
        description: "indici dei blocchi (TTL su purge_at, ip/ambito/fine, fine) e dell'audit di piattaforma (at); down toglie gli indici",
        up: security_indexes_up,
        down: security_indexes_down,
    }],
};
