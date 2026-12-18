//! Controllo dell'hardening (spec §6, §10.3, §10.5).
//!
//! Ogni controllo è una funzione pura su [`CheckInput`], un'istantanea della
//! configurazione. [`gather_in_process`] la costruisce dallo stato del
//! servizio (pagina e TUI), [`gather_cli`] dal documento `security_runtime`
//! scritto dal servizio (comando `yggdrasil check-security`).

use crate::AppState;
use crate::config::{Config, DEFAULT_TRUSTED_PROXIES, Mode};
use crate::scripts::sandbox::SandboxStatus;
use crate::security::RuntimeStatus;
use mongodb::bson::{Bson, DateTime, Document, doc};
use serde::{Deserialize, Serialize};
use std::net::IpAddr;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use yggdrasil_asterisk_supervisor::{AsteriskState, security_log_path};
use yggdrasil_db::{MongoContext, TenantSlug, list_active_tenants};
use yggdrasil_telephony::security::{Access, Cidr, SecuritySettings, Zone, load_settings};
use yggdrasil_telephony::settings::PLATFORM_CONFIG_COLLECTION;

/// `_id` del documento di `platform_config` scritto dal servizio.
pub const RUNTIME_DOC_ID: &str = "security_runtime";

/// Oltre questa età il documento `security_runtime` vale come assente
/// (scelta del piano).
pub const RUNTIME_MAX_AGE_S: u64 = 300;

/// Il file di `security.log` deve essere stato letto negli ultimi 10 minuti.
pub const SECURITY_LOG_MAX_AGE_S: i64 = 600;

/// Lunghezza minima di una password non debole.
pub const MIN_PASSWORD_CHARS: usize = 12;

const DEFAULT_CONFIG_PATH: &str = "/etc/yggdrasil/config.toml";

/// Con i backup pianificati, l'ultimo backup riuscito non deve essere più
/// vecchio di 48 ore (§8.6 della spec del backup).
pub const BACKUP_MAX_AGE_S: i64 = 48 * 3600;

const UNVERIFIABLE: &str = "servizio non in esecuzione: non verificabile";

/// Titolo e rimedio dei controlli: (id, titolo, rimedio). Il testo sta nel
/// crate condiviso con la UI e con la TUI.
pub use yggdrasil_ui::security::CHECK_TEXTS;

/// Esito di un controllo.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub enum CheckLevel {
    #[serde(rename = "ok")]
    Ok,
    #[serde(rename = "avviso")]
    Warning,
    #[serde(rename = "errore")]
    Error,
}

impl CheckLevel {
    fn label(self) -> &'static str {
        match self {
            CheckLevel::Ok => "ok",
            CheckLevel::Warning => "avviso",
            CheckLevel::Error => "errore",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct CheckResult {
    pub id: u8,
    pub level: CheckLevel,
    pub title: String,
    /// Come rimediare; vuoto se l'esito è `ok`.
    pub remedy: String,
}

/// Istantanea su cui girano i controlli.
#[derive(Debug, Clone)]
pub struct CheckInput {
    pub mode: Mode,
    pub bind_addr: IpAddr,
    /// `trusted_proxies` diverso dal predefinito (il loopback).
    pub trusted_proxies_custom: bool,
    /// `bindaddr` di `http.conf`; `None` se il file o la riga mancano.
    pub http_conf_bindaddr: Option<String>,
    /// `enabled` di `manager.conf`; `None` se il file o la riga mancano.
    pub manager_enabled: Option<bool>,
    /// `logger.conf` scrive il canale `security` nel formato `[json]`, il
    /// solo che il lettore accetta; `None` se il file non si legge.
    pub logger_security_json: Option<bool>,
    /// Modo (`& 0o777`) dei file da controllare; `None` se il file manca.
    pub file_modes: Vec<(PathBuf, Option<u32>)>,
    pub asterisk_running: bool,
    /// Stato osservato dal servizio; `None` se non si sa (CLI senza
    /// documento recente).
    pub runtime: Option<RuntimeStatus>,
    /// Età del documento `security_runtime`, se letto.
    pub runtime_age_s: Option<u64>,
    pub settings: SecuritySettings,
    /// (tenant, numero di interni con password debole).
    pub weak_passwords: Vec<(String, u32)>,
    pub platform_initialized: bool,
    pub no_new_privs: Option<bool>,
    pub uid: Option<u32>,
    pub acl_truncated: bool,
    pub unresolved_trunks: Vec<String>,
    /// Controlli che non si sono potuti verificare (id, motivo senza segreti):
    /// diventano avvisi «non verificabile».
    pub unverifiable: Vec<(u8, String)>,
    /// Stato dei backup (controllo 13).
    pub backup: BackupCheckInput,
    /// Stato del provisioning dei telefoni (controllo 14).
    pub provisioning: ProvisioningCheckInput,
    /// Cartella, libreria e quota dei firmware (controllo 15).
    pub firmware: FirmwareCheckInput,
    /// SIP cifrato (controllo 16).
    pub sip_tls: SipTlsCheckInput,
    /// TFTP integrato (controllo 17).
    pub tftp: TftpCheckInput,
    /// Portafoglio credenziali (controllo 18).
    pub vault: VaultCheckInput,
    /// Isolamento degli script (controllo 19).
    pub scripts: ScriptsCheckInput,
    /// Ora del controllo (per l'età della lettura di `security.log`).
    pub now: jiff::Timestamp,
}

/// Quello che serve al controllo dei backup.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BackupCheckInput {
    /// Backup pianificati attivi.
    pub scheduled: bool,
    /// C'è almeno un backup valido nella cartella.
    pub has_backups: bool,
    /// Ultimo backup riuscito, di qualunque tipo: dall'esito registrato o
    /// dai nomi dei file nella cartella.
    pub last_success: Option<jiff::Timestamp>,
    /// L'ultimo esito registrato è un fallimento.
    pub last_failed: bool,
    /// Un amministratore ha confermato di aver salvato la chiave di recupero.
    pub key_saved: bool,
    /// Modo (`& 0o777`) della cartella dei backup; `None` se manca o non si
    /// legge.
    pub dir_mode: Option<u32>,
}

/// Quello che serve al controllo del provisioning (spec del pezzo 1 della
/// Fase 3, §15).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProvisioningCheckInput {
    /// La piattaforma ha un URL pubblico: il provisioning può servire file.
    pub enabled: bool,
    /// HTTP in chiaro permesso dalle reti fidate.
    pub allow_plain_http: bool,
    /// L'URL pubblico comincia con `http://`.
    pub public_url_http: bool,
    /// Almeno un tenant attivo ha un telefono nell'inventario.
    pub any_tenant_has_phones: bool,
    /// Le reti fidate della piattaforma.
    pub widest_trusted: Vec<Cidr>,
}

/// Quello che serve al controllo dei firmware (spec del pezzo 3, §16): la
/// cartella, la libreria confrontata con i file e la quota.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FirmwareCheckInput {
    /// Modo (`& 0o777`) della cartella dei firmware; `None` se non esiste.
    pub dir_mode: Option<u32>,
    /// Proprietario della cartella.
    pub dir_owner: Option<u32>,
    /// Voci nella libreria.
    pub entries: usize,
    /// Voci senza il file `<sha256>.bin` (`<produttore> <versione>`).
    pub missing_files: Vec<String>,
    /// File `<sha256>.bin` senza una voce.
    pub orphan_files: Vec<String>,
    /// Byte occupati dalla libreria (somma di `size`).
    pub total_size: u64,
    /// Byte massimi della libreria.
    pub quota: u64,
}

/// Quello che serve al controllo del SIP cifrato (spec del SIP su TLS,
/// §19). Il predefinito è spento, senza fonte e senza usi: `ok`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SipTlsCheckInput {
    /// `enabled` di `platform_config/sip_tls`.
    pub enabled: bool,
    /// C'è una fonte del certificato (`[sip_tls]` o `direct_tls`).
    pub has_source: bool,
    /// La coppia sorgente letta e validata ora non va (messaggio senza
    /// contenuto dei file); `None` se va o se non c'è fonte.
    pub source_error: Option<String>,
    /// Certificato installato.
    pub active: Option<yggdrasil_telephony::sip_tls::ActiveCert>,
    /// Ultimo tentativo fallito.
    pub last_error: Option<yggdrasil_telephony::sip_tls::SipTlsError>,
    /// Tenant attivi o sospesi che usano il TLS (`tls_references`).
    pub references: Vec<yggdrasil_telephony::sip_tls::TenantTlsUse>,
    /// C'è un archivio delle CA di sistema.
    pub ca_bundle: bool,
    /// Conteggi dell'ultima generazione (solo nel processo del servizio).
    pub stats: yggdrasil_telephony::config_gen::TlsGenerationStats,
    /// Modo (`& 0o777`) della cartella `tls/` di Asterisk; `None` se manca.
    pub tls_dir_mode: Option<u32>,
    /// Modo (`& 0o777`) del file della chiave sorgente; `None` se non si
    /// legge.
    pub source_key_mode: Option<u32>,
    /// Host SIP dei telefoni che usano il TLS (della piattaforma o dei
    /// tenant con telefoni o interni cifrati).
    pub sip_hosts: Vec<String>,
}

/// Quello che serve al controllo del TFTP (spec del pezzo 5, §17). Il
/// predefinito è spento: `ok`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TftpCheckInput {
    /// `enabled` del documento `tftp` di `platform_config`.
    pub enabled: bool,
    /// Errore del listener acceso che non ascolta (bind fallito); `None` se
    /// ascolta o se non si sa (la CLI non vede il processo del servizio).
    pub listener_error: Option<String>,
    /// C'è almeno una rete fidata nell'elenco della piattaforma.
    pub trusted_networks: bool,
    /// (tenant, telefoni con linee cifrate): riceverebbero ERROR 2 via TFTP.
    pub encrypted_phones: Vec<(String, u32)>,
}

/// Quello che serve al controllo del portafoglio credenziali (spec §13).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct VaultCheckInput {
    /// File della chiave maestra; `None` se non c'è.
    pub key: Option<VaultKeyFile>,
    /// Il file c'è ma non si legge come chiave (formato o versione sconosciuti).
    pub key_invalid: bool,
    /// (tenant, segreti, segreti non decifrabili), in ordine di slug. Mai
    /// nomi di segreti.
    pub tenants: Vec<(String, u32, u32)>,
}

/// Quello che serve al controllo dell'isolamento degli script (spec degli
/// script, §26). Il predefinito non ha sondato e non trova `muspell`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ScriptsCheckInput {
    /// Esito della sonda fatta per il controllo; `None` se non è girata.
    pub probe: Option<SandboxStatus>,
    /// `muspell` c'è ed è eseguibile.
    pub muspell_present: bool,
    /// Script in tutti i tenant.
    pub scripts_total: u64,
    /// Script usati da almeno un passo di un attuatore o di un
    /// instradamento dinamico.
    pub scripts_used: u64,
    /// La lettura degli script da MongoDB non è riuscita: conteggi ignoti.
    pub scripts_unreadable: bool,
    /// Record `approved` il cui file non passa i controlli di ogni `exec`
    /// (P4, P21), come «tenant script nome».
    pub missing_programs: Vec<String>,
    /// La lettura delle approvazioni dal database di controllo non è
    /// riuscita: quella parte del controllo non è verificabile.
    pub approvals_unreadable: bool,
}

/// Stato su disco del file della chiave maestra.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VaultKeyFile {
    /// Modo del file (`& 0o777`).
    pub mode: u32,
    /// Uid del proprietario del file.
    pub owner: u32,
    /// Ultima modifica del file (la sua creazione, salvo un ripristino).
    pub modified: Option<jiff::Timestamp>,
}

fn text(id: u8) -> (&'static str, &'static str) {
    CHECK_TEXTS
        .iter()
        .find(|(candidate, _, _)| *candidate == id)
        .map(|(_, title, remedy)| (*title, *remedy))
        .unwrap_or(("", ""))
}

fn result(id: u8, level: CheckLevel, detail: Option<String>) -> CheckResult {
    let (title, remedy) = text(id);
    let remedy = match (level, detail) {
        (CheckLevel::Ok, _) => String::new(),
        (_, None) => remedy.to_string(),
        (_, Some(detail)) => format!("{detail}. {remedy}"),
    };
    CheckResult {
        id,
        level,
        title: title.to_string(),
        remedy,
    }
}

fn is_loopback(addr: IpAddr) -> bool {
    yggdrasil_telephony::security::canonical_ip(addr).is_loopback()
}

/// `true` se il valore di `bindaddr` è solo un indirizzo di loopback.
fn bindaddr_is_loopback(value: &str) -> bool {
    if value.trim().eq_ignore_ascii_case("localhost") {
        return true;
    }
    value
        .trim()
        .parse::<IpAddr>()
        .map(is_loopback)
        .unwrap_or(false)
}

/// Password debole: meno di 12 caratteri o uguale al numero dell'interno.
pub fn is_weak_password(number: &str, password: &str) -> bool {
    password.chars().count() < MIN_PASSWORD_CHARS || password == number
}

/// I controlli, nell'ordine della spec, più ACL troncata e trunk non risolti.
pub fn run_checks(input: &CheckInput) -> Vec<CheckResult> {
    let mut results = vec![
        check_web_exposure(input),
        check_ari(input),
        check_ami(input),
        check_file_modes(input),
        check_security_channel(input),
        check_detection(input),
        check_weak_passwords(input),
        check_platform_access(input),
        check_platform_initialized(input),
        check_privileges(input),
        check_acl_truncated(input),
        check_unresolved_trunks(input),
        check_backup(input),
        check_provisioning(input),
        check_firmware(input),
        check_sip_tls(input),
        check_tftp(input),
        check_vault(input),
        check_scripts(input),
    ];
    for (id, reason) in &input.unverifiable {
        if let Some(slot) = results.iter_mut().find(|check| check.id == *id) {
            *slot = result(
                *id,
                CheckLevel::Warning,
                Some(format!("non verificabile: {reason}")),
            );
        }
    }
    results
}

/// Esiti da scrivere nel log del servizio all'avvio: tutti gli errori e
/// l'avviso del controllo 1. Quell'avviso (dietro proxy su un indirizzo non
/// locale con `trusted_proxies` predefinito) dopo un aggiornamento vuol dire
/// che ogni client appare come l'IP del proxy: 10 login sbagliati di
/// chiunque bloccano il pannello a tutti. Gli altri avvisi restano nel
/// controllo a richiesta.
pub fn startup_findings(results: &[CheckResult]) -> Vec<&CheckResult> {
    results
        .iter()
        .filter(|check| {
            check.level == CheckLevel::Error
                || (check.id == 1 && check.level == CheckLevel::Warning)
        })
        .collect()
}

fn check_web_exposure(input: &CheckInput) -> CheckResult {
    let public = !is_loopback(input.bind_addr);
    match &input.mode {
        Mode::DirectHttp if public => result(
            1,
            CheckLevel::Error,
            Some(format!(
                "Il pannello ascolta in HTTP su {}: le password passano in chiaro",
                input.bind_addr
            )),
        ),
        Mode::BehindProxy if public && !input.trusted_proxies_custom => result(
            1,
            CheckLevel::Warning,
            Some(
                "Dietro proxy su un indirizzo non locale, ma trusted_proxies è il predefinito (loopback)"
                    .to_string(),
            ),
        ),
        _ => result(1, CheckLevel::Ok, None),
    }
}

fn check_ari(input: &CheckInput) -> CheckResult {
    match input.http_conf_bindaddr.as_deref() {
        Some(value) if bindaddr_is_loopback(value) => result(2, CheckLevel::Ok, None),
        Some(value) => result(
            2,
            CheckLevel::Error,
            Some(format!("ARI ascolta su {}", value.trim())),
        ),
        None => result(
            2,
            CheckLevel::Warning,
            Some("http.conf non letto: non verificabile".to_string()),
        ),
    }
}

fn check_ami(input: &CheckInput) -> CheckResult {
    // Senza `manager.conf` Asterisk 22 tiene l'AMI spento.
    match input.manager_enabled {
        Some(true) => result(
            3,
            CheckLevel::Error,
            Some("manager.conf attiva l'AMI".to_string()),
        ),
        _ => result(3, CheckLevel::Ok, None),
    }
}

fn check_file_modes(input: &CheckInput) -> CheckResult {
    let exposed: Vec<String> = input
        .file_modes
        .iter()
        .filter_map(|(path, mode)| {
            let mode = (*mode)?;
            (mode & 0o007 != 0).then(|| {
                let name = path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| path.display().to_string());
                format!("{name} ({mode:04o})")
            })
        })
        .collect();
    if exposed.is_empty() {
        result(4, CheckLevel::Ok, None)
    } else {
        result(
            4,
            CheckLevel::Error,
            Some(format!("Leggibili da altri: {}", exposed.join(", "))),
        )
    }
}

fn check_security_channel(input: &CheckInput) -> CheckResult {
    let Some(runtime) = &input.runtime else {
        return result(5, CheckLevel::Warning, Some(UNVERIFIABLE.to_string()));
    };
    if input.asterisk_running {
        if runtime.security_module_loaded != Some(true) {
            return result(
                5,
                CheckLevel::Error,
                Some("Il canale di sicurezza di Asterisk non è attivo".to_string()),
            );
        }
        let fresh = runtime.security_log_read_at.is_some_and(|at| {
            input.now.as_second().saturating_sub(at.as_second()) <= SECURITY_LOG_MAX_AGE_S
        });
        if !fresh {
            return result(
                5,
                CheckLevel::Error,
                Some("security.log non letto negli ultimi 10 minuti".to_string()),
            );
        }
    }
    // Il file si legge anche in un formato diverso (controllo qui sopra
    // verde), ma il lettore scarta ogni riga che non è JSON.
    if input.logger_security_json == Some(false) {
        return result(
            5,
            CheckLevel::Warning,
            Some(
                "logger.conf non scrive security.log nel formato [json]: nessun evento SIP viene contato"
                    .to_string(),
            ),
        );
    }
    result(5, CheckLevel::Ok, None)
}

/// `logger.conf` ha una riga `… security.log => [json]…security…`: il canale
/// `security` in `security.log` nel formato JSON.
pub fn logger_security_is_json(text: &str) -> bool {
    text.lines().any(|line| {
        let line = line.split(';').next().unwrap_or("");
        let Some((file, levels)) = line.split_once("=>") else {
            return false;
        };
        let Some(levels) = levels.trim().strip_prefix("[json]") else {
            return false;
        };
        file.trim().ends_with("security.log")
            && levels.split(',').any(|level| level.trim() == "security")
    })
}

fn check_detection(input: &CheckInput) -> CheckResult {
    let rules = [
        &input.settings.sip_password,
        &input.settings.sip_scan,
        &input.settings.web_login,
        &input.settings.prov_scan,
    ];
    let enabled = rules.iter().filter(|rule| rule.enabled).count();
    if enabled == 0 {
        return result(
            6,
            CheckLevel::Error,
            Some("Tutte le regole di rilevamento sono spente".to_string()),
        );
    }
    let Some(runtime) = &input.runtime else {
        return result(6, CheckLevel::Warning, Some(UNVERIFIABLE.to_string()));
    };
    if !runtime.detector_running {
        return result(
            6,
            CheckLevel::Error,
            Some("Il rilevatore delle intrusioni non sta girando".to_string()),
        );
    }
    if enabled < rules.len() {
        return result(
            6,
            CheckLevel::Warning,
            Some("Alcune regole di rilevamento sono spente".to_string()),
        );
    }
    result(6, CheckLevel::Ok, None)
}

fn check_weak_passwords(input: &CheckInput) -> CheckResult {
    let weak: Vec<String> = input
        .weak_passwords
        .iter()
        .filter(|(_, count)| *count > 0)
        .map(|(tenant, count)| format!("{tenant}: {count}"))
        .collect();
    if weak.is_empty() {
        result(7, CheckLevel::Ok, None)
    } else {
        result(
            7,
            CheckLevel::Warning,
            Some(format!(
                "Interni con password debole per tenant: {}",
                weak.join(", ")
            )),
        )
    }
}

fn check_platform_access(input: &CheckInput) -> CheckResult {
    let trusted = input
        .settings
        .networks
        .iter()
        .any(|entry| entry.zone == Zone::Trusted);
    if input.settings.access.web_platform == Access::All && trusted {
        result(
            8,
            CheckLevel::Warning,
            Some(
                "Il pannello di piattaforma è aperto a tutti, pur con reti fidate configurate"
                    .to_string(),
            ),
        )
    } else {
        result(8, CheckLevel::Ok, None)
    }
}

fn check_platform_initialized(input: &CheckInput) -> CheckResult {
    if input.platform_initialized {
        result(9, CheckLevel::Ok, None)
    } else {
        result(
            9,
            CheckLevel::Error,
            Some("La piattaforma non è inizializzata".to_string()),
        )
    }
}

fn check_privileges(input: &CheckInput) -> CheckResult {
    let mut problems = Vec::new();
    if input.uid == Some(0) {
        problems.push("Il servizio gira come root");
    }
    if input.no_new_privs == Some(false) {
        problems.push("NoNewPrivs non è attivo");
    }
    if !problems.is_empty() {
        return result(10, CheckLevel::Error, Some(problems.join("; ")));
    }
    if input.uid.is_none() || input.no_new_privs.is_none() {
        return result(10, CheckLevel::Warning, Some(UNVERIFIABLE.to_string()));
    }
    result(10, CheckLevel::Ok, None)
}

fn check_acl_truncated(input: &CheckInput) -> CheckResult {
    if input.acl_truncated {
        result(
            11,
            CheckLevel::Warning,
            Some("L'ACL SIP lascia fuori dei blocchi attivi (oltre il massimo)".to_string()),
        )
    } else {
        result(11, CheckLevel::Ok, None)
    }
}

fn check_unresolved_trunks(input: &CheckInput) -> CheckResult {
    if input.unresolved_trunks.is_empty() {
        result(12, CheckLevel::Ok, None)
    } else {
        result(
            12,
            CheckLevel::Warning,
            Some(format!(
                "Host non risolti: {}",
                input.unresolved_trunks.join(", ")
            )),
        )
    }
}

/// Errore se i backup sono pianificati e l'ultimo riuscito ha più di 48 ore
/// (o non ce n'è uno e l'ultimo tentativo è fallito); avviso se non ce n'è
/// ancora uno, se la chiave di recupero non risulta salvata o se la
/// cartella non ha modo 0700.
fn check_backup(input: &CheckInput) -> CheckResult {
    let backup = &input.backup;
    // Backup interni opzionali: spenti e senza file non c'è nulla da
    // avvisare (né chiave né cartella).
    if !backup.scheduled && !backup.has_backups {
        // Il dettaglio resta nel risultato anche da `ok` (nota, non rimedio).
        let mut done = result(13, CheckLevel::Ok, None);
        done.remedy = "Backup interni disattivati".to_string();
        return done;
    }
    let mut error = None;
    let mut warnings = Vec::new();
    if backup.scheduled {
        match backup.last_success {
            Some(at) if input.now.as_second().saturating_sub(at.as_second()) > BACKUP_MAX_AGE_S => {
                error = Some(format!(
                    "L'ultimo backup riuscito ha più di 48 ore ({})",
                    at.strftime("%Y-%m-%d %H:%M UTC")
                ));
            }
            Some(_) => {}
            None if backup.last_failed => {
                error = Some("Nessun backup riuscito: l'ultimo è fallito".to_string());
            }
            None => warnings.push("Nessun backup ancora eseguito".to_string()),
        }
    }
    if !backup.key_saved {
        warnings.push("La chiave di recupero non risulta salvata".to_string());
    }
    match backup.dir_mode {
        Some(0o700) => {}
        Some(mode) => warnings.push(format!("La cartella dei backup ha modo {mode:04o}")),
        None => warnings.push("La cartella dei backup manca o non si legge".to_string()),
    }
    let details: Vec<String> = error.iter().cloned().chain(warnings).collect();
    let level = if error.is_some() {
        CheckLevel::Error
    } else if !details.is_empty() {
        CheckLevel::Warning
    } else {
        CheckLevel::Ok
    };
    result(
        13,
        level,
        Some(details.join("; ")).filter(|d| !d.is_empty()),
    )
}

/// Rete fidata così larga che servire l'HTTP in chiaro alle reti fidate
/// equivale a servirlo a Internet: IPv4 più larga di `/8`, IPv6 di `/32`.
fn too_wide(network: &Cidr) -> bool {
    match network.addr() {
        IpAddr::V4(_) => network.prefix() < 8,
        IpAddr::V6(_) => network.prefix() < 32,
    }
}

/// Controllo 14: `ok` se il provisioning è spento o solo in HTTPS; avviso
/// per l'HTTP in chiaro, per `direct_http` con telefoni e per un URL
/// pubblico `http://`; errore se l'HTTP in chiaro va a una rete fidata più
/// larga di `/8` (IPv4) o `/32` (IPv6).
pub fn check_provisioning(input: &CheckInput) -> CheckResult {
    let prov = &input.provisioning;
    if !prov.enabled {
        return result(14, CheckLevel::Ok, None);
    }
    let wide: Vec<String> = prov
        .widest_trusted
        .iter()
        .filter(|network| too_wide(network))
        .map(ToString::to_string)
        .collect();
    if prov.allow_plain_http && !wide.is_empty() {
        return result(
            14,
            CheckLevel::Error,
            Some(format!(
                "HTTP in chiaro permesso con reti fidate troppo larghe ({}): è come servirlo a Internet",
                wide.join(", ")
            )),
        );
    }
    let mut warnings = Vec::new();
    if prov.allow_plain_http {
        warnings
            .push("HTTP in chiaro permesso: le password SIP viaggiano in chiaro nelle reti fidate");
    }
    if input.mode == Mode::DirectHttp && prov.any_tenant_has_phones {
        warnings.push("il servizio web è in direct_http: il provisioning è possibile solo in HTTP");
    }
    if prov.public_url_http {
        warnings.push("l'URL pubblico del provisioning è http://");
    }
    if warnings.is_empty() {
        result(14, CheckLevel::Ok, None)
    } else {
        let mut detail = warnings.join("; ");
        if let Some(first) = detail.get_mut(0..1) {
            first.make_ascii_uppercase();
        }
        result(14, CheckLevel::Warning, Some(detail))
    }
}

/// Controllo 15: `ok` con la libreria vuota e la cartella assente, o con
/// tutto in ordine; avviso per la cartella con un modo diverso da `0700` o di
/// un proprietario diverso dall'utente del servizio (se noto), per una voce
/// senza file o un file senza voce, per la libreria oltre l'80% del massimo.
/// Mai un errore: un firmware non è un segreto.
pub fn check_firmware(input: &CheckInput) -> CheckResult {
    let fw = &input.firmware;
    let mut warnings = Vec::new();
    match fw.dir_mode {
        Some(0o700) | None => {}
        Some(mode) => warnings.push(format!("La cartella dei firmware ha modo {mode:04o}")),
    }
    if let (Some(owner), Some(uid)) = (fw.dir_owner, input.uid)
        && owner != uid
    {
        warnings.push(format!(
            "La cartella dei firmware ha il proprietario {owner}, non l'utente del servizio ({uid})"
        ));
    }
    if !fw.missing_files.is_empty() {
        warnings.push(format!(
            "Firmware senza file: {}",
            fw.missing_files.join(", ")
        ));
    }
    if !fw.orphan_files.is_empty() {
        warnings.push(format!(
            "File senza voce nella libreria: {}",
            fw.orphan_files.join(", ")
        ));
    }
    // Oltre l'80% (in centesimi, senza virgola mobile).
    if fw.quota > 0 && u128::from(fw.total_size) * 100 > u128::from(fw.quota) * 80 {
        let percent = u128::from(fw.total_size) * 100 / u128::from(fw.quota);
        warnings.push(format!(
            "La libreria dei firmware supera l'80% del massimo (occupata: {percent}%)"
        ));
    }
    if warnings.is_empty() {
        result(15, CheckLevel::Ok, None)
    } else {
        result(15, CheckLevel::Warning, Some(warnings.join("; ")))
    }
}

/// Controllo 17: `ok` con il TFTP spento, o acceso e in ordine; errore se
/// è acceso e il listener non ascolta (bind fallito); avviso se è acceso
/// senza reti fidate (risponde solo al loopback) o se telefoni cifrati lo
/// userebbero (ERROR 2), con i conteggi per tenant.
pub fn check_tftp(input: &CheckInput) -> CheckResult {
    let tftp = &input.tftp;
    if !tftp.enabled {
        return result(17, CheckLevel::Ok, None);
    }
    if let Some(error) = &tftp.listener_error {
        return result(
            17,
            CheckLevel::Error,
            Some(format!("Il TFTP è acceso ma non ascolta: {error}")),
        );
    }
    let mut warnings = Vec::new();
    if !tftp.trusted_networks {
        warnings.push("Nessuna rete fidata: il TFTP risponde solo al loopback".to_string());
    }
    if !tftp.encrypted_phones.is_empty() {
        let counts: Vec<String> = tftp
            .encrypted_phones
            .iter()
            .map(|(tenant, count)| format!("{tenant}: {count}"))
            .collect();
        warnings.push(format!(
            "Telefoni con linee cifrate (via TFTP ricevono un rifiuto, vanno serviti in HTTPS): {}",
            counts.join(", ")
        ));
    }
    if warnings.is_empty() {
        result(17, CheckLevel::Ok, None)
    } else {
        result(17, CheckLevel::Warning, Some(warnings.join("; ")))
    }
}

/// Giorni sotto cui la scadenza del certificato del SIP cifrato è un avviso.
pub const SIP_TLS_EXPIRY_WARNING_DAYS: i64 = 21;

fn tls_uses_label(references: &[yggdrasil_telephony::sip_tls::TenantTlsUse]) -> String {
    references
        .iter()
        .map(|r| {
            format!(
                "{} ({} interni, {} telefoni, {} trunk)",
                r.tenant, r.extensions, r.phones, r.trunks
            )
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// Controllo 18 «Portafoglio credenziali» (spec §13): `ok` senza segreti o
/// con chiave 0600 dell'utente del servizio e tutti i segreti decifrabili;
/// errore con chiave mancante, file non valido, permessi o proprietario
/// sbagliati, segreti non decifrabili; avviso se nessun backup riuscito è
/// più recente della chiave. Nei dettagli solo slug e numeri.
pub fn check_vault(input: &CheckInput) -> CheckResult {
    let vault = &input.vault;
    let secrets: u32 = vault.tenants.iter().map(|(_, total, _)| total).sum();
    if secrets == 0 {
        return result(18, CheckLevel::Ok, None);
    }
    let mut errors = Vec::new();
    let mut warnings = Vec::new();
    match &vault.key {
        None => errors.push(format!(
            "Chiave del portafoglio mancante con {secrets} credenziali salvate"
        )),
        Some(key) => {
            if vault.key_invalid {
                errors.push("Il file della chiave del portafoglio non è valido".to_string());
            }
            if key.mode != 0o600 {
                errors.push(format!(
                    "Il file della chiave del portafoglio ha modo {:04o}",
                    key.mode
                ));
            }
            // Senza l'uid del servizio il proprietario non si giudica (la CLI
            // lanciata da root non lo conosce).
            if input.uid.is_some_and(|uid| uid != key.owner) {
                errors.push(
                    "Il file della chiave del portafoglio ha un proprietario diverso dall'utente del servizio"
                        .to_string(),
                );
            }
            let saved = match (input.backup.last_success, key.modified) {
                (Some(backup), Some(created)) => backup >= created,
                (None, _) => false,
                (Some(_), None) => true,
            };
            if !saved {
                warnings
                    .push("La chiave del portafoglio non è ancora in nessun backup".to_string());
            }
        }
    }
    if vault.key.is_some() && !vault.key_invalid {
        let broken: Vec<String> = vault
            .tenants
            .iter()
            .filter(|(_, _, undecryptable)| *undecryptable > 0)
            .map(|(slug, _, undecryptable)| format!("{slug}: {undecryptable}"))
            .collect();
        if !broken.is_empty() {
            errors.push(format!(
                "Credenziali non decifrabili ({})",
                broken.join(", ")
            ));
        }
    }
    let level = if !errors.is_empty() {
        CheckLevel::Error
    } else if !warnings.is_empty() {
        CheckLevel::Warning
    } else {
        CheckLevel::Ok
    };
    let details: Vec<String> = errors.into_iter().chain(warnings).collect();
    result(
        18,
        level,
        Some(details.join("; ")).filter(|d| !d.is_empty()),
    )
}

/// Controllo 19 «Isolamento degli script» (spec degli script, §26):
/// `ok` con la sonda riuscita (dettaglio: ABI di Landlock; sotto la 3 lo
/// dice) o con la sonda fallita e nessuno script; avviso con la sonda
/// fallita e script non usati; errore con la sonda fallita e almeno uno
/// script usato da un passo, o con `muspell` mancante. Pezzo 4b (P21): i
/// record `approved` il cui file non passa i controlli sono un avviso con
/// «tenant script nome» (con l'isolamento in errore si aggiungono al
/// dettaglio dell'errore); approvazioni illeggibili sono un avviso «non
/// verificabile» per quella parte. Nei dettagli solo numeri, nomi e
/// motivi, mai codice.
pub fn check_scripts(input: &CheckInput) -> CheckResult {
    let scripts = &input.scripts;
    let (level, detail) = scripts_isolation(scripts);
    let programs = if !scripts.missing_programs.is_empty() {
        Some(format!(
            "Programmi approvati non conformi o spariti (le corse falliscono con exec_missing): {}",
            scripts.missing_programs.join(", ")
        ))
    } else if scripts.approvals_unreadable {
        Some(
            "programmi approvati non verificabili: lettura delle approvazioni da MongoDB non riuscita"
                .to_string(),
        )
    } else {
        None
    };
    match (level, programs) {
        (CheckLevel::Ok, None) => {
            // Il dettaglio resta nel risultato anche da `ok` (nota, non
            // rimedio).
            let mut done = result(19, CheckLevel::Ok, None);
            if let Some(note) = detail {
                done.remedy = note;
            }
            done
        }
        (CheckLevel::Ok, Some(programs)) => result(19, CheckLevel::Warning, Some(programs)),
        (level, Some(programs)) => {
            let detail = match detail {
                Some(detail) => format!("{detail}; {programs}"),
                None => programs,
            };
            result(19, level, Some(detail))
        }
        (level, None) => result(19, level, detail),
    }
}

/// La parte del controllo 19 sull'isolamento: livello e dettaglio (da `ok`,
/// la nota sull'ABI).
fn scripts_isolation(scripts: &ScriptsCheckInput) -> (CheckLevel, Option<String>) {
    if !scripts.muspell_present {
        return (
            CheckLevel::Error,
            Some("Il programma muspell manca o non è eseguibile".to_string()),
        );
    }
    let available = scripts.probe.as_ref().filter(|probe| probe.available);
    if let Some(probe) = available {
        let abi = probe.abi.unwrap_or(0);
        let mut note = format!("Isolamento attivo: Landlock ABI {abi}, seccomp");
        if abi < 3 {
            note.push_str("; Landlock sotto l'ABI 3 non controlla truncate (lo copre seccomp)");
        }
        return (CheckLevel::Ok, Some(note));
    }
    let reason = scripts
        .probe
        .as_ref()
        .and_then(|probe| probe.reason.clone())
        .unwrap_or_else(|| "sonda dell'isolamento non eseguita".to_string());
    // Senza i conteggi: una sonda fallita resta un errore (fail closed),
    // senza sonda il controllo non è verificabile.
    if scripts.scripts_unreadable {
        return if scripts.probe.is_some() {
            (
                CheckLevel::Error,
                Some(format!(
                    "Gli script non possono girare ({reason}); uso degli script non verificabile: lettura da MongoDB non riuscita"
                )),
            )
        } else {
            (
                CheckLevel::Warning,
                Some(format!(
                    "non verificabile: {reason}; lettura da MongoDB non riuscita"
                )),
            )
        };
    }
    if scripts.scripts_total == 0 {
        return (CheckLevel::Ok, None);
    }
    if scripts.scripts_used > 0 {
        (
            CheckLevel::Error,
            Some(format!(
                "Gli script non possono girare ({reason}): {} script usati da passi falliscono con sandbox",
                scripts.scripts_used
            )),
        )
    } else {
        (
            CheckLevel::Warning,
            Some(format!(
                "Gli script non possono girare ({reason}); {} script salvati, nessuno usato da un passo",
                scripts.scripts_total
            )),
        )
    }
}

/// Controllo 16 «SIP cifrato» (spec del SIP su TLS, §19): `ok` se il TLS è
/// spento e nessun tenant lo usa.
pub fn check_sip_tls(input: &CheckInput) -> CheckResult {
    let tls = &input.sip_tls;
    let used = !tls.references.is_empty();
    if !tls.enabled && !used {
        return result(16, CheckLevel::Ok, None);
    }
    let now_ms = input.now.as_millisecond();
    let mut errors = Vec::new();
    let mut warnings = Vec::new();
    if !tls.enabled {
        errors.push(format!(
            "Il SIP cifrato è spento ma lo usano: {}",
            tls_uses_label(&tls.references)
        ));
    } else {
        if !tls.has_source {
            errors.push("Il SIP cifrato è acceso senza una fonte del certificato".to_string());
        } else if let Some(error) = &tls.source_error {
            errors.push(format!("La coppia sorgente non va: {error}"));
        }
        match &tls.active {
            None => {
                errors.push("Il SIP cifrato è acceso senza un certificato installato".to_string())
            }
            Some(active) => {
                let left_ms = active.not_after.timestamp_millis().saturating_sub(now_ms);
                let date = crate::sip_tls::pair::display_date(active.not_after);
                if left_ms <= 0 {
                    errors.push(format!("Il certificato installato è scaduto il {date}"));
                } else if left_ms < SIP_TLS_EXPIRY_WARNING_DAYS * 86_400_000 {
                    warnings.push(format!(
                        "Il certificato installato scade il {date} (fra {} giorni)",
                        left_ms / 86_400_000
                    ));
                }
            }
        }
        if tls.stats.required_closed > 0 {
            errors.push(format!(
                "{} interni «obbligatoria» chiusi: il trasporto TLS non è nella configurazione",
                tls.stats.required_closed
            ));
        }
    }
    let tls_trunks: u32 = tls.references.iter().map(|r| r.trunks).sum();
    if tls_trunks > 0 && !tls.ca_bundle {
        errors.push(format!(
            "{tls_trunks} trunk TLS senza l'archivio delle CA di sistema: non entrano nella configurazione"
        ));
    }
    if let Some(error) = &tls.last_error {
        let newer = tls
            .active
            .as_ref()
            .is_none_or(|active| error.at >= active.installed_at);
        if newer {
            warnings.push(format!(
                "L'ultimo controllo della coppia sorgente è fallito: {}",
                error.message
            ));
        }
    }
    if let Some(active) = &tls.active {
        let uncovered: Vec<&str> = tls
            .sip_hosts
            .iter()
            .filter(|host| !crate::sip_tls::pair::cert_covers_host(&active.sans, host))
            .map(String::as_str)
            .collect();
        if !uncovered.is_empty() {
            warnings.push(format!(
                "Nessun nome del certificato copre l'host SIP: {}",
                uncovered.join(", ")
            ));
        }
    }
    if let Some(mode) = tls.source_key_mode
        && mode & 0o004 != 0
    {
        warnings.push(format!(
            "La chiave sorgente è leggibile da altri (modo {mode:04o})"
        ));
    }
    if let Some(mode) = tls.tls_dir_mode
        && mode != 0o700
    {
        warnings.push(format!("La cartella tls/ di Asterisk ha modo {mode:04o}"));
    }
    let encrypted_phones = tls
        .references
        .iter()
        .any(|r| r.phones > 0 || r.extensions > 0);
    if input.provisioning.allow_plain_http && encrypted_phones {
        warnings.push(
            "L'HTTP in chiaro del provisioning è acceso con telefoni cifrati: in HTTP ricevono 403"
                .to_string(),
        );
    }
    if !errors.is_empty() {
        errors.extend(warnings);
        result(16, CheckLevel::Error, Some(errors.join("; ")))
    } else if !warnings.is_empty() {
        result(16, CheckLevel::Warning, Some(warnings.join("; ")))
    } else {
        result(16, CheckLevel::Ok, None)
    }
}

/// Una riga per controllo: esito, titolo e, se non è `ok`, il rimedio.
pub fn render_report(results: &[CheckResult]) -> String {
    let mut out = String::new();
    for check in results {
        let level = check.level.label();
        if check.level == CheckLevel::Ok && check.remedy.is_empty() {
            out.push_str(&format!("[{level}] {}. {}\n", check.id, check.title));
        } else {
            out.push_str(&format!(
                "[{level}] {}. {}: {}\n",
                check.id, check.title, check.remedy
            ));
        }
    }
    out
}

/// 0 senza errori, 1 con almeno un errore.
pub fn exit_code(results: &[CheckResult]) -> u8 {
    u8::from(results.iter().any(|check| check.level == CheckLevel::Error))
}

// ------------------------------------------------------------ raccolta ----

static CONFIG_PATH: OnceLock<PathBuf> = OnceLock::new();

/// Percorso di `config.toml` in uso, per il controllo dei permessi. Lo
/// imposta `main`; senza, vale il predefinito.
pub fn set_config_path(path: PathBuf) {
    let _ = CONFIG_PATH.set(path);
}

static CONFIG: OnceLock<Config> = OnceLock::new();

/// Configurazione in uso, per i controlli sullo stato del processo (pagina
/// di piattaforma, REST e TUI). Lo imposta `main`.
pub fn set_config(config: Config) {
    let _ = CONFIG.set(config);
}

/// Configurazione impostata da [`set_config`], se c'è.
pub fn runtime_config() -> Option<Config> {
    CONFIG.get().cloned()
}

fn config_path() -> PathBuf {
    CONFIG_PATH
        .get()
        .cloned()
        .unwrap_or_else(|| PathBuf::from(DEFAULT_CONFIG_PATH))
}

/// Valore di `key` nella prima sezione `[section]` di un file `.conf`.
fn conf_value(text: &str, section: &str, key: &str) -> Option<String> {
    let mut current = "";
    for line in text.lines() {
        let line = line.split(';').next().unwrap_or("").trim();
        if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            current = name.trim();
        } else if current == section
            && let Some((k, v)) = line.split_once('=')
            && k.trim() == key
        {
            return Some(v.trim().to_string());
        }
    }
    None
}

fn conf_flag(value: &str) -> Option<bool> {
    match value.to_ascii_lowercase().as_str() {
        "yes" | "true" | "on" | "1" => Some(true),
        "no" | "false" | "off" | "0" => Some(false),
        _ => None,
    }
}

fn file_mode(path: &Path) -> Option<u32> {
    std::fs::metadata(path)
        .ok()
        .map(|meta| meta.permissions().mode() & 0o777)
}

/// `NoNewPrivs` e uid effettivo da `/proc/self/status`.
pub fn parse_proc_status(status: &str) -> (Option<bool>, Option<u32>) {
    let mut no_new_privs = None;
    let mut uid = None;
    for line in status.lines() {
        if let Some(value) = line.strip_prefix("NoNewPrivs:") {
            no_new_privs = value.trim().parse::<u8>().ok().map(|v| v != 0);
        } else if let Some(value) = line.strip_prefix("Uid:") {
            // real, effective, saved, fs
            uid = value
                .split_whitespace()
                .nth(1)
                .and_then(|v| v.parse::<u32>().ok());
        }
    }
    (no_new_privs, uid)
}

/// Informazioni del processo corrente.
pub fn process_info() -> (Option<bool>, Option<u32>) {
    std::fs::read_to_string("/proc/self/status")
        .map(|status| parse_proc_status(&status))
        .unwrap_or((None, None))
}

fn trusted_proxies_custom(config: &Config) -> bool {
    if config.mode != Mode::BehindProxy {
        return false;
    }
    let default: Vec<_> = DEFAULT_TRUSTED_PROXIES
        .iter()
        .filter_map(|value| yggdrasil_telephony::security::Cidr::parse(value).ok())
        .collect();
    config.trusted_proxies != default
}

/// Interni con password debole, per tenant attivo.
/// Il secondo valore è `true` se una lettura è fallita.
async fn weak_passwords(mongo: &MongoContext) -> (Vec<(String, u32)>, bool) {
    let tenants = match list_active_tenants(mongo).await {
        Ok(tenants) => tenants,
        Err(error) => {
            tracing::warn!("controllo password: elenco dei tenant non letto: {error}");
            return (Vec::new(), true);
        }
    };
    let mut failed = false;
    let mut out = Vec::new();
    for tenant in tenants {
        let Ok(slug) = TenantSlug::parse(&tenant.slug) else {
            failed = true;
            continue;
        };
        match yggdrasil_telephony::extension::list_extensions(&mongo.tenant(&slug)).await {
            Ok(extensions) => {
                let count = extensions
                    .iter()
                    .filter(|e| is_weak_password(&e.number, &e.sip_password))
                    .count();
                out.push((tenant.slug, u32::try_from(count).unwrap_or(u32::MAX)));
            }
            Err(error) => {
                failed = true;
                tracing::warn!(
                    "controllo password: interni del tenant {} non letti: {error}",
                    tenant.slug
                );
            }
        }
    }
    (out, failed)
}

/// Parti dell'istantanea che non dipendono da dove gira il controllo.
async fn gather_common(
    config: &Config,
    mongo: &MongoContext,
    asterisk_config_dir: Option<&Path>,
    backup_dir: &Path,
    firmware: (&Path, u64),
    vault_key_path: &Path,
) -> CheckInput {
    // Una lettura fallita non vale mai «ok» né un valore predefinito: il
    // controllo che ne dipende diventa un avviso «non verificabile». Il
    // motivo è fisso, il dettaglio va solo nel log.
    const READ_FAILED: &str = "lettura da MongoDB non riuscita";
    let mut unverifiable: Vec<(u8, String)> = Vec::new();
    let settings = match load_settings(&mongo.control()).await {
        Ok(settings) => settings,
        Err(error) => {
            tracing::warn!("controllo sicurezza: impostazioni non lette: {error}");
            unverifiable.push((6, READ_FAILED.to_string()));
            unverifiable.push((8, READ_FAILED.to_string()));
            SecuritySettings::default()
        }
    };
    let platform_initialized =
        match yggdrasil_auth::bootstrap::is_platform_bootstrapped(mongo).await {
            Ok(initialized) => initialized,
            Err(error) => {
                tracing::warn!("controllo sicurezza: stato della piattaforma non letto: {error}");
                unverifiable.push((9, READ_FAILED.to_string()));
                true
            }
        };
    let backup = match gather_backup(mongo, backup_dir).await {
        Ok(backup) => backup,
        Err(()) => {
            unverifiable.push((13, READ_FAILED.to_string()));
            BackupCheckInput::default()
        }
    };
    let provisioning = match gather_provisioning(mongo, &settings).await {
        Ok(provisioning) => provisioning,
        Err(()) => {
            unverifiable.push((14, READ_FAILED.to_string()));
            ProvisioningCheckInput::default()
        }
    };
    let firmware = match gather_firmware(mongo, firmware.0, firmware.1).await {
        Ok(firmware) => firmware,
        Err(reason) => {
            unverifiable.push((15, reason.to_string()));
            FirmwareCheckInput::default()
        }
    };
    let sip_tls = match gather_sip_tls(config, mongo, asterisk_config_dir).await {
        Ok(sip_tls) => sip_tls,
        Err(reason) => {
            unverifiable.push((16, reason.to_string()));
            SipTlsCheckInput::default()
        }
    };
    let tftp = match gather_tftp(mongo, &settings).await {
        Ok(tftp) => tftp,
        Err(()) => {
            unverifiable.push((17, READ_FAILED.to_string()));
            TftpCheckInput::default()
        }
    };
    let vault = match gather_vault(mongo, vault_key_path).await {
        Ok(vault) => vault,
        Err(reason) => {
            unverifiable.push((18, reason.to_string()));
            VaultCheckInput::default()
        }
    };
    let mut scripts = match gather_scripts(mongo).await {
        Some((scripts_total, scripts_used)) => ScriptsCheckInput {
            scripts_total,
            scripts_used,
            ..ScriptsCheckInput::default()
        },
        // Non va fra i «non verificabili»: un errore di `muspell` o della
        // sonda resta un errore (`check_scripts`).
        None => ScriptsCheckInput {
            scripts_unreadable: true,
            ..ScriptsCheckInput::default()
        },
    };
    match gather_missing_programs(mongo).await {
        Some(missing) => scripts.missing_programs = missing,
        None => scripts.approvals_unreadable = true,
    }
    let (weak, weak_failed) = weak_passwords(mongo).await;
    if weak_failed {
        unverifiable.push((7, READ_FAILED.to_string()));
    }

    let read = |name: &str| {
        asterisk_config_dir.and_then(|dir| std::fs::read_to_string(dir.join(name)).ok())
    };
    let http_conf_bindaddr = read("http.conf").and_then(|t| conf_value(&t, "general", "bindaddr"));
    let manager_enabled = read("manager.conf")
        .and_then(|t| conf_value(&t, "general", "enabled"))
        .and_then(|v| conf_flag(&v));
    let logger_security_json = read("logger.conf").map(|t| logger_security_is_json(&t));

    let mut files = vec![config_path()];
    if let Some(dir) = asterisk_config_dir {
        files.push(dir.join("pjsip.conf"));
        files.push(dir.join("ari.conf"));
    }
    files.push(security_log_path(&crate::config::asterisk_log_path(
        &config.logging,
    )));
    let file_modes = files
        .into_iter()
        .map(|path| {
            let mode = file_mode(&path);
            (path, mode)
        })
        .collect();

    CheckInput {
        mode: config.mode.clone(),
        bind_addr: config.bind_addr,
        trusted_proxies_custom: trusted_proxies_custom(config),
        http_conf_bindaddr,
        manager_enabled,
        logger_security_json,
        file_modes,
        asterisk_running: false,
        runtime: None,
        runtime_age_s: None,
        settings,
        weak_passwords: weak,
        platform_initialized,
        no_new_privs: None,
        uid: None,
        acl_truncated: false,
        unresolved_trunks: Vec::new(),
        unverifiable,
        backup,
        provisioning,
        firmware,
        sip_tls,
        tftp,
        vault,
        scripts,
        now: jiff::Timestamp::now(),
    }
}

/// Script in tutti i tenant e quanti ne usa almeno un passo di un attuatore
/// o di un instradamento dinamico. Un tenant con lo slug non valido o che non
/// si legge si salta con un `warn` (i conteggi degli altri restano); solo
/// l'elenco dei tenant illeggibile rende ignoti i conteggi (`None`).
pub async fn gather_scripts(mongo: &MongoContext) -> Option<(u64, u64)> {
    let slugs = yggdrasil_db::list_tenant_slugs(mongo)
        .await
        .map_err(|error| {
            tracing::warn!("controllo script: tenant non letti: {error}");
        })
        .ok()?;
    let (mut total, mut used) = (0u64, 0u64);
    for slug in slugs {
        let Ok(parsed) = TenantSlug::parse(&slug) else {
            tracing::warn!("controllo script: tenant {slug:?} saltato, slug non valido");
            continue;
        };
        if let Ok((tenant_total, tenant_used)) = tenant_scripts(mongo, &parsed).await {
            total += tenant_total;
            used += tenant_used;
        }
    }
    Some((total, used))
}

/// I record `approved` il cui file non passa i controlli di ogni `exec`
/// ([`crate::scripts::program::verify_program`], P4, P21), come «tenant
/// script nome» in ordine; `None` se le approvazioni non si leggono (dettaglio
/// a `debug`). Nessuna impronta: un `stat` per file.
pub async fn gather_missing_programs(mongo: &MongoContext) -> Option<Vec<String>> {
    let records = yggdrasil_heimdall::exec_approvals::approved_records(&mongo.control())
        .await
        .map_err(|error| {
            tracing::warn!("controllo script: approvazioni exec non lette");
            tracing::debug!("controllo script: lettura delle approvazioni exec: {error}");
        })
        .ok()?;
    let mut missing = Vec::new();
    for record in records {
        if crate::scripts::program::verify_program(&record.request)
            .await
            .is_err()
        {
            missing.push(format!(
                "{} {} {}",
                record.tenant, record.script_name, record.exec_name
            ));
        }
    }
    missing.sort();
    Some(missing)
}

/// Gli script di un tenant e quanti ne usano i passi; l'errore è già nel log.
async fn tenant_scripts(mongo: &MongoContext, slug: &TenantSlug) -> Result<(u64, u64), ()> {
    use yggdrasil_telephony::references::Ref;
    let db = mongo.tenant(slug);
    let slug = slug.as_str();
    let scripts = yggdrasil_heimdall::scripts::list_scripts(&db)
        .await
        .map_err(|error| {
            tracing::warn!("controllo script: script di {slug} non letti, tenant saltato: {error}");
        })?;
    if scripts.is_empty() {
        return Ok((0, 0));
    }
    let (actuators, routes) = futures::try_join!(
        yggdrasil_telephony::actuator::list_actuators(&db),
        yggdrasil_telephony::dynamic_route::list_dynamic_routes(&db)
    )
    .map_err(|error| {
        tracing::warn!("controllo script: passi di {slug} non letti, tenant saltato: {error}");
    })?;
    let references: Vec<Ref> = actuators
        .iter()
        .flat_map(|actuator| actuator.references())
        .chain(routes.iter().flat_map(|route| route.references()))
        .collect();
    let used = scripts
        .iter()
        .filter(|script| references.contains(&Ref::Script(script.id)))
        .count() as u64;
    Ok((scripts.len() as u64, used))
}

/// Il controllo 19 per il controllo d'avvio: nessuna sonda (la prima gira
/// in background, spec degli script §10.5), solo lo stato attuale. Una
/// sonda non ancora conclusa rende il controllo «non verificabile», tranne
/// con `muspell` assente (errore). Gli script restano fermi fino a una
/// sonda riuscita.
pub fn startup_scripts(input: &mut CheckInput, sandbox: &crate::scripts::sandbox::SandboxState) {
    let scripts = &mut input.scripts;
    scripts.muspell_present = crate::scripts::sandbox::muspell_present(sandbox.muspell());
    let status = sandbox.status();
    if status.checked_at.is_some() {
        scripts.probe = Some(status);
    } else {
        scripts.probe = None;
        if scripts.muspell_present {
            input
                .unverifiable
                .push((19, "sonda dell'isolamento in corso".to_string()));
        }
    }
}

/// Sonda dell'isolamento e presenza di `muspell` per il controllo 19.
async fn probe_scripts(
    input: &mut ScriptsCheckInput,
    sandbox: &crate::scripts::sandbox::SandboxState,
) {
    input.muspell_present = crate::scripts::sandbox::muspell_present(sandbox.muspell());
    input.probe = Some(sandbox.probe_now().await);
}

/// Stato del SIP cifrato da `platform_config`, la coppia sorgente letta e
/// validata con le stesse regole del gestore (spec §8.2), usi dei tenant,
/// permessi e host SIP. Una sorgente che questo utente non può leggere
/// (la CLI con un altro utente) rende il controllo «non verificabile».
async fn gather_sip_tls(
    config: &Config,
    mongo: &MongoContext,
    asterisk_config_dir: Option<&Path>,
) -> Result<SipTlsCheckInput, &'static str> {
    use yggdrasil_telephony::sip_tls::{find_ca_bundle, load_sip_tls, tls_references};
    const READ_FAILED: &str = "lettura da MongoDB non riuscita";
    let control = mongo.control();
    let stored = load_sip_tls(&control).await.map_err(|error| {
        tracing::warn!("controllo SIP cifrato: stato non letto: {error}");
        READ_FAILED
    })?;
    let references = tls_references(control.client()).await.map_err(|error| {
        tracing::warn!("controllo SIP cifrato: usi dei tenant non letti: {error}");
        READ_FAILED
    })?;
    let source = crate::sip_tls::resolve_source(config);
    let mut input = SipTlsCheckInput {
        enabled: stored.enabled,
        has_source: source.is_some(),
        active: stored.active,
        last_error: stored.last_error,
        references,
        ca_bundle: find_ca_bundle(Path::new("/")).is_some(),
        tls_dir_mode: asterisk_config_dir
            .and_then(|dir| file_mode(&dir.join(yggdrasil_telephony::sip_tls::TLS_DIR))),
        ..SipTlsCheckInput::default()
    };
    if !input.enabled && input.references.is_empty() {
        return Ok(input);
    }
    if let Some(source) = &source {
        let (cert, key) = match source {
            crate::sip_tls::SourcePaths::Panel { cert, key }
            | crate::sip_tls::SourcePaths::Dedicated { cert, key } => (cert, key),
        };
        input.source_key_mode = file_mode(key);
        let denied = |path: &Path| {
            std::fs::File::open(path)
                .err()
                .is_some_and(|e| e.kind() == std::io::ErrorKind::PermissionDenied)
        };
        if denied(cert) || denied(key) {
            return Err("coppia sorgente non leggibile da questo utente");
        }
        input.source_error = crate::sip_tls::pair::read_pair(cert, key)
            .and_then(|pair| crate::sip_tls::pair::validate(&pair, DateTime::now()))
            .err()
            .map(|error| error.0);
    }
    // Host SIP dei telefoni cifrati: quello del tenant o, se manca, quello
    // della piattaforma.
    let platform = yggdrasil_telephony::provisioning::load_platform(&control)
        .await
        .map_err(|error| {
            tracing::warn!("controllo SIP cifrato: provisioning non letto: {error}");
            READ_FAILED
        })?;
    let platform_host = platform.sip_host.filter(|h| !h.trim().is_empty());
    let mut hosts: Vec<String> = Vec::new();
    for reference in &input.references {
        if reference.phones == 0 && reference.extensions == 0 {
            continue;
        }
        let Ok(slug) = TenantSlug::parse(&reference.tenant) else {
            continue;
        };
        let tenant_host = yggdrasil_telephony::provisioning::peek_settings(&mongo.tenant(&slug))
            .await
            .map_err(|error| {
                tracing::warn!("controllo SIP cifrato: provisioning del tenant non letto: {error}");
                READ_FAILED
            })?
            .and_then(|settings| settings.sip_host)
            .filter(|h| !h.trim().is_empty());
        if let Some(host) = tenant_host.or_else(|| platform_host.clone()) {
            hosts.push(host);
        }
    }
    if input.enabled
        && let Some(host) = &platform_host
    {
        hosts.push(host.clone());
    }
    hosts.sort();
    hosts.dedup();
    input.sip_hosts = hosts;
    Ok(input)
}

/// Libreria da MongoDB, file e modo dalla cartella. Una cartella che esiste
/// ma non si legge (la CLI con un altro utente) rende il controllo «non
/// verificabile», mai una lista di file mancanti falsa.
async fn gather_firmware(
    mongo: &MongoContext,
    dir: &Path,
    quota: u64,
) -> Result<FirmwareCheckInput, &'static str> {
    use crate::provisioning::firmware_files;
    use std::os::unix::fs::MetadataExt;
    let library =
        yggdrasil_telephony::provisioning::firmware_store::list_firmware(&mongo.control())
            .await
            .map_err(|error| {
                tracing::warn!("controllo firmware: libreria non letta: {error}");
                "lettura da MongoDB non riuscita"
            })?;
    let meta = match std::fs::metadata(dir) {
        Ok(meta) => Some(meta),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(_) => return Err("cartella dei firmware non leggibile"),
    };
    if meta.is_some() && std::fs::read_dir(dir).is_err() {
        return Err("cartella dei firmware non leggibile");
    }
    let missing_files = library
        .iter()
        .filter(|entry| !firmware_files::file_present(dir, &entry.sha256))
        .map(|entry| format!("{} {}", entry.vendor.as_str(), entry.version))
        .collect();
    Ok(FirmwareCheckInput {
        dir_mode: meta.as_ref().map(|m| m.permissions().mode() & 0o777),
        dir_owner: meta.as_ref().map(MetadataExt::uid),
        entries: library.len(),
        missing_files,
        orphan_files: firmware_files::orphan_files(dir, &library),
        total_size: library.iter().map(|e| e.size).sum(),
        quota,
    })
}

/// Documento del TFTP, reti fidate e telefoni cifrati per tenant (solo con il
/// TFTP acceso). Lo stato del listener lo aggiunge il processo del servizio.
async fn gather_tftp(
    mongo: &MongoContext,
    settings: &SecuritySettings,
) -> Result<TftpCheckInput, ()> {
    let config = yggdrasil_telephony::provisioning::tftp::load_tftp(&mongo.control())
        .await
        .map_err(|error| {
            tracing::warn!("controllo TFTP: documento non letto: {error}");
        })?;
    let mut input = TftpCheckInput {
        enabled: config.enabled,
        trusted_networks: settings
            .networks
            .iter()
            .any(|entry| entry.zone == Zone::Trusted),
        ..TftpCheckInput::default()
    };
    if !config.enabled {
        return Ok(input);
    }
    let failed = |error: &dyn std::fmt::Display| {
        tracing::warn!("controllo TFTP: telefoni cifrati non letti: {error}");
    };
    let tenants = list_active_tenants(mongo).await.map_err(|e| failed(&e))?;
    for tenant in tenants {
        let Ok(slug) = TenantSlug::parse(&tenant.slug) else {
            continue;
        };
        let db = mongo.tenant(&slug);
        // Interni con cifratura diversa da `nessuna`: i telefoni che li
        // usano ricevono linee cifrate.
        let mut cursor = db
            .collection::<Document>(yggdrasil_telephony::extension::EXTENSIONS_COLLECTION)
            .find(doc! { "encryption": { "$nin": ["nessuna", mongodb::bson::Bson::Null] } })
            .projection(doc! { "_id": 1 })
            .await
            .map_err(|e| failed(&e))?;
        let mut encrypted = Vec::new();
        while cursor.advance().await.map_err(|e| failed(&e))? {
            let raw = cursor.deserialize_current().map_err(|e| failed(&e))?;
            if let Ok(number) = raw.get_str("_id") {
                encrypted.push(number.to_string());
            }
        }
        let count = db
            .collection::<Document>(yggdrasil_telephony::provisioning::PHONES_COLLECTION)
            .count_documents(doc! { "$or": [
                { "transport": "tls" },
                { "extension": { "$in": &encrypted } },
                { "extra_lines.extension": { "$in": &encrypted } },
            ] })
            .await
            .map_err(|e| failed(&e))?;
        if count > 0 {
            input.encrypted_phones.push((
                tenant.slug.clone(),
                u32::try_from(count).unwrap_or(u32::MAX),
            ));
        }
    }
    Ok(input)
}

/// Impostazioni di piattaforma del provisioning, reti fidate e presenza di
/// telefoni nei tenant attivi.
async fn gather_provisioning(
    mongo: &MongoContext,
    settings: &SecuritySettings,
) -> Result<ProvisioningCheckInput, ()> {
    let platform = yggdrasil_telephony::provisioning::load_platform(&mongo.control())
        .await
        .map_err(|error| {
            tracing::warn!("controllo sicurezza: provisioning non letto: {error}");
        })?;
    let tenants = list_active_tenants(mongo).await.map_err(|error| {
        tracing::warn!("controllo provisioning: elenco dei tenant non letto: {error}");
    })?;
    let mut any_tenant_has_phones = false;
    for tenant in tenants {
        let Ok(slug) = TenantSlug::parse(&tenant.slug) else {
            continue;
        };
        let count = mongo
            .tenant(&slug)
            .collection::<Document>(yggdrasil_telephony::provisioning::PHONES_COLLECTION)
            .count_documents(doc! {})
            .limit(1)
            .await
            .map_err(|error| {
                tracing::warn!(
                    "controllo provisioning: telefoni del tenant {} non letti: {error}",
                    tenant.slug
                );
            })?;
        if count > 0 {
            any_tenant_has_phones = true;
            break;
        }
    }
    let public_url = platform.public_url.filter(|url| !url.is_empty());
    Ok(ProvisioningCheckInput {
        enabled: public_url.is_some(),
        allow_plain_http: platform.allow_plain_http,
        public_url_http: public_url
            .as_deref()
            .is_some_and(|url| url.starts_with("http://")),
        any_tenant_has_phones,
        widest_trusted: settings
            .networks
            .iter()
            .filter(|entry| entry.zone == Zone::Trusted)
            .map(|entry| entry.network)
            .collect(),
    })
}

/// Impostazioni ed esito da `platform_config`, file e modo dalla cartella.
async fn gather_backup(mongo: &MongoContext, dir: &Path) -> Result<BackupCheckInput, ()> {
    let (settings, state) = crate::backup::settings::load(&mongo.control())
        .await
        .map_err(|error| {
            tracing::warn!("controllo sicurezza: impostazioni dei backup non lette: {error}");
        })?;
    let outcome = state.ultimo_esito.as_ref();
    let from_outcome = outcome.filter(|o| o.riuscito).map(|o| o.at);
    let from_files = std::fs::read_dir(dir)
        .ok()
        .into_iter()
        .flatten()
        .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
        .filter(|name| crate::backup::archive::is_valid_name(name))
        .filter_map(|name| crate::backup::schedule::timestamp_of(&name))
        .max();
    Ok(BackupCheckInput {
        scheduled: settings.pianificato,
        has_backups: crate::backup::schedule::dir_has_backups(dir),
        last_success: from_outcome.max(from_files),
        last_failed: outcome.is_some_and(|o| !o.riuscito),
        key_saved: state.chiave_salvata,
        dir_mode: file_mode(dir),
    })
}

/// Stato del portafoglio: file della chiave (`vault/master.key` sotto
/// `VAULT_DATA_DIR`, o il percorso del `Vault` in esecuzione) e, per tenant, segreti e segreti che la chiave non decifra. Un file che
/// questo utente non può leggere rende il controllo «non verificabile».
pub async fn gather_vault(
    mongo: &MongoContext,
    path: &Path,
) -> Result<VaultCheckInput, &'static str> {
    use std::os::unix::fs::MetadataExt;
    use yggdrasil_vault::VaultError;
    use yggdrasil_vault::crypto::open;
    use yggdrasil_vault::store::StoredValue;

    const READ_FAILED: &str = "lettura del portafoglio non riuscita";
    let (master, key_invalid) = match yggdrasil_vault::keyfile::read_key(path) {
        Ok(master) => (master, false),
        Err(VaultError::KeyFileInvalid) => (None, true),
        Err(error) => {
            tracing::warn!("controllo sicurezza: file della chiave del portafoglio: {error}");
            return Err("file della chiave del portafoglio non leggibile");
        }
    };
    let key = match std::fs::metadata(path) {
        Ok(meta) => Some(VaultKeyFile {
            mode: meta.mode() & 0o777,
            owner: meta.uid(),
            modified: meta
                .modified()
                .ok()
                .and_then(|time| jiff::Timestamp::try_from(time).ok()),
        }),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => {
            tracing::warn!("controllo sicurezza: file della chiave del portafoglio: {error}");
            return Err("file della chiave del portafoglio non leggibile");
        }
    };
    let mut slugs = yggdrasil_db::list_tenant_slugs(mongo)
        .await
        .map_err(|error| {
            tracing::warn!("controllo sicurezza: tenant non letti: {error}");
            READ_FAILED
        })?;
    slugs.sort();
    let mut tenants = Vec::new();
    for slug in slugs {
        let parsed = TenantSlug::parse(&slug).map_err(|_| READ_FAILED)?;
        let mut cursor = mongo
            .tenant(&parsed)
            .collection::<Document>(yggdrasil_vault::VAULT_SECRETS_COLLECTION)
            .find(doc! {})
            .projection(doc! { "value": 1 })
            .await
            .map_err(|error| {
                tracing::warn!("controllo sicurezza: segreti di {slug} non letti: {error}");
                READ_FAILED
            })?;
        let (mut total, mut undecryptable) = (0u32, 0u32);
        while cursor.advance().await.map_err(|error| {
            tracing::warn!("controllo sicurezza: segreti di {slug} non letti: {error}");
            READ_FAILED
        })? {
            let document: Document = cursor.deserialize_current().map_err(|_| READ_FAILED)?;
            total += 1;
            let opened = master.as_ref().is_some_and(|master| {
                let id = document.get_object_id("_id").map(|id| id.to_hex());
                let value = document
                    .get_document("value")
                    .ok()
                    .and_then(|value| {
                        mongodb::bson::from_document::<StoredValue>(value.clone()).ok()
                    })
                    .and_then(|stored| stored.to_sealed());
                match (id, value) {
                    (Ok(id), Some(sealed)) => open(master, &slug, &id, &sealed).is_ok(),
                    _ => false,
                }
            });
            if !opened {
                undecryptable += 1;
            }
        }
        tenants.push((slug, total, undecryptable));
    }
    Ok(VaultCheckInput {
        key,
        key_invalid,
        tenants,
    })
}

/// Istantanea per la pagina e la TUI: usa lo stato in memoria.
pub async fn gather_in_process(state: &AppState, config: &Config) -> CheckInput {
    let mut input = gather_state(state, config).await;
    // Ogni `check-security` ripete la sonda (spec degli script, §10.5).
    probe_scripts(&mut input.scripts, &state.scripts.sandbox).await;
    input
}

/// Istantanea per il controllo d'avvio: come [`gather_in_process`] ma senza
/// sonda dell'isolamento, che non deve fermare l'avvio ([`startup_scripts`]).
pub async fn gather_at_startup(state: &AppState, config: &Config) -> CheckInput {
    let mut input = gather_state(state, config).await;
    startup_scripts(&mut input, &state.scripts.sandbox);
    input
}

async fn gather_state(state: &AppState, config: &Config) -> CheckInput {
    let mut input = gather_common(
        config,
        &state.mongo,
        Some(&state.asterisk_config_dir),
        state.backup.dir(),
        (
            &state.provisioning.firmware_dir,
            state.provisioning.firmware_limits.max_library,
        ),
        state.vault.key_path(),
    )
    .await;
    let runtime = state.security.runtime();
    let (no_new_privs, uid) = process_info();
    input.asterisk_running = state.asterisk_status.borrow().state == AsteriskState::Running;
    input.acl_truncated = runtime.acl_truncated;
    input.unresolved_trunks = runtime.unresolved_trunks.clone();
    input.runtime = Some(runtime);
    input.runtime_age_s = Some(0);
    input.sip_tls.stats = yggdrasil_telephony::config_gen::last_tls_stats();
    let listener = state.tftp.status();
    if input.tftp.enabled && !listener.listening {
        input.tftp.listener_error = listener.error;
    }
    input.no_new_privs = no_new_privs;
    input.uid = uid;
    input
}

fn runtime_doc(
    runtime: &RuntimeStatus,
    asterisk_running: bool,
    no_new_privs: Option<bool>,
    uid: Option<u32>,
) -> Document {
    let mut doc = doc! {
        "_id": RUNTIME_DOC_ID,
        "updated_at": DateTime::now(),
        "detector_running": runtime.detector_running,
        "asterisk_running": asterisk_running,
        "acl_truncated": runtime.acl_truncated,
        "unresolved_trunks": runtime.unresolved_trunks.clone(),
    };
    doc.insert(
        "no_new_privs",
        no_new_privs.map_or(Bson::Null, Bson::Boolean),
    );
    doc.insert("uid", uid.map_or(Bson::Null, |u| Bson::Int64(i64::from(u))));
    doc.insert(
        "security_log_read_at",
        runtime.security_log_read_at.map_or(Bson::Null, |at| {
            Bson::DateTime(DateTime::from_millis(at.as_millisecond()))
        }),
    );
    doc.insert(
        "security_module_loaded",
        runtime
            .security_module_loaded
            .map_or(Bson::Null, Bson::Boolean),
    );
    doc
}

/// Scrive lo stato osservato nel documento `security_runtime`, letto da
/// `yggdrasil check-security`.
pub async fn write_runtime_doc(state: &AppState) -> Result<(), mongodb::error::Error> {
    let (no_new_privs, uid) = process_info();
    let asterisk_running = state.asterisk_status.borrow().state == AsteriskState::Running;
    let doc = runtime_doc(
        &state.security.runtime(),
        asterisk_running,
        no_new_privs,
        uid,
    );
    state
        .mongo
        .control()
        .collection::<Document>(PLATFORM_CONFIG_COLLECTION)
        .replace_one(doc! { "_id": RUNTIME_DOC_ID }, doc)
        .upsert(true)
        .await
        .map(|_| ())
}

/// Stato letto dal documento `security_runtime`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimeDocument {
    pub runtime: RuntimeStatus,
    pub asterisk_running: bool,
    pub no_new_privs: Option<bool>,
    pub uid: Option<u32>,
    pub age_s: u64,
}

/// Interpreta il documento; `None` se manca o è più vecchio di
/// [`RUNTIME_MAX_AGE_S`].
pub fn parse_runtime_doc(doc: Option<&Document>, now: DateTime) -> Option<RuntimeDocument> {
    let doc = doc?;
    let updated = doc.get_datetime("updated_at").ok()?;
    let age_ms = now
        .timestamp_millis()
        .saturating_sub(updated.timestamp_millis());
    let age_s = u64::try_from(age_ms / 1000).unwrap_or(0);
    if age_s > RUNTIME_MAX_AGE_S {
        return None;
    }
    let flag = |key: &str| doc.get_bool(key).ok();
    let read_at = doc
        .get_datetime("security_log_read_at")
        .ok()
        .and_then(|at| jiff::Timestamp::from_millisecond(at.timestamp_millis()).ok());
    let unresolved = doc
        .get_array("unresolved_trunks")
        .map(|items| {
            items
                .iter()
                .filter_map(|item| item.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    Some(RuntimeDocument {
        runtime: RuntimeStatus {
            detector_running: flag("detector_running").unwrap_or(false),
            security_log_read_at: read_at,
            security_module_loaded: flag("security_module_loaded"),
            acl_truncated: flag("acl_truncated").unwrap_or(false),
            unresolved_trunks: unresolved,
            trunk_ips: Vec::new(),
        },
        asterisk_running: flag("asterisk_running").unwrap_or(false),
        no_new_privs: flag("no_new_privs"),
        uid: doc
            .get_i64("uid")
            .ok()
            .and_then(|uid| u32::try_from(uid).ok()),
        age_s,
    })
}

/// Istantanea per la CLI: usa il documento `security_runtime`. Senza un
/// documento recente i controlli 5, 6 e 10 sono avvisi «non verificabile».
pub async fn gather_cli(config: &Config, mongo: &MongoContext) -> CheckInput {
    let supervisor = yggdrasil_asterisk_supervisor::load_config(&mongo.control())
        .await
        .ok();
    let asterisk_config_dir = supervisor.as_ref().map(|s| s.config_dir.clone());
    let vault_key_path =
        yggdrasil_vault::keyfile::key_path(Path::new(crate::backup::ops::VAULT_DATA_DIR));
    let mut input = gather_common(
        config,
        mongo,
        asterisk_config_dir.as_deref(),
        Path::new(crate::backup::ops::BACKUP_DIR),
        (
            Path::new(crate::provisioning::FIRMWARE_DIR),
            crate::provisioning::FirmwareLimits::default().max_library,
        ),
        &vault_key_path,
    )
    .await;
    let stored = mongo
        .control()
        .collection::<Document>(PLATFORM_CONFIG_COLLECTION)
        .find_one(doc! { "_id": RUNTIME_DOC_ID })
        .await
        .ok()
        .flatten();
    if let Some(found) = parse_runtime_doc(stored.as_ref(), DateTime::now()) {
        input.asterisk_running = found.asterisk_running;
        input.acl_truncated = found.runtime.acl_truncated;
        input.unresolved_trunks = found.runtime.unresolved_trunks.clone();
        input.runtime = Some(found.runtime);
        input.runtime_age_s = Some(found.age_s);
        input.no_new_privs = found.no_new_privs;
        input.uid = found.uid;
    }
    // La sonda dalla CLI, con lo stesso `muspell` del servizio.
    let sandbox = crate::scripts::sandbox::SandboxState::new(
        crate::scripts::sandbox::resolve_muspell(config.scripts.muspell.as_deref()),
        vault_key_path,
    );
    probe_scripts(&mut input.scripts, &sandbox).await;
    input
}

/// URI di MongoDB della CLI: `MONGODB_URI` dall'ambiente o, se manca, la
/// riga `MONGODB_URI=` di `yggdrasil.env` nella cartella di `config_path`.
pub fn mongodb_uri(env_value: Option<String>, config_path: &Path) -> String {
    if let Some(value) = env_value.filter(|v| !v.is_empty()) {
        return value;
    }
    let from_file = config_path
        .parent()
        .map(|dir| dir.join("yggdrasil.env"))
        .and_then(|path| std::fs::read_to_string(path).ok())
        .and_then(|text| {
            text.lines().find_map(|line| {
                let line = line.trim();
                let line = line.strip_prefix("export ").unwrap_or(line).trim_start();
                let value = line.strip_prefix("MONGODB_URI")?.trim_start();
                let value = value.strip_prefix('=')?;
                let value = value.trim().trim_matches(|c| c == '"' || c == '\'');
                (!value.is_empty()).then(|| value.to_string())
            })
        });
    from_file.unwrap_or_else(|| "mongodb://localhost:27017/".to_string())
}
