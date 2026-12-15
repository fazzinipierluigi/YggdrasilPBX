//! Generazione della sicurezza (Fase 2, pezzo 7): l'ACL SIP globale
//! `[ygg-firewall]` e le «Reti ammesse» degli interni. Le righe sono quelle
//! provate su Asterisk 22.11 nel Task 1
//! (`docs/progress/tasks/2026-12-01-prova-sicurezza.md`):
//!
//! - `[ygg-firewall] type = acl` rifiuta con 403, prima dell'autenticazione,
//!   REGISTER e INVITE; IPv4 e IPv6 convivono nella stessa sezione;
//! - vince l'**ultima** regola che combacia: le voci si scrivono in ordine di
//!   prefisso crescente, e a parità di prefisso il `permit` dopo il `deny`
//!   (a parità vince la rete fidata, come in [`security::verdict`]);
//! - una ACL che inizia con un `permit` fa negare tutto il resto: la sezione
//!   inizia sempre con un `deny`, perché un `permit` si scrive solo se un
//!   `deny` meno specifico lo copre;
//! - le regole di un interno vanno dentro la sezione del suo endpoint.

use super::TenantData;
use crate::error::TelephonyError;
use crate::extension::Extension;
use crate::security::{
    Access, Ban, Cidr, SecuritySettings, Verdict, Zone, active_bans, canonical_ip, load_settings,
    verdict,
};
use jiff::Timestamp;
use mongodb::bson::DateTime;
use std::collections::BTreeSet;
use std::fmt::Write;
use std::net::IpAddr;
use std::time::Duration;
use yggdrasil_db::MongoContext;

/// Nome della sezione ACL globale di `pjsip.conf`.
pub const FIREWALL_ACL: &str = "ygg-firewall";
/// Blocchi attivi al massimo nell'ACL SIP: i più recenti.
pub const MAX_ACL_BANS: usize = 2000;
/// Attesa massima per risolvere il nome di un host di trunk.
const RESOLVE_TIMEOUT: Duration = Duration::from_secs(2);

/// Che cosa serve per scrivere l'ACL.
#[derive(Debug, Clone)]
pub struct AclInput {
    pub settings: SecuritySettings,
    /// IP con un blocco attivo che vale per SIP, dal più recente
    /// ([`sip_ban_ips`]).
    pub sip_bans: Vec<IpAddr>,
    /// IP degli host dei trunk: sempre ammessi, mai bloccati.
    pub trunk_ips: Vec<IpAddr>,
}

/// Quanti blocchi sono entrati nell'ACL e quanti sono rimasti fuori per il
/// limite [`MAX_ACL_BANS`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AclStats {
    pub bans_written: usize,
    pub bans_dropped: usize,
}

/// Gli IP dei blocchi con ambito `sip` o `tutti`, nell'ordine dato, in forma
/// canonica e senza doppioni. Un IP scritto male si salta.
pub fn sip_ban_ips(bans: &[Ban]) -> Vec<IpAddr> {
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for ban in bans.iter().filter(|ban| ban.scope.covers_sip()) {
        let Ok(parsed) = ban.ip.parse::<IpAddr>() else {
            continue;
        };
        let ip = canonical_ip(parsed);
        if seen.insert(ip) {
            out.push(ip);
        }
    }
    out
}

/// Sezione `[ygg-firewall]` e conteggi. Testo vuoto se non c'è niente da
/// negare. `input.sip_bans` va dal più recente: oltre [`MAX_ACL_BANS`] gli
/// ultimi restano fuori. Un blocco su un IP fidato (rete, trunk, loopback)
/// non si scrive.
pub fn render_firewall_acl(input: &AclInput) -> (String, AclStats) {
    let settings = &input.settings;
    let implicit: Vec<Cidr> = input.trunk_ips.iter().map(|ip| Cidr::host(*ip)).collect();

    let mut denies: Vec<Cidr> = settings
        .networks
        .iter()
        .filter(|entry| entry.zone == Zone::Blocked)
        .map(|entry| entry.network)
        .collect();
    let trusted_only = settings.access.sip == Access::TrustedOnly;
    if trusted_only {
        denies.extend(fixed(["0.0.0.0/0", "::/0"]));
    }

    let mut written = 0;
    let mut dropped = 0;
    let mut seen = BTreeSet::new();
    for ip in input.sip_bans.iter().map(|ip| canonical_ip(*ip)) {
        if !seen.insert(ip) || verdict(ip, &settings.networks, &implicit, true) != Verdict::Blocked
        {
            continue;
        }
        // Già coperto da un `deny` di rete (o dal deny-all di «solo fidate»):
        // una riga in più consumerebbe solo un posto dei 2000.
        match verdict(ip, &settings.networks, &implicit, false) {
            Verdict::Blocked => continue,
            Verdict::Neutral if trusted_only => continue,
            _ => {}
        }
        if written < MAX_ACL_BANS {
            denies.push(Cidr::host(ip));
            written += 1;
        } else {
            dropped += 1;
        }
    }
    let stats = AclStats {
        bans_written: written,
        bans_dropped: dropped,
    };
    if denies.is_empty() {
        return (String::new(), stats);
    }

    // Eccezioni: fidate, host dei trunk e loopback, solo dove un `deny`
    // meno specifico (o uguale) le copre.
    let permits = settings
        .networks
        .iter()
        .filter(|entry| entry.zone == Zone::Trusted)
        .map(|entry| entry.network)
        .chain(implicit)
        .chain(fixed(["127.0.0.0/8", "::1/128"]))
        .filter(|permit| {
            denies
                .iter()
                .any(|deny| deny.prefix() <= permit.prefix() && deny.contains(permit.addr()))
        })
        .collect::<Vec<_>>();

    let mut rules: Vec<(Cidr, bool)> = denies
        .into_iter()
        .map(|cidr| (cidr, false))
        .chain(permits.into_iter().map(|cidr| (cidr, true)))
        .collect();
    rules.sort_by_key(|(cidr, permit)| (cidr.prefix(), *permit, cidr.addr()));
    rules.dedup();

    let mut text = format!("[{FIREWALL_ACL}]\ntype = acl\n");
    for (cidr, permit) in rules {
        let verb = if permit { "permit" } else { "deny" };
        let _ = writeln!(text, "{verb} = {cidr}");
    }
    text.push('\n');
    (text, stats)
}

/// Reti costanti, scritte nel codice e quindi sempre valide.
fn fixed(texts: [&str; 2]) -> Vec<Cidr> {
    texts
        .into_iter()
        .filter_map(|text| Cidr::parse(text).ok())
        .collect()
}

/// Righe `deny`/`permit` della sezione endpoint di un interno con «Reti
/// ammesse»: nega tutto, ammette le reti. Vuota senza reti. Il `deny` IPv4
/// è `0.0.0.0/0.0.0.0` (forma provata nel Task 1).
pub fn endpoint_acl_lines(networks: &[Cidr]) -> String {
    if networks.is_empty() {
        return String::new();
    }
    let mut text = "deny = 0.0.0.0/0.0.0.0\ndeny = ::/0\n".to_string();
    for network in networks {
        let _ = writeln!(text, "permit = {network}");
    }
    text
}

/// Le righe dell'ACL dell'endpoint di `extension`. Una rete scritta male
/// (la validazione l'avrebbe rifiutata) si salta con un `warn`, che dice solo
/// il tenant: il numero dell'interno è anche l'account SIP e non va nei log.
pub(super) fn extension_acl_lines(slug: &str, extension: &Extension) -> String {
    let mut networks = Vec::new();
    for text in &extension.allowed_networks {
        match Cidr::parse(text) {
            Ok(network) => networks.push(network),
            Err(_) => tracing::warn!(
                "tenant {slug}: rete ammessa '{}' di un interno non valida; ignorata",
                text.escape_debug()
            ),
        }
    }
    endpoint_acl_lines(&networks)
}

/// Host dei trunk dei tenant (già esclusi quelli non approvati o con host
/// non valido): quelli approvati per IP e quelli con registrazione.
pub(super) fn trunk_hosts(tenants: &[TenantData]) -> Vec<String> {
    let hosts: BTreeSet<&str> = tenants
        .iter()
        .flat_map(|tenant| &tenant.trunks)
        .map(|trunk| trunk.host.as_str())
        .collect();
    hosts.into_iter().map(str::to_string).collect()
}

/// Host di trunk risolti.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ResolvedHosts {
    pub ips: BTreeSet<IpAddr>,
    /// Nomi che non si sono risolti (errore o timeout): restano fuori.
    pub unresolved: Vec<String>,
}

/// Ultimo IP noto di ogni host di trunk, per quando il DNS non risponde.
#[derive(Debug, Default)]
pub struct HostCache {
    known: std::sync::Mutex<std::collections::HashMap<String, BTreeSet<IpAddr>>>,
}

impl HostCache {
    pub fn new() -> Self {
        Self::default()
    }

    /// Come [`resolve_trunk_hosts`], con `lookup` al posto del DNS (`None`:
    /// non risolto). Una risoluzione riuscita aggiorna la memoria; una
    /// fallita usa l'ultimo IP noto, con un `warn`. Senza IP noto l'host
    /// resta in `unresolved`.
    pub async fn resolve_with<F, Fut>(&self, hosts: &[String], lookup: F) -> ResolvedHosts
    where
        F: Fn(String) -> Fut,
        Fut: std::future::Future<Output = Option<Vec<IpAddr>>>,
    {
        let names: BTreeSet<&String> = hosts.iter().collect();
        let lookups = names.into_iter().map(|host| {
            let lookup = &lookup;
            async move {
                let literal = host.trim_start_matches('[').trim_end_matches(']');
                if let Ok(ip) = literal.parse::<IpAddr>() {
                    return (host, Some(vec![canonical_ip(ip)]), false);
                }
                let found = lookup(host.clone()).await.filter(|ips| !ips.is_empty());
                (host, found, true)
            }
        });
        let mut resolved = ResolvedHosts::default();
        for (host, ips, is_name) in futures::future::join_all(lookups).await {
            if let Some(ips) = ips {
                if is_name {
                    self.remember(host, &ips);
                }
                resolved.ips.extend(ips);
                continue;
            }
            match self.recall(host) {
                Some(ips) => {
                    tracing::warn!(
                        "host del trunk '{}' non risolto: uso l'ultimo IP noto",
                        host.escape_debug()
                    );
                    resolved.ips.extend(ips);
                }
                None => {
                    tracing::warn!(
                        "host del trunk '{}' non risolto: resta fuori dall'ACL SIP",
                        host.escape_debug()
                    );
                    resolved.unresolved.push(host.clone());
                }
            }
        }
        resolved
    }

    /// Come [`HostCache::resolve_with`], ma senza interrogare il DNS: un IP
    /// letterale passa com'è, un nome vale l'ultimo IP noto, senza IP noto
    /// resta in `unresolved`. Non aspetta mai la rete: lo usa la generazione,
    /// sotto il suo lucchetto.
    pub fn resolve_known(&self, hosts: &[String]) -> ResolvedHosts {
        let mut resolved = ResolvedHosts::default();
        for host in hosts.iter().collect::<BTreeSet<_>>() {
            let literal = host.trim_start_matches('[').trim_end_matches(']');
            if let Ok(ip) = literal.parse::<IpAddr>() {
                resolved.ips.insert(canonical_ip(ip));
            } else if let Some(ips) = self.recall(host) {
                resolved.ips.extend(ips);
            } else {
                resolved.unresolved.push(host.clone());
            }
        }
        resolved
    }

    fn remember(&self, host: &str, ips: &[IpAddr]) {
        if let Ok(mut known) = self.known.lock() {
            known.insert(host.to_string(), ips.iter().copied().collect());
        }
    }

    fn recall(&self, host: &str) -> Option<BTreeSet<IpAddr>> {
        self.known.lock().ok()?.get(host).cloned()
    }
}

async fn dns_lookup(host: String) -> Option<Vec<IpAddr>> {
    let found = tokio::time::timeout(RESOLVE_TIMEOUT, tokio::net::lookup_host((host.as_str(), 0)))
        .await
        .ok()?
        .ok()?;
    Some(found.map(|addr| canonical_ip(addr.ip())).collect())
}

static LAST_KNOWN: std::sync::LazyLock<HostCache> = std::sync::LazyLock::new(HostCache::new);

/// Risolve gli host: un IP letterale passa com'è; un nome si risolve con
/// un timeout di 2 s ciascuno. Se la risoluzione fallisce vale l'ultimo IP
/// noto di quel nome nel processo ([`HostCache`]); senza, l'host resta in
/// `unresolved`, con un `warn`.
pub async fn resolve_trunk_hosts(hosts: &[String]) -> ResolvedHosts {
    LAST_KNOWN.resolve_with(hosts, dns_lookup).await
}

/// Gli IP già noti degli host dei trunk (`hosts`, vedi [`trunk_hosts`]), senza
/// interrogare il DNS: sono quelli che la risoluzione periodica del servizio
/// ([`resolve_trunk_hosts`]) tiene aggiornati fuori dal lucchetto della
/// generazione.
pub fn known_trunk_hosts(hosts: &[String]) -> ResolvedHosts {
    LAST_KNOWN.resolve_known(hosts)
}

/// Legge impostazioni e blocchi attivi, prende gli IP già noti degli host dei
/// trunk (`hosts`, vedi [`trunk_hosts`]) e compone l'ingresso dell'ACL. Non
/// fa DNS: gira sotto il lucchetto della generazione.
pub async fn load_acl_input(
    mongo: &MongoContext,
    hosts: &[String],
    now: Timestamp,
) -> Result<(AclInput, ResolvedHosts), TelephonyError> {
    let control = mongo.control();
    let settings = load_settings(&control).await?;
    let bans = active_bans(&control, DateTime::from_millis(now.as_millisecond())).await?;
    let resolved = known_trunk_hosts(hosts);
    let input = AclInput {
        settings,
        sip_bans: sip_ban_ips(&bans),
        trunk_ips: resolved.ips.iter().copied().collect(),
    };
    Ok((input, resolved))
}
