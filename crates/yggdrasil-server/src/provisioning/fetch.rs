//! Decisione comune di che cosa servire a un telefono (spec §7.2 del pezzo
//! 5): la prende `decide` per l'HTTP (`/_prov/{token}/{file}`, [`super::http`])
//! e per il TFTP ([`crate::tftp`]), che poi la traducono nella propria
//! risposta. Le decisioni sono nell'ordine documentato nell'intestazione di
//! [`super::http`]; `decide` non ha effetti, quelli di una risposta negativa
//! li applica [`apply_refusal`] e quelli di un file servito [`record_served`].
//!
//! Canale (`Channel`): `Https` e `Http` come nel pezzo 1; `Tftp` non passa
//! per il passo 1 (ha il suo interruttore e il suo filtro d'ingresso) e,
//! come l'HTTP in chiaro, non riceve mai la configurazione cifrata (passo
//! 13): motivo `secure_config_over_tftp`, mai `secure_provisioned`.

use super::directory::{DirectoryJob, lock_bucket, profile_lists};
use super::http::masked_path;
use super::profile::{
    FirmwareContext, PhoneFileError, TenantNames, build_profile, common_firmware, firmware_ref,
    note_template_failure, note_template_success, render_phone_file,
};
use crate::security::ProvScanNote;
use crate::security::runner::spawn_prov_scan;
use crate::tenant::AppState;
use mongodb::Database;
use mongodb::bson::DateTime;
use std::net::IpAddr;
use std::path::PathBuf;
use std::time::Instant;
use yggdrasil_db::{TenantSlug, TenantStatus, get_tenant};
use yggdrasil_telephony::provisioning::directory::store::{
    load_directory_settings, personal_owner,
};
use yggdrasil_telephony::provisioning::directory::{
    BUILD_WAIT_S, DirectoryFormat, DirectoryList, DirectoryQuery,
};
use yggdrasil_telephony::provisioning::file_templates::get_firmware_choices;
use yggdrasil_telephony::provisioning::firmware_store::{find_firmware_by_short_id, get_defaults};
use yggdrasil_telephony::provisioning::{
    CommonProfile, FetchScheme, FetchWrite, FilePart, FirmwareEntry, GeneratedFile, LastFetch, Mac,
    PhoneOverrides, ProvisioningSettings, RefusedReason, RequestedFile, Vendor, clean_user_agent,
    effective, effective_firmware, effective_settings, find_model, find_phone, firmware_path,
    generate_common, is_valid_file_name, is_valid_token, mark_secure_provisioned, models_of,
    note_unknown, parse_file_name, peek_settings, provisioning_url, record_fetch, record_refused,
    snom, template_id,
};
use yggdrasil_telephony::security::Cidr;
use yggdrasil_telephony::settings::get_settings;

/// Canale da cui arriva la richiesta.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Channel {
    Https,
    /// HTTP in chiaro (ammesso solo con `allow_plain_http` e IP fidato).
    Http,
    Tftp,
}

impl Channel {
    /// Canale senza cifratura: HTTP e TFTP.
    pub fn is_plain(self) -> bool {
        matches!(self, Self::Http | Self::Tftp)
    }

    /// Schema da annotare in `last_fetch`.
    pub fn fetch_scheme(self) -> FetchScheme {
        match self {
            Self::Https => FetchScheme::Https,
            Self::Http => FetchScheme::Http,
            Self::Tftp => FetchScheme::Tftp,
        }
    }
}

/// Che cosa fare dopo una risposta negativa, se il limitatore la lascia
/// passare.
pub enum Effect {
    None,
    /// Richiesta da fuori le reti del tenant: si segna sul telefono (se c'è).
    Refused {
        db: Database,
        mac: Mac,
    },
    /// Telefono non in inventario: si annota, o oltre la soglia diventa un
    /// evento.
    Unknown {
        db: Database,
        mac: Mac,
        tenant: String,
    },
}

/// Risposta negativa (404 vuoto o 403 per lo schema).
pub struct Refusal {
    pub plain_http: bool,
    pub event: Option<ProvScanNote>,
    pub effect: Effect,
}

impl Refusal {
    pub fn not_found() -> Self {
        Self {
            plain_http: false,
            event: None,
            effect: Effect::None,
        }
    }

    pub fn event(note: ProvScanNote) -> Self {
        Self {
            event: Some(note),
            ..Self::not_found()
        }
    }

    pub fn effect(effect: Effect) -> Self {
        Self {
            effect,
            ..Self::not_found()
        }
    }
}

/// Scaricamento da annotare dopo un 200.
pub struct Fetch {
    pub db: Database,
    pub mac: Mac,
    pub last: LastFetch,
    /// Il file porta TLS o SRTP e il telefono non è ancora segnato
    /// (`secure_provisioned`): da allora riceve anche i valori di «spento».
    pub mark_secure: bool,
}

/// Firmware da servire: la voce e il file sul disco.
pub struct FirmwareFile {
    pub entry: FirmwareEntry,
    pub path: PathBuf,
}

pub enum Decision {
    Serve(GeneratedFile, Option<Fetch>),
    /// Directory del telefono da costruire (pezzo 8): il permesso di
    /// costruzione è già preso e il secchiello del telefono contato.
    Directory(Box<DirectoryJob>),
    Firmware(FirmwareFile),
    Refuse(Refusal),
    /// File con MAC di un telefono con TLS o SRTP chiesto in HTTP in
    /// chiaro: 403, `last_refused` con il motivo, senza evento né
    /// limitatore.
    SecureRefused {
        db: Database,
        mac: Mac,
    },
    /// Rendering del file personalizzato occupato: 503 con
    /// `Retry-After: 5`, senza evento né limitatore.
    Busy,
    /// Errore del database: 500, dettagli nel log.
    Failed,
    /// Troppe richieste di directory dal telefono nel minuto (spec §9.5 del
    /// pezzo 8): 429 con l'attesa, senza evento né limitatore.
    Throttled(std::time::Duration),
}

/// Dati della richiesta che servono alle decisioni.
pub struct Asked<'a> {
    pub ip: IpAddr,
    pub trusted: bool,
    pub channel: Channel,
    pub token: &'a str,
    pub file: &'a str,
    pub user_agent: &'a str,
}

/// Annota il rifiuto di una configurazione cifrata su un canale in chiaro:
/// `last_refused` con il motivo del canale.
pub async fn record_secure_refused(db: &Database, mac: &Mac, asked: &Asked<'_>) {
    let reason = match asked.channel {
        Channel::Tftp => RefusedReason::SecureConfigOverTftp,
        _ => RefusedReason::SecureConfigOverHttp,
    };
    let at = DateTime::now();
    if let Err(error) = record_refused(db, mac, &asked.ip.to_string(), Some(reason), at).await {
        tracing::error!(
            "rifiuto di {} non annotato sul telefono: {error}",
            masked_path(asked.file)
        );
    }
}

/// Annota uno scaricamento riuscito; per un file cifrato di un telefono non
/// ancora segnato, anche `secure_provisioned`.
pub async fn record_served(fetch: &Fetch, masked: &str) {
    note_fetch(fetch, masked).await;
    if fetch.mark_secure
        && let Err(error) = mark_secure_provisioned(&fetch.db, &fetch.mac).await
    {
        tracing::error!("file cifrato di {masked} non annotato sul telefono: {error}");
    }
}

/// Annota lo scaricamento e scrive nel log un cambio di IP del telefono.
async fn note_fetch(fetch: &Fetch, masked: &str) {
    match record_fetch(&fetch.db, &fetch.mac, &fetch.last).await {
        Ok(FetchWrite::Written {
            previous_ip: Some(old),
        }) if old != fetch.last.ip => {
            tracing::info!(
                "il telefono {} scarica la configurazione da un IP nuovo: {old} → {}",
                fetch.mac.display(),
                fetch.last.ip
            );
        }
        Ok(_) => {}
        Err(error) => {
            tracing::error!("scaricamento di {masked} non annotato sul telefono: {error}");
        }
    }
}

/// Effetti di una risposta negativa (annotazioni sul telefono e evento del
/// rilevamento), dopo il limitatore dell'HTTP. Stessa funzione per HTTP e
/// TFTP.
pub async fn apply_refusal(state: &AppState, asked: &Asked<'_>, refusal: Refusal) {
    let now = Instant::now();
    let mut event = refusal.event;
    match refusal.effect {
        Effect::None => {}
        Effect::Refused { db, mac } => {
            let ip = asked.ip.to_string();
            if let Err(error) = record_refused(&db, &mac, &ip, None, DateTime::now()).await {
                tracing::error!(
                    "rifiuto di {} non annotato sul telefono: {error}",
                    masked_path(asked.file)
                );
            }
        }
        Effect::Unknown { db, mac, tenant } => {
            let window = std::time::Duration::from_secs(
                u64::from(state.security.snapshot().settings.prov_scan.window_min) * 60,
            );
            let over = !asked.trusted
                && state
                    .provisioning
                    .with_guard(|guard| guard.unknown.over_threshold(asked.ip, &mac, now, window));
            if over {
                event = Some(ProvScanNote::UnknownMacs { tenant });
            } else if let Err(error) = note_unknown(
                &db,
                &mac,
                &asked.ip.to_string(),
                asked.file,
                asked.user_agent,
                DateTime::now(),
            )
            .await
            {
                tracing::error!(
                    "telefono sconosciuto di {} non annotato: {error}",
                    masked_path(asked.file)
                );
            }
        }
    }
    if let Some(note) = event {
        spawn_prov_scan(state, asked.ip, note);
    }
}

/// Errore del database: nel log (senza token), 500 al telefono.
pub fn failed(asked: &Asked<'_>, error: impl std::fmt::Display) -> Decision {
    tracing::error!(
        "provisioning {}: errore del database: {error}",
        masked_path(asked.file)
    );
    Decision::Failed
}

/// `ip` sta in una delle reti (già validate al salvataggio; una rete
/// illeggibile non ammette nessuno).
fn inside(networks: &[String], ip: IpAddr) -> bool {
    networks
        .iter()
        .filter_map(|network| Cidr::parse(network).ok())
        .any(|network| network.contains(ip))
}

/// Le decisioni nell'ordine della spec, senza effetti: quelli delle risposte
/// negative li applica [`apply_refusal`] (l'HTTP prima passa dal
/// limitatore di `http::refuse`). Il nome è `asked.file`, riconosciuto con
/// [`parse_file_name`] (la directory Poly `<mac>-directory.xml` compresa).
pub async fn decide(state: &AppState, asked: &Asked<'_>) -> Decision {
    let requested = parse_file_name(asked.file);
    decide_with(state, asked, requested, &DirectoryQuery::default()).await
}

/// Come [`decide`], con la richiesta già riconosciuta: la rotta della
/// directory (`dir/{mac}/{name}`) la ricava dal percorso e dalla query
/// (`None`: MAC, nome o parametri non validi, 404 senza evento dopo i passi
/// comuni). `query` vale solo per la directory.
pub async fn decide_with(
    state: &AppState,
    asked: &Asked<'_>,
    requested: Option<RequestedFile>,
    query: &DirectoryQuery,
) -> Decision {
    let platform = state.provisioning.platform();

    // 1. Schema: prima del token.
    if asked.channel == Channel::Http && !(platform.allow_plain_http && asked.trusted) {
        return Decision::Refuse(Refusal {
            plain_http: true,
            ..Refusal::not_found()
        });
    }

    // 2. Forma del token e del nome.
    if !is_valid_token(asked.token) {
        return Decision::Refuse(Refusal::event(ProvScanNote::InvalidToken));
    }
    if !is_valid_file_name(asked.file) {
        return Decision::Refuse(Refusal::not_found());
    }

    // 3. Indice dei token.
    let now = DateTime::now();
    let Some(slug) = state
        .provisioning
        .read_index(|index| index.lookup(asked.token, now).map(str::to_string))
    else {
        return Decision::Refuse(Refusal::event(ProvScanNote::UnknownToken));
    };

    // 4. Tenant attivo, letto a ogni richiesta (Ruling 3).
    let Ok(tenant) = TenantSlug::parse(&slug) else {
        return Decision::Refuse(Refusal::not_found());
    };
    let tenant_name = match get_tenant(&state.mongo, &tenant).await {
        Ok(Some(document)) if document.status == TenantStatus::Active => document.display_name,
        Ok(_) => return Decision::Refuse(Refusal::not_found()),
        Err(error) => return failed(asked, error),
    };
    let db = state.mongo.tenant(&tenant);
    let settings = match peek_settings(&db).await {
        Ok(Some(settings)) => settings,
        Ok(None) => return Decision::Refuse(Refusal::event(ProvScanNote::UnknownToken)),
        Err(error) => return failed(asked, error),
    };
    // L'indice può essere vecchio fino a 60 s: il token deve essere ancora
    // l'attuale o il precedente in grazia.
    let current = settings.token == asked.token;
    let previous = settings.previous_token.as_deref() == Some(asked.token)
        && settings.previous_until.is_some_and(|until| until > now);
    if !current && !previous {
        return Decision::Refuse(Refusal::event(ProvScanNote::UnknownToken));
    }

    // 5. Provisioning configurato dalla piattaforma.
    let Some(effective) = effective(&platform, &settings) else {
        return Decision::Refuse(Refusal::not_found());
    };

    // 6. Reti del tenant.
    if !settings.networks.is_empty() && !inside(&settings.networks, asked.ip) {
        return Decision::Refuse(match requested {
            Some(RequestedFile::MacFile { mac, .. } | RequestedFile::Directory { mac, .. }) => {
                Refusal::effect(Effect::Refused { db, mac })
            }
            _ => Refusal::not_found(),
        });
    }

    // 7. Nome riconosciuto.
    let Some(requested) = requested else {
        return Decision::Refuse(Refusal::not_found());
    };
    let url = provisioning_url(&effective.public_url, &settings.token);

    let control = state.mongo.control();
    match requested {
        // 8. Firmware: la voce, effettiva per almeno un modello del tenant.
        RequestedFile::Firmware { short_id } => {
            let entry = match find_firmware_by_short_id(&control, &short_id).await {
                Ok(Some(entry)) => entry,
                Ok(None) => return Decision::Refuse(Refusal::not_found()),
                Err(error) => return failed(asked, error),
            };
            let (choices, defaults) = match (
                get_firmware_choices(&db).await,
                get_defaults(&control).await,
            ) {
                (Ok(choices), Ok(defaults)) => (choices, defaults),
                (Err(error), _) | (_, Err(error)) => return failed(asked, error),
            };
            let library = std::slice::from_ref(&entry);
            let effective_somewhere = models_of(entry.vendor)
                .filter(|model| entry.models.iter().any(|m| m == model.model))
                .any(|model| {
                    let key = template_id(model.vendor, model.model);
                    effective_firmware(
                        model,
                        choices.choices.get(&key),
                        defaults.defaults.get(&key).map(String::as_str),
                        library,
                    )
                    .0
                    .is_some()
                });
            if !effective_somewhere {
                return Decision::Refuse(Refusal::not_found());
            }
            let Some(path) = firmware_path(&state.provisioning.firmware_dir, &entry.sha256) else {
                tracing::error!(
                    "firmware sha256:{}: SHA-256 non valido nella libreria",
                    entry.short_id
                );
                return Decision::Refuse(Refusal::not_found());
            };
            Decision::Firmware(FirmwareFile { entry, path })
        }
        // 9. Stato del firmware Snom: solo con un firmware effettivo.
        RequestedFile::FirmwareStatus { model } => {
            let firmware = match FirmwareContext::load(&control, &db).await {
                Ok(firmware) => firmware,
                Err(error) => return failed(asked, error),
            };
            match firmware.effective(model).0 {
                Some(entry) => Decision::Serve(
                    snom::firmware_status_file(model, &firmware_ref(entry, &url)),
                    None,
                ),
                None => Decision::Refuse(Refusal::not_found()),
            }
        }
        // 10. File comune: basta il token.
        RequestedFile::Common { model } => {
            let timezone = match get_settings(&db).await {
                Ok(tenant_settings) => tenant_settings.timezone,
                Err(error) => return failed(asked, error),
            };
            let firmware = match FirmwareContext::load(&control, &db).await {
                Ok(firmware) => common_firmware(&firmware, model, &url),
                Err(error) => return failed(asked, error),
            };
            let common = CommonProfile {
                provisioning_url: url,
                settings: effective_settings(&timezone, &settings, &PhoneOverrides::default()),
                resync_min: settings.resync_min,
                firmware,
            };
            Decision::Serve(generate_common(model, &common), None)
        }
        // Directory del telefono (pezzo 8, spec §9.2).
        RequestedFile::Directory { mac, format } => {
            let target = DirectoryTarget {
                db,
                slug,
                mac,
                format,
                url,
                sip_host: &effective.sip_host,
                settings: &settings,
            };
            decide_directory(state, asked, target, query).await
        }
        // 11. File del telefono.
        RequestedFile::MacFile {
            candidates,
            part,
            mac,
        } => {
            let phone = match find_phone(&db, &mac).await {
                Ok(Some(phone)) => phone,
                Ok(None) => {
                    return Decision::Refuse(Refusal::effect(Effect::Unknown {
                        db,
                        mac,
                        tenant: slug,
                    }));
                }
                Err(error) => return failed(asked, error),
            };
            // Il nome deve essere uno di quelli che il produttore del
            // telefono chiede: il file nel formato sbagliato non esce mai.
            if !candidates.contains(&phone.vendor) {
                return Decision::Refuse(Refusal::not_found());
            }
            let Some(model) = find_model(phone.vendor, &phone.model) else {
                tracing::warn!(
                    "il telefono {} ha un modello fuori catalogo",
                    phone.mac.display()
                );
                return Decision::Refuse(Refusal::not_found());
            };
            if part == FilePart::PolyPhone && phone.vendor != Vendor::Poly {
                return Decision::Refuse(Refusal::not_found());
            }
            // 12. Linee, tasti, impostazioni e firmware; un interno assente
            // lascia la sua linea senza account, un tasto orfano si salta.
            let firmware = match FirmwareContext::load(&control, &db).await {
                Ok(firmware) => firmware,
                Err(error) => return failed(asked, error),
            };
            let built = match build_profile(
                &db,
                &firmware,
                &phone,
                model,
                &effective.sip_host,
                url,
                &settings,
            )
            .await
            {
                Ok(built) => built,
                Err(error) => return failed(asked, error),
            };
            // 13. Configurazione cifrata: mai su un canale in chiaro (HTTP o
            // TFTP; spec §11 del pezzo 4 e §8.3 del pezzo 5), prima del file
            // personalizzato, che non può togliere TLS o SRTP dal profilo.
            // Il TFTP vale sempre, anche con `allow_plain_http`.
            if asked.channel.is_plain() && built.profile.needs_secure_channel() {
                tracing::warn!(
                    "configurazione cifrata del telefono {} del tenant {slug} chiesta in {} \
                     in chiaro da {}: rifiutata",
                    phone.mac.display(),
                    if asked.channel == Channel::Tftp {
                        "TFTP"
                    } else {
                        "HTTP"
                    },
                    asked.ip
                );
                return Decision::SecureRefused { db, mac: phone.mac };
            }
            // 14. File personalizzato; con un errore il file generato.
            let names = TenantNames {
                slug: &slug,
                name: &tenant_name,
            };
            let rendered =
                match render_phone_file(&state.provisioning, &db, &built, part, names).await {
                    Ok(rendered) => rendered,
                    // Rendering occupato: non è colpa del template, il
                    // telefono riprova (mai il file generato al posto del
                    // personalizzato, nessun `last_error`).
                    Err(PhoneFileError::Busy) => {
                        tracing::info!(
                            "rendering del file personalizzato occupato per il telefono {} \
                             del tenant {slug}: 503",
                            phone.mac.display()
                        );
                        return Decision::Busy;
                    }
                    Err(PhoneFileError::Store(error)) => return failed(asked, error),
                };
            match (&rendered.template, &rendered.error) {
                (Some(template), Some(error)) => {
                    note_template_failure(&db, &slug, &built.profile, template, error).await;
                }
                (Some(template), None) => {
                    note_template_success(&db, &built.profile, template).await;
                }
                (None, _) => {}
            }
            let generated = rendered.file;
            let fetch = Fetch {
                // Un canale in chiaro non arriva qui con un profilo cifrato
                // (passo 13): il TFTP non segna mai il telefono.
                mark_secure: !asked.channel.is_plain()
                    && built.profile.needs_secure_channel()
                    && !phone.secure_provisioned,
                db,
                mac: phone.mac,
                last: LastFetch {
                    at: now,
                    ip: asked.ip.to_string(),
                    file: asked.file.to_string(),
                    user_agent: clean_user_agent(asked.user_agent),
                    scheme: asked.channel.fetch_scheme(),
                },
            };
            Decision::Serve(generated, Some(fetch))
        }
    }
}

/// Directory chiesta, dopo i passi comuni.
struct DirectoryTarget<'a> {
    db: Database,
    slug: String,
    mac: Mac,
    format: DirectoryFormat,
    /// URL di provisioning con il token attuale (`…/_prov/<token>/`).
    url: String,
    sip_host: &'a str,
    settings: &'a ProvisioningSettings,
}

/// Elenco singolo chiesto dal formato (o dal `list` del JSON), se c'è.
fn asked_list(format: DirectoryFormat, query: &DirectoryQuery) -> Option<DirectoryList> {
    match format {
        DirectoryFormat::YealinkList(list)
        | DirectoryFormat::SnomDir(list)
        | DirectoryFormat::SnomSearch(list) => Some(list),
        DirectoryFormat::Json => query.list.single(),
        DirectoryFormat::SnomTbook
        | DirectoryFormat::SnomMenu
        | DirectoryFormat::Grandstream
        | DirectoryFormat::Fanvil
        | DirectoryFormat::Poly => None,
    }
}

/// Passi della directory dopo i comuni (spec §9.2 del pezzo 8): TFTP,
/// directory o elenco spenti, telefono assente, produttore, canale sicuro,
/// costruzioni contemporanee, secchiello del telefono.
async fn decide_directory(
    state: &AppState,
    asked: &Asked<'_>,
    target: DirectoryTarget<'_>,
    query: &DirectoryQuery,
) -> Decision {
    let DirectoryTarget {
        db,
        slug,
        mac,
        format,
        url,
        sip_host,
        settings,
    } = target;
    // 1. Mai via TFTP, senza evento.
    if asked.channel == Channel::Tftp {
        return Decision::Refuse(Refusal::not_found());
    }
    // 2. Directory o elenco chiesto spenti dal tenant.
    let directory = match load_directory_settings(&db).await {
        Ok(directory) => directory,
        Err(error) => return failed(asked, error),
    };
    if !directory.enabled
        || asked_list(format, query).is_some_and(|list| !directory.list_enabled(list))
    {
        return Decision::Refuse(Refusal::not_found());
    }
    // 3. Telefono assente: come un file con MAC sconosciuto.
    let phone = match find_phone(&db, &mac).await {
        Ok(Some(phone)) => phone,
        Ok(None) => {
            return Decision::Refuse(Refusal::effect(Effect::Unknown {
                db,
                mac,
                tenant: slug,
            }));
        }
        Err(error) => return failed(asked, error),
    };
    // 4. Il formato di un produttore solo ai suoi telefoni; il JSON a tutti.
    if format.vendor().is_some_and(|vendor| vendor != phone.vendor) {
        return Decision::Refuse(Refusal::not_found());
    }
    let Some(model) = find_model(phone.vendor, &phone.model) else {
        tracing::warn!(
            "il telefono {} ha un modello fuori catalogo",
            phone.mac.display()
        );
        return Decision::Refuse(Refusal::not_found());
    };
    // 5. Telefono cifrato in HTTP in chiaro: la regola della configurazione.
    if asked.channel == Channel::Http {
        let built = match build_profile(
            &db,
            &FirmwareContext::default(),
            &phone,
            model,
            sip_host,
            url.clone(),
            settings,
        )
        .await
        {
            Ok(built) => built,
            Err(error) => return failed(asked, error),
        };
        if built.profile.needs_secure_channel() {
            tracing::warn!(
                "rubrica del telefono cifrato {} del tenant {slug} chiesta in HTTP in chiaro \
                 da {}: rifiutata",
                phone.mac.display(),
                asked.ip
            );
            return Decision::SecureRefused { db, mac: phone.mac };
        }
    }
    // 6. Costruzioni contemporanee: attesa breve, poi 503 senza evento.
    let permit = match tokio::time::timeout(
        std::time::Duration::from_secs(BUILD_WAIT_S),
        state.provisioning.directory_builds.clone().acquire_owned(),
    )
    .await
    {
        Ok(Ok(permit)) => permit,
        _ => {
            tracing::info!(
                "costruzioni della rubrica occupate per il telefono {} del tenant {slug}: 503",
                phone.mac.display()
            );
            return Decision::Busy;
        }
    };
    // 7. Richieste del telefono nel minuto.
    let counted = lock_bucket(&state.provisioning, |bucket| {
        bucket.check(&slug, &phone.mac, Instant::now())
    });
    if let Err(wait) = counted {
        return Decision::Throttled(wait);
    }
    // 8. Elenchi da costruire: personali solo in HTTPS (spec §8.3).
    let owner = if asked.channel == Channel::Https && directory.personal {
        match personal_owner(&db, &phone).await {
            Ok(owner) => owner,
            Err(error) => return failed(asked, error),
        }
    } else {
        None
    };
    let lists = match profile_lists(&db, &directory, &phone).await {
        Ok(lists) => lists,
        Err(error) => return failed(asked, error),
    };
    let country = match get_settings(&db).await {
        Ok(tenant_settings) => tenant_settings.default_country,
        Err(error) => return failed(asked, error),
    };
    let base = url.trim_end_matches('/');
    Decision::Directory(Box::new(DirectoryJob {
        dir_url: format!("{base}/dir/{}", phone.mac.as_str()),
        db,
        slug,
        phone,
        format,
        query: query.clone(),
        settings: directory,
        owner,
        lists,
        country,
        permit,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn channel_is_plain() {
        assert!(!Channel::Https.is_plain());
        assert!(Channel::Http.is_plain());
        assert!(Channel::Tftp.is_plain());
        assert_eq!(Channel::Tftp.fetch_scheme(), FetchScheme::Tftp);
        assert_eq!(Channel::Http.fetch_scheme(), FetchScheme::Http);
        assert_eq!(Channel::Https.fetch_scheme(), FetchScheme::Https);
    }
}
