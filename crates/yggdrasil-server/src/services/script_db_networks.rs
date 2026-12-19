//! Indirizzi non pubblici ammessi dalla piattaforma per i database degli
//! script (Fase 5, pezzo 6, spec `2026-12-19-phase5-db-design.md` §14).
//!
//! Una lista di piattaforma, solo per i database: ogni voce è una rete tutta
//! interna, tutta nel loopback o tutta nel link-local, con 1-10 porte
//! obbligatorie e i tenant che la usano (`None` per tutti). Sta nel
//! documento `_id: "script_db_networks"` di `platform_config` e in memoria
//! in [`crate::scripts::ScriptsShared::db_networks`], letta a ogni
//! connessione: un salvataggio vale dalla connessione successiva.
//!
//! Come [`super::webhooks::set_webhook_networks`]: sostituzione della lista
//! intera, lucchetto delle scritture, cache, audit di piattaforma
//! `script_db.networks.set`. Una voce che comprende il MongoDB del
//! centralino ([`crate::scripts::db::own_mongo`]) si rifiuta.
//!
//! I messaggi d'errore sono testo nostro, con la rete come la scrive
//! [`Cidr`] (mai il testo di serde o di MongoDB); la UI e la TUI li
//! traducono nei testi dell'elenco chiuso.

use std::collections::HashSet;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::sync::{Arc, PoisonError};

use mongodb::Database;
use mongodb::bson::doc;
use serde::{Deserialize, Serialize};
use yggdrasil_telephony::security::Cidr;
use yggdrasil_telephony::settings::PLATFORM_CONFIG_COLLECTION;
use yggdrasil_wire::security::ScriptDbNetworkRow;

use super::{ServiceError, platform_audit};
use crate::scripts::db::ScriptDbNetwork;
use crate::scripts::db::own_mongo;
use crate::tenant::AppState;
use crate::webhooks::net::{AddressClass, classify};

/// `_id` del documento della lista in `platform_config`.
pub const DOCUMENT_ID: &str = "script_db_networks";
/// Al più 50 voci (§14.1).
pub const MAX_ENTRIES: usize = 50;
/// Al più 10 porte per voce, almeno una (§14.1).
pub const MAX_PORTS: usize = 10;
/// Campo degli errori di validazione.
pub const FIELD: &str = "networks";
/// Testo del rifiuto di una voce che comprende il MongoDB del centralino.
pub const OWN_MONGO_TEXT: &str = "comprende il MongoDB del centralino";

#[derive(Serialize, Deserialize)]
struct Stored {
    #[serde(rename = "_id")]
    id: String,
    networks: Vec<ScriptDbNetwork>,
}

/// La lista salvata; vuota se non è mai stato salvato nulla.
async fn load_stored(control: &Database) -> Result<Vec<ScriptDbNetwork>, ServiceError> {
    let stored = control
        .collection::<Stored>(PLATFORM_CONFIG_COLLECTION)
        .find_one(doc! { "_id": DOCUMENT_ID })
        .await
        .map_err(ServiceError::internal)?;
    Ok(stored.map(|stored| stored.networks).unwrap_or_default())
}

async fn save_stored(control: &Database, networks: &[ScriptDbNetwork]) -> Result<(), ServiceError> {
    let stored = Stored {
        id: DOCUMENT_ID.to_string(),
        networks: networks.to_vec(),
    };
    control
        .collection::<Stored>(PLATFORM_CONFIG_COLLECTION)
        .replace_one(doc! { "_id": DOCUMENT_ID }, &stored)
        .upsert(true)
        .await
        .map_err(ServiceError::internal)?;
    Ok(())
}

fn set_cache(state: &AppState, networks: Vec<ScriptDbNetwork>) {
    *state
        .scripts
        .db_networks
        .write()
        .unwrap_or_else(PoisonError::into_inner) = Arc::new(networks);
}

/// Legge la lista salvata nella cache (all'avvio e a ogni giro di [`run`]:
/// vale anche dopo un ripristino del backup). Sotto il lucchetto delle
/// scritture, così una lettura vecchia non copre un salvataggio. Un errore
/// di lettura lascia la cache com'era e va nel log senza il testo del
/// driver.
pub async fn load(state: &AppState) {
    let _guard = WRITE_LOCK.lock().await;
    match load_stored(&state.mongo.control()).await {
        Ok(networks) => set_cache(state, networks),
        Err(_) => tracing::warn!("lista dei database degli script non letta"),
    }
}

/// La lista salvata e gli indirizzi del MongoDB del centralino
/// (`mongo_uri`, mai nel log), subito e ogni 5 minuti, fino a
/// `state.shutdown`. La politica di destinazione è quella dei webhook (in
/// produzione vuota).
pub async fn run(state: AppState, mongo_uri: String) {
    loop {
        load(&state).await;
        let policy = state.services.webhooks().policy();
        own_mongo::refresh(&state.scripts, &mongo_uri, &policy).await;
        tokio::select! {
            () = state.shutdown.cancelled() => break,
            () = tokio::time::sleep(own_mongo::REFRESH_EVERY) => {}
        }
    }
}

/// La lista come la vedono API, pannello e TUI.
pub async fn script_db_networks(state: &AppState) -> Result<Vec<ScriptDbNetworkRow>, ServiceError> {
    Ok(load_stored(&state.mongo.control())
        .await?
        .into_iter()
        .map(row_of)
        .collect())
}

fn row_of(entry: ScriptDbNetwork) -> ScriptDbNetworkRow {
    ScriptDbNetworkRow {
        network: entry.network.to_string(),
        ports: entry.ports,
        tenants: entry.tenants,
    }
}

/// Dove sta un indirizzo per la lista: le tre classi ammesse e il resto.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Internal,
    Loopback,
    LinkLocal,
    Public,
    Never,
}

fn kind(ip: IpAddr) -> Kind {
    let loopback_or_link = match ip {
        IpAddr::V4(v4) if v4.is_loopback() => Some(Kind::Loopback),
        IpAddr::V4(v4) if v4.is_link_local() => Some(Kind::LinkLocal),
        IpAddr::V6(v6) if v6 == Ipv6Addr::LOCALHOST => Some(Kind::Loopback),
        IpAddr::V6(v6) if v6.segments()[0] & 0xffc0 == 0xfe80 => Some(Kind::LinkLocal),
        _ => None,
    };
    if let Some(kind) = loopback_or_link {
        return kind;
    }
    match classify(ip) {
        AddressClass::Internal => Kind::Internal,
        AddressClass::Public => Kind::Public,
        AddressClass::Forbidden => Kind::Never,
    }
}

/// Ultimo indirizzo della rete.
fn last_address(network: &Cidr) -> IpAddr {
    match network.addr() {
        IpAddr::V4(addr) => {
            let host = u32::MAX
                .checked_shr(u32::from(network.prefix()))
                .unwrap_or(0);
            IpAddr::V4(Ipv4Addr::from(u32::from(addr) | host))
        }
        IpAddr::V6(addr) => {
            let host = u128::MAX
                .checked_shr(u32::from(network.prefix()))
                .unwrap_or(0);
            IpAddr::V6(Ipv6Addr::from(u128::from(addr) | host))
        }
    }
}

/// La rete sta tutta in una delle tre classi ammesse (§14.1): primo e ultimo
/// indirizzo nella stessa, perché le classi sono blocchi allineati.
fn check_class(network: &Cidr) -> Result<(), ServiceError> {
    let first = kind(network.addr());
    let last = kind(last_address(network));
    if first != last {
        return Err(ServiceError::invalid(
            FIELD,
            format!(
                "la rete {network} non sta tutta in una classe ammessa: interna, loopback o link-local"
            ),
        ));
    }
    match first {
        Kind::Internal | Kind::Loopback | Kind::LinkLocal => Ok(()),
        Kind::Public => Err(ServiceError::invalid(
            FIELD,
            format!("la rete {network} è pubblica: un indirizzo pubblico è già raggiungibile"),
        )),
        Kind::Never => Err(ServiceError::invalid(
            FIELD,
            format!("la rete {network} non si ammette mai"),
        )),
    }
}

fn check_ports(network: &Cidr, ports: Vec<u16>) -> Result<Vec<u16>, ServiceError> {
    let mut unique: Vec<u16> = Vec::with_capacity(ports.len());
    for port in ports {
        if port == 0 {
            return Err(ServiceError::invalid(
                FIELD,
                format!("la rete {network} ha la porta 0: le porte vanno da 1 a 65535"),
            ));
        }
        if !unique.contains(&port) {
            unique.push(port);
        }
    }
    if unique.is_empty() || unique.len() > MAX_PORTS {
        return Err(ServiceError::invalid(
            FIELD,
            format!("la rete {network} vuole da 1 a {MAX_PORTS} porte"),
        ));
    }
    Ok(unique)
}

fn check_tenants(
    network: &Cidr,
    tenants: Option<Vec<String>>,
    known: &[String],
) -> Result<Option<Vec<String>>, ServiceError> {
    let Some(list) = tenants else {
        return Ok(None);
    };
    if list.is_empty() {
        return Err(ServiceError::invalid(
            FIELD,
            format!("la rete {network} ha un elenco di tenant vuoto: usare null per tutti"),
        ));
    }
    let mut slugs: Vec<String> = Vec::with_capacity(list.len());
    for slug in list {
        if !known.contains(&slug) {
            // Lo slug sconosciuto non si ripete: può essere testo qualsiasi.
            return Err(ServiceError::invalid(
                FIELD,
                format!("la rete {network} nomina un tenant sconosciuto"),
            ));
        }
        if !slugs.contains(&slug) {
            slugs.push(slug);
        }
    }
    Ok(Some(slugs))
}

/// La voce comprende una coppia del MongoDB del centralino (§11.5).
fn covers_own_mongo(entry: &ScriptDbNetwork, own: &[(IpAddr, u16)]) -> bool {
    own.iter()
        .any(|(ip, port)| entry.ports.contains(port) && entry.network.contains(*ip))
}

/// Soggetto d'audit (Valori del piano): `rete porte tenant; …`, con le porte
/// separate da virgola e i tenant fra parentesi quadre (`[tutti]` per
/// tutti); `nessuna` per l'elenco vuoto.
fn subject(networks: &[ScriptDbNetwork]) -> String {
    if networks.is_empty() {
        return "nessuna".to_string();
    }
    networks
        .iter()
        .map(|entry| {
            let ports = entry
                .ports
                .iter()
                .map(u16::to_string)
                .collect::<Vec<_>>()
                .join(",");
            let tenants = match &entry.tenants {
                Some(list) => list.join(", "),
                None => "tutti".to_string(),
            };
            format!("{} {ports} [{tenants}]", entry.network)
        })
        .collect::<Vec<_>>()
        .join("; ")
}

/// Serializza le scritture: salvataggio e cache restano coerenti.
static WRITE_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Convalida le righe: CIDR con i bit dell'host azzerati, classe ammessa,
/// porte, tenant esistenti, nessuna voce ripetuta, al più 50, nessuna voce
/// che comprende il MongoDB del centralino.
fn validate(
    rows: Vec<ScriptDbNetworkRow>,
    known: &[String],
    own: &[(IpAddr, u16)],
) -> Result<Vec<ScriptDbNetwork>, ServiceError> {
    if rows.len() > MAX_ENTRIES {
        return Err(ServiceError::invalid(
            FIELD,
            format!("al più {MAX_ENTRIES} voci"),
        ));
    }
    let mut entries = Vec::with_capacity(rows.len());
    let mut seen = HashSet::new();
    for row in rows {
        let network = Cidr::parse(row.network.trim())
            .map_err(|_| ServiceError::invalid(FIELD, "una rete non è un CIDR valido"))?;
        check_class(&network)?;
        let ports = check_ports(&network, row.ports)?;
        let tenants = check_tenants(&network, row.tenants, known)?;
        let entry = ScriptDbNetwork {
            network,
            ports,
            tenants,
        };
        if covers_own_mongo(&entry, own) {
            return Err(ServiceError::invalid(
                FIELD,
                format!("la rete {network} {OWN_MONGO_TEXT}"),
            ));
        }
        let mut key_ports = entry.ports.clone();
        key_ports.sort_unstable();
        let mut key_tenants = entry.tenants.clone();
        if let Some(list) = key_tenants.as_mut() {
            list.sort();
        }
        if !seen.insert((network, key_ports, key_tenants)) {
            return Err(ServiceError::invalid(
                FIELD,
                format!("la rete {network} è ripetuta con le stesse porte e gli stessi tenant"),
            ));
        }
        entries.push(entry);
    }
    Ok(entries)
}

/// Sostituisce la lista intera; vale dalla connessione successiva. Risponde
/// con la lista riletta. L'audit di piattaforma `script_db.networks.set`
/// non scritto va nel log, come per le reti dei webhook.
pub async fn set_script_db_networks(
    state: &AppState,
    ctx: &super::security::PlatformCtx,
    rows: Vec<ScriptDbNetworkRow>,
) -> Result<Vec<ScriptDbNetworkRow>, ServiceError> {
    let known = yggdrasil_db::list_tenant_slugs(&state.mongo)
        .await
        .map_err(ServiceError::internal)?;
    let own = own_mongo::current(&state.scripts);
    let entries = validate(rows, &known, &own)?;
    {
        let _guard = WRITE_LOCK.lock().await;
        save_stored(&state.mongo.control(), &entries).await?;
        set_cache(state, entries.clone());
    }
    if let Err(error) = platform_audit::record(
        &state.mongo.control(),
        &ctx.admin.0,
        platform_audit::SCRIPT_DB_NETWORKS_SET,
        &subject(&entries),
        ctx.ip,
    )
    .await
    {
        tracing::warn!(
            "audit di piattaforma non scritto ({}, utente {}): {error:?}",
            platform_audit::SCRIPT_DB_NETWORKS_SET,
            ctx.admin.0
        );
    }
    script_db_networks(state).await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(network: &str, ports: &[u16]) -> ScriptDbNetworkRow {
        ScriptDbNetworkRow {
            network: network.to_string(),
            ports: ports.to_vec(),
            tenants: None,
        }
    }

    #[test]
    fn classes_of_networks() {
        for ok in [
            "10.0.0.0/8",
            "192.168.1.0/24",
            "100.64.0.0/10",
            "fd00::/8",
            "127.0.0.0/8",
            "127.0.0.1",
            "::1",
            "169.254.0.0/16",
            "fe80::/10",
            "::ffff:127.0.0.1",
        ] {
            assert!(
                validate(vec![row(ok, &[5432])], &[], &[]).is_ok(),
                "{ok} va ammessa"
            );
        }
        for bad in [
            "8.8.8.0/24",
            "0.0.0.0/8",
            "0.0.0.0/0",
            "224.0.0.0/4",
            "255.255.255.255",
            "::",
            "::/127",
            "fe80::/9",
            "96.0.0.0/3",
            "126.0.0.0/7",
            "169.254.0.0/15",
            "2001::/32",
            "2606:4700::/32",
        ] {
            assert!(
                validate(vec![row(bad, &[5432])], &[], &[]).is_err(),
                "{bad} va rifiutata"
            );
        }
    }

    #[test]
    fn subject_shape() {
        let entries = validate(
            vec![
                ScriptDbNetworkRow {
                    network: "127.0.0.1/32".to_string(),
                    ports: vec![3306],
                    tenants: Some(vec!["acme".to_string(), "beta".to_string()]),
                },
                row("10.20.0.0/24", &[5432, 1433]),
            ],
            &["acme".to_string(), "beta".to_string()],
            &[],
        )
        .unwrap();
        assert_eq!(
            subject(&entries),
            "127.0.0.1/32 3306 [acme, beta]; 10.20.0.0/24 5432,1433 [tutti]"
        );
        assert_eq!(subject(&[]), "nessuna");
    }

    #[test]
    fn own_mongo_rejected_with_its_text() {
        let own = [(IpAddr::V4(Ipv4Addr::LOCALHOST), 27017)];
        let Err(ServiceError::Invalid { field, message }) =
            validate(vec![row("127.0.0.0/8", &[27017])], &[], &own)
        else {
            panic!("atteso un rifiuto");
        };
        assert_eq!(field, FIELD);
        assert!(message.contains(OWN_MONGO_TEXT), "{message}");
        assert!(validate(vec![row("127.0.0.0/8", &[27018])], &[], &own).is_ok());
    }
}
