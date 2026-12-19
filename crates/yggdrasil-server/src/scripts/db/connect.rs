//! Connessione controllata verso i database degli script (§11.1, §11.2,
//! §11.4, §12.3 della spec dei database): è la barriera vera del pezzo.
//!
//! - [`resolve_checked`] risolve il nome **una volta** (un IP letterale
//!   com'è, un host numerico in forma corta mai), controlla **tutti** gli
//!   indirizzi con [`db_admission`] e restituisce un [`CheckedTarget`] che
//!   solo questo modulo sa costruire: nessun driver riceve un nome da
//!   risolvere di nuovo.
//! - [`db_admission`] sta accanto ad `admission` dei webhook senza
//!   cambiarla: pubblico sempre (con TLS verificato), interno in una rete
//!   aperta ai webhook o in una voce della lista dei database con la porta,
//!   loopback e link-local solo nella lista dei database, gli altri
//!   indirizzi vietati mai, il MongoDB del centralino **mai**. Finché
//!   l'insieme del MongoDB del centralino non è stato risolto si chiude per
//!   difetto: nessun indirizzo non pubblico, comprese le reti dei webhook.
//! - Il MongoDB del centralino sul loopback, su `0.0.0.0` o su un indirizzo
//!   di questo host chiude la sua porta su **ogni** indirizzo dell'host:
//!   tutto `127.0.0.0/8`, `::1` e gli IP delle interfacce (un `mongod` in
//!   ascolto su `0.0.0.0` risponde da ognuno).
//! - [`tls_plan`] decide il TLS dalla stringa e dalle ammissioni: verso un
//!   pubblico solo la verifica completa, altrimenti `insecure` prima di
//!   mandare un byte.
//! - [`open_stream`] apre il TCP solo verso gli indirizzi controllati, con
//!   3 s di tempo dentro il tempo dell'operazione, e lo avvolge in un
//!   [`CountedStream`] che chiude il flusso oltre 4 MiB ricevuti per
//!   operazione.
//!
//! Nel log solo esiti e codici: mai host, utente, opzioni né stringa.

use std::fmt;
use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::task::{Context, Poll};
use std::time::{Duration, Instant};

use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::TcpStream;
use yggdrasil_heimdall::limits::{DB_CONNECT_TIMEOUT_S, MAX_DB_WIRE_BYTES};

use super::ScriptDbNetwork;
use super::own_mongo::{self, normalize_ip};
use super::uri::{TlsWant, numeric_host};
use crate::scripts::ScriptsShared;
use crate::webhooks::WebhooksShared;
use crate::webhooks::net::{
    AddressClass, DestinationPolicy, OpenNetwork, classify, in_open_network,
};

/// Codici di `DbError` (Valori del piano, §20.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DbCode {
    NotGranted,
    InvalidRequest,
    Limit,
    Timeout,
    Blocked,
    Insecure,
    Tls,
    Network,
    Auth,
    ReadOnly,
    Database,
    UnsupportedType,
    TooLarge,
    SecretUnavailable,
    InvalidSecret,
    Audit,
}

impl DbCode {
    /// Il codice nel protocollo, nel registro e nello script.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::NotGranted => "not_granted",
            Self::InvalidRequest => "invalid_request",
            Self::Limit => "limit",
            Self::Timeout => "timeout",
            Self::Blocked => "blocked",
            Self::Insecure => "insecure",
            Self::Tls => "tls",
            Self::Network => "network",
            Self::Auth => "auth",
            Self::ReadOnly => "read_only",
            Self::Database => "database",
            Self::UnsupportedType => "unsupported_type",
            Self::TooLarge => "too_large",
            Self::SecretUnavailable => "secret_unavailable",
            Self::InvalidSecret => "invalid_secret",
            Self::Audit => "audit",
        }
    }
}

impl fmt::Display for DbCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Esito dell'ammissione di un indirizzo e di una porta (§11.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DbAdmission {
    /// Pubblico: solo TLS con verifica di certificato e nome.
    Public,
    /// Interno, loopback o link-local ammesso: vale il TLS della stringa,
    /// anche in chiaro.
    Plain,
    /// Non ammesso.
    Denied,
    /// Il MongoDB del centralino: mai, qualunque ammissione.
    OwnMongo,
}

/// Il MongoDB del centralino come lo vede l'ammissione: le coppie risolte
/// (in forma normale), se l'insieme è mai stato risolto e gli indirizzi
/// delle interfacce di questo host (`None` se non si sono potuti leggere).
#[derive(Debug, Clone, Copy)]
pub struct OwnMongoSet<'a> {
    pub pairs: &'a [(IpAddr, u16)],
    pub resolved: bool,
    pub host_addrs: Option<&'a [IpAddr]>,
}

/// Loopback (`127.0.0.0/8`, `::1`) o indirizzo nullo (`0.0.0.0/8`, `::`),
/// in forma normale: per una connessione sono sempre questo host.
fn this_host_by_class(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => v4.is_loopback() || v4.octets()[0] == 0,
        IpAddr::V6(v6) => v6 == Ipv6Addr::LOCALHOST || v6 == Ipv6Addr::UNSPECIFIED,
    }
}

/// Un indirizzo di questo host: loopback, nullo o di un'interfaccia. Con
/// gli indirizzi delle interfacce sconosciuti (`None`) ogni indirizzo può
/// esserlo.
fn this_host(ip: IpAddr, host_addrs: Option<&[IpAddr]>) -> bool {
    this_host_by_class(ip)
        || host_addrs.is_none_or(|list| list.iter().any(|addr| normalize_ip(*addr) == ip))
}

/// La coppia è del MongoDB del centralino: la stessa coppia, oppure la sua
/// porta su un indirizzo qualunque di questo host quando il MongoDB del
/// centralino è su questo host (loopback, `0.0.0.0` o un IP di
/// un'interfaccia). Gli indirizzi sono già in forma normale.
fn own_mongo_hit(ip: IpAddr, port: u16, own: &OwnMongoSet<'_>) -> bool {
    own.pairs.iter().any(|&(own_ip, own_port)| {
        own_port == port
            && (own_ip == ip
                || (this_host(own_ip, own.host_addrs) && this_host(ip, own.host_addrs)))
    })
}

/// Loopback o link-local, in forma normale: i soli `Forbidden` che la
/// lista dei database può aprire.
fn loopback_or_link_local(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => v4.is_loopback() || v4.is_link_local(),
        IpAddr::V6(v6) => v6 == Ipv6Addr::LOCALHOST || (v6.segments()[0] & 0xffc0) == 0xfe80,
    }
}

/// La coppia sta in una voce della lista dei database per il tenant.
fn in_db_networks(
    ip: IpAddr,
    raw: IpAddr,
    port: u16,
    tenant: &str,
    db_networks: &[ScriptDbNetwork],
) -> bool {
    db_networks.iter().any(|entry| {
        entry
            .tenants
            .as_ref()
            .is_none_or(|list| list.iter().any(|t| t == tenant))
            && entry.ports.contains(&port)
            && (entry.network.contains(ip) || entry.network.contains(raw))
    })
}

/// Il loopback della politica dei test (`allow_loopback`, solo con la
/// feature `test-fixtures`): ammesso in chiaro come nei webhook. Non apre
/// mai il MongoDB del centralino né un insieme non risolto: il controllo
/// viene prima.
fn test_loopback(ip: IpAddr, policy: &DestinationPolicy) -> bool {
    #[cfg(any(test, feature = "test-fixtures"))]
    {
        policy.allow_loopback
            && match ip {
                IpAddr::V4(v4) => v4.is_loopback(),
                IpAddr::V6(v6) => v6 == Ipv6Addr::LOCALHOST,
            }
    }
    #[cfg(not(any(test, feature = "test-fixtures")))]
    {
        let _ = (ip, policy);
        false
    }
}

/// Ammissione di un indirizzo e di una porta per un database del tenant
/// (§11.2). L'indirizzo si porta in forma normale (un IPv6 che contiene un
/// IPv4 diventa l'IPv4) prima di ogni confronto.
///
/// 1. MongoDB del centralino mai risolto: ogni indirizzo non pubblico è
///    `Denied`, anche in una rete aperta ai webhook (chiuso per difetto).
/// 2. Coppia del MongoDB del centralino (anche la sua porta su un altro
///    indirizzo di questo host, se è su questo host): `OwnMongo`, qualunque
///    ammissione.
/// 3. `Public`: sempre. `Internal`: in una rete aperta ai webhook per il
///    tenant o in una voce della lista dei database con la porta.
///    Loopback e link-local: solo nella lista dei database con la porta.
///    Ogni altro vietato: mai.
pub fn db_admission(
    ip: IpAddr,
    port: u16,
    tenant: &str,
    open: &[OpenNetwork],
    db_networks: &[ScriptDbNetwork],
    own_mongo: &OwnMongoSet<'_>,
    policy: &DestinationPolicy,
) -> DbAdmission {
    let raw = ip;
    let ip = normalize_ip(ip);
    let class = classify(ip);
    if !own_mongo.resolved && class != AddressClass::Public {
        return DbAdmission::Denied;
    }
    if own_mongo_hit(ip, port, own_mongo) {
        return DbAdmission::OwnMongo;
    }
    if test_loopback(ip, policy) {
        return DbAdmission::Plain;
    }
    match class {
        AddressClass::Public => DbAdmission::Public,
        AddressClass::Internal
            if in_open_network(ip, tenant, open)
                || in_db_networks(ip, raw, port, tenant, db_networks) =>
        {
            DbAdmission::Plain
        }
        AddressClass::Forbidden
            if loopback_or_link_local(ip) && in_db_networks(ip, raw, port, tenant, db_networks) =>
        {
            DbAdmission::Plain
        }
        AddressClass::Internal | AddressClass::Forbidden => DbAdmission::Denied,
    }
}

/// TLS effettivo di una connessione (§12.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TlsPlan {
    /// TLS con verifica di certificato e nome.
    Verify,
    /// TLS se il server lo offre, senza verifica (come i driver).
    Prefer,
    /// TLS obbligatorio senza verifica del certificato.
    NoVerify,
    /// In chiaro.
    Disable,
}

/// Decide il TLS dalla stringa e dalle ammissioni degli indirizzi
/// controllati. Un indirizzo pubblico vuole la verifica completa: ogni
/// richiesta minore → `insecure`, prima di mandare un byte. Verso indirizzi
/// interni o locali ammessi vale la stringa; `verify-ca` diventa la verifica
/// completa (più stretta di quanto chiesto, mai più larga: nessun driver ha
/// la verifica della sola catena per tutti e quattro i motori). Un elenco
/// vuoto o un indirizzo non ammesso → `blocked`.
pub fn tls_plan(want: TlsWant, admissions: &[DbAdmission]) -> Result<TlsPlan, DbCode> {
    if admissions.is_empty()
        || admissions
            .iter()
            .any(|a| matches!(a, DbAdmission::Denied | DbAdmission::OwnMongo))
    {
        return Err(DbCode::Blocked);
    }
    if admissions.contains(&DbAdmission::Public) {
        return match want {
            TlsWant::VerifyFull => Ok(TlsPlan::Verify),
            _ => Err(DbCode::Insecure),
        };
    }
    Ok(match want {
        TlsWant::VerifyFull | TlsWant::VerifyCa => TlsPlan::Verify,
        TlsWant::Require => TlsPlan::NoVerify,
        TlsWant::Prefer => TlsPlan::Prefer,
        TlsWant::Disable => TlsPlan::Disable,
    })
}

/// Tutto quello che serve a controllare una connessione di un tenant,
/// letto una volta per operazione dallo stato condiviso.
#[derive(Clone)]
pub struct ConnectCtx {
    pub tenant: String,
    /// Reti aperte ai webhook (valgono anche per i database, Ruling 5).
    pub open: Arc<Vec<OpenNetwork>>,
    /// Lista della piattaforma per i database degli script (§14).
    pub db_networks: Arc<Vec<ScriptDbNetwork>>,
    /// Coppie del MongoDB del centralino, in forma normale (§11.5).
    pub own_mongo: Arc<Vec<(IpAddr, u16)>>,
    /// `own_mongo` è stato risolto almeno una volta.
    pub own_mongo_resolved: bool,
    /// Indirizzi delle interfacce di questo host; `None` se non si sono
    /// potuti leggere (allora la porta del MongoDB del centralino è chiusa
    /// su ogni indirizzo).
    pub host_addrs: Option<Arc<Vec<IpAddr>>>,
    pub policy: DestinationPolicy,
}

impl fmt::Debug for ConnectCtx {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ConnectCtx")
            .field("tenant", &self.tenant)
            .field("open", &self.open.len())
            .field("db_networks", &self.db_networks.len())
            .field("own_mongo", &self.own_mongo.len())
            .field("own_mongo_resolved", &self.own_mongo_resolved)
            .field(
                "host_addrs",
                &self.host_addrs.as_ref().map(|list| list.len()),
            )
            .finish_non_exhaustive()
    }
}

impl ConnectCtx {
    /// Il contesto del momento per `tenant`: reti dei webhook, lista dei
    /// database, MongoDB del centralino, indirizzi dell'host e politica dei
    /// test.
    pub fn current(tenant: &str, webhooks: &WebhooksShared, scripts: &ScriptsShared) -> Self {
        Self {
            tenant: tenant.to_string(),
            open: webhooks.networks(),
            db_networks: scripts
                .db_networks
                .read()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .clone(),
            own_mongo: own_mongo::current(scripts),
            own_mongo_resolved: own_mongo::resolved(scripts),
            host_addrs: host_addresses().map(Arc::new),
            policy: webhooks.policy(),
        }
    }

    fn own_mongo_set(&self) -> OwnMongoSet<'_> {
        OwnMongoSet {
            pairs: &self.own_mongo,
            resolved: self.own_mongo_resolved,
            host_addrs: self.host_addrs.as_deref().map(Vec::as_slice),
        }
    }

    /// [`db_admission`] con questo contesto.
    pub fn admission(&self, ip: IpAddr, port: u16) -> DbAdmission {
        db_admission(
            ip,
            port,
            &self.tenant,
            &self.open,
            &self.db_networks,
            &self.own_mongo_set(),
            &self.policy,
        )
    }
}

/// Indirizzi IPv4 locali da `/proc/net/fib_trie`: ogni indirizzo seguito da
/// una riga `/32 host LOCAL`.
fn parse_fib_trie(text: &str) -> Vec<IpAddr> {
    let mut found = Vec::new();
    let mut last: Option<Ipv4Addr> = None;
    for line in text.lines() {
        let line = line.trim();
        if let Some(address) = line.strip_prefix("|-- ") {
            last = address.trim().parse().ok();
        } else if line.starts_with("/32 host LOCAL")
            && let Some(v4) = last
            && !found.contains(&IpAddr::V4(v4))
        {
            found.push(IpAddr::V4(v4));
        }
    }
    found
}

/// Indirizzi IPv6 da `/proc/net/if_inet6`: 32 cifre esadecimali in testa a
/// ogni riga.
fn parse_if_inet6(text: &str) -> Vec<IpAddr> {
    let mut found = Vec::new();
    for line in text.lines() {
        let Some(hex) = line.split_whitespace().next() else {
            continue;
        };
        if let Ok(bits) = u128::from_str_radix(hex, 16)
            && hex.len() == 32
        {
            let ip = IpAddr::V6(Ipv6Addr::from(bits));
            if !found.contains(&ip) {
                found.push(ip);
            }
        }
    }
    found
}

/// Indirizzi delle interfacce di questo host (nel suo spazio di rete), da
/// `/proc`. `None` se nessuna delle due tabelle si legge: chi decide chiude
/// allora la porta del MongoDB del centralino su ogni indirizzo. Senza IPv6
/// nel kernel `if_inet6` manca: valgono i soli IPv4.
pub fn host_addresses() -> Option<Vec<IpAddr>> {
    let v4 = std::fs::read_to_string("/proc/net/fib_trie").ok();
    let v6 = std::fs::read_to_string("/proc/net/if_inet6").ok();
    if v4.is_none() && v6.is_none() {
        tracing::debug!("indirizzi dell'host non letti");
        return None;
    }
    let mut found = v4.as_deref().map(parse_fib_trie).unwrap_or_default();
    found.extend(v6.as_deref().map(parse_if_inet6).unwrap_or_default());
    Some(found)
}

/// Una destinazione controllata: il nome per TLS (SNI e verifica) e gli
/// indirizzi ammessi, tutti, con la loro ammissione. Si costruisce solo con
/// [`resolve_checked`].
#[derive(Clone)]
pub struct CheckedTarget {
    host: String,
    port: u16,
    addrs: Vec<SocketAddr>,
    admissions: Vec<DbAdmission>,
}

impl CheckedTarget {
    /// L'host della stringa (nome o IP, senza parentesi quadre): il nome per
    /// TLS, mai da risolvere di nuovo.
    pub fn host(&self) -> &str {
        &self.host
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    /// Gli indirizzi controllati, nell'ordine del risolutore.
    pub fn addrs(&self) -> &[SocketAddr] {
        &self.addrs
    }

    /// L'ammissione di ogni indirizzo (solo `Public` e `Plain`).
    pub fn admissions(&self) -> &[DbAdmission] {
        &self.admissions
    }

    /// [`tls_plan`] per questa destinazione.
    pub fn tls_plan(&self, want: TlsWant) -> Result<TlsPlan, DbCode> {
        tls_plan(want, &self.admissions)
    }
}

impl fmt::Debug for CheckedTarget {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CheckedTarget")
            .field("addrs", &self.addrs.len())
            .field("admissions", &self.admissions)
            .finish_non_exhaustive()
    }
}

/// Gli indirizzi di `host`: un IP letterale (anche fra parentesi quadre)
/// com'è; un nome dal risolutore della politica dei test se c'è, altrimenti
/// dal sistema, una volta. Un host numerico in forma corta (`127.1`,
/// `0x7f.0.0.1`, …) non va mai al risolutore.
async fn lookup(host: &str, port: u16, ctx: &ConnectCtx) -> Result<Vec<IpAddr>, DbCode> {
    if let Ok(ip) = host.parse::<IpAddr>() {
        return Ok(vec![ip]);
    }
    if numeric_host(host) {
        return Err(DbCode::Blocked);
    }
    #[cfg(any(test, feature = "test-fixtures"))]
    if let Some(lookup) = &ctx.policy.lookup
        && let Some(found) = lookup(host)
    {
        return Ok(found);
    }
    #[cfg(not(any(test, feature = "test-fixtures")))]
    let _ = ctx;
    match tokio::net::lookup_host((host, port)).await {
        Ok(found) => Ok(found.map(|addr| addr.ip()).collect()),
        Err(_) => Ok(Vec::new()),
    }
}

/// Risolve `host` una volta e controlla **tutti** gli indirizzi (§11.1):
/// nome non risolto → `network`; un solo indirizzo non ammesso o del
/// MongoDB del centralino → `blocked` (nessun filtro silenzioso: una
/// risposta mista è sospetta).
pub async fn resolve_checked(
    host: &str,
    port: u16,
    ctx: &ConnectCtx,
) -> Result<CheckedTarget, DbCode> {
    let bare = host
        .strip_prefix('[')
        .and_then(|inner| inner.strip_suffix(']'))
        .unwrap_or(host);
    let mut ips: Vec<IpAddr> = Vec::new();
    for ip in lookup(bare, port, ctx).await? {
        if !ips.contains(&ip) {
            ips.push(ip);
        }
    }
    if ips.is_empty() {
        tracing::debug!("database: nome non risolto");
        return Err(DbCode::Network);
    }
    let mut admissions = Vec::with_capacity(ips.len());
    for ip in &ips {
        match ctx.admission(*ip, port) {
            DbAdmission::OwnMongo => {
                tracing::warn!(
                    tenant = %ctx.tenant,
                    "connessione di uno script verso il MongoDB del centralino rifiutata"
                );
                return Err(DbCode::Blocked);
            }
            DbAdmission::Denied => {
                tracing::debug!(tenant = %ctx.tenant, "database: indirizzo non ammesso");
                return Err(DbCode::Blocked);
            }
            admission => admissions.push(admission),
        }
    }
    Ok(CheckedTarget {
        host: bare.to_string(),
        port,
        addrs: ips
            .into_iter()
            .map(|ip| SocketAddr::new(ip, port))
            .collect(),
        admissions,
    })
}

/// Apre il TCP verso gli indirizzi controllati, nell'ordine, entro
/// `min(3 s, deadline)` in tutto (§19). Tempo finito → `timeout`; ogni
/// indirizzo rifiutato o irraggiungibile → `network`. Il flusso è avvolto
/// nel contatore dei byte ricevuti (4 MiB per operazione).
pub async fn open_stream(
    target: &CheckedTarget,
    deadline: Instant,
) -> Result<CountedStream<TcpStream>, DbCode> {
    let until = deadline.min(Instant::now() + Duration::from_secs(DB_CONNECT_TIMEOUT_S));
    let mut outcome = DbCode::Network;
    for addr in &target.addrs {
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(DbCode::Timeout);
        }
        match tokio::time::timeout(left, TcpStream::connect(addr)).await {
            Ok(Ok(stream)) => {
                let _ = stream.set_nodelay(true);
                let limit = u64::try_from(MAX_DB_WIRE_BYTES).unwrap_or(u64::MAX);
                return Ok(CountedStream::new(stream, WireBudget::new(limit)));
            }
            Ok(Err(_)) => {
                tracing::debug!("database: connessione non riuscita");
                outcome = DbCode::Network;
            }
            Err(_) => return Err(DbCode::Timeout),
        }
    }
    if target.addrs.is_empty() {
        return Err(DbCode::Blocked);
    }
    Err(outcome)
}

#[derive(Debug)]
struct BudgetState {
    limit: u64,
    used: AtomicU64,
    exceeded: AtomicBool,
}

/// Byte ricevuti dal database in un'operazione, al più `limit` (§11.4). Si
/// condivide fra il flusso e chi lo usa: il mediatore lo riazzera
/// all'inizio di ogni operazione. Oltre il limite il flusso resta chiuso
/// per sempre.
#[derive(Debug, Clone)]
pub struct WireBudget {
    state: Arc<BudgetState>,
}

impl WireBudget {
    pub fn new(limit: u64) -> Self {
        Self {
            state: Arc::new(BudgetState {
                limit,
                used: AtomicU64::new(0),
                exceeded: AtomicBool::new(false),
            }),
        }
    }

    /// Operazione nuova: il conto riparte da zero. Un flusso già chiuso
    /// resta chiuso.
    pub fn reset(&self) {
        self.state.used.store(0, Ordering::Relaxed);
    }

    /// Il limite è stato superato: la connessione è chiusa (`network`).
    pub fn exceeded(&self) -> bool {
        self.state.exceeded.load(Ordering::Relaxed)
    }

    /// Byte contati nell'operazione corrente.
    pub fn used(&self) -> u64 {
        self.state.used.load(Ordering::Relaxed)
    }

    /// Conta `n` byte; `false` se il conto supera il limite.
    fn take(&self, n: u64) -> bool {
        let before = self.state.used.fetch_add(n, Ordering::Relaxed);
        if before.saturating_add(n) > self.state.limit {
            self.state.exceeded.store(true, Ordering::Relaxed);
            return false;
        }
        true
    }
}

fn closed() -> io::Error {
    io::Error::other("limite di byte ricevuti dal database superato")
}

/// Flusso che conta i byte ricevuti con un [`WireBudget`]: oltre il limite
/// la lettura che lo supera non consegna nulla e ogni lettura o scrittura
/// seguente fallisce.
pub struct CountedStream<S> {
    inner: S,
    budget: WireBudget,
}

impl<S> CountedStream<S> {
    pub fn new(inner: S, budget: WireBudget) -> Self {
        Self { inner, budget }
    }

    /// Il conto del flusso, da riazzerare a ogni operazione.
    pub fn budget(&self) -> WireBudget {
        self.budget.clone()
    }

    pub fn get_ref(&self) -> &S {
        &self.inner
    }
}

impl<S> fmt::Debug for CountedStream<S> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CountedStream")
            .field("budget", &self.budget)
            .finish_non_exhaustive()
    }
}

impl<S: AsyncRead + Unpin> AsyncRead for CountedStream<S> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        if self.budget.exceeded() {
            return Poll::Ready(Err(closed()));
        }
        let before = buf.filled().len();
        match Pin::new(&mut self.inner).poll_read(cx, buf) {
            Poll::Ready(Ok(())) => {
                let n = buf.filled().len().saturating_sub(before);
                if self.budget.take(u64::try_from(n).unwrap_or(u64::MAX)) {
                    Poll::Ready(Ok(()))
                } else {
                    buf.set_filled(before);
                    Poll::Ready(Err(closed()))
                }
            }
            other => other,
        }
    }
}

impl<S: AsyncWrite + Unpin> AsyncWrite for CountedStream<S> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        if self.budget.exceeded() {
            return Poll::Ready(Err(closed()));
        }
        Pin::new(&mut self.inner).poll_write(cx, buf)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        if self.budget.exceeded() {
            return Poll::Ready(Err(closed()));
        }
        Pin::new(&mut self.inner).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_shutdown(cx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use yggdrasil_telephony::security::Cidr;

    fn ip(text: &str) -> IpAddr {
        text.parse().unwrap_or_else(|_| panic!("{text}"))
    }

    fn open(network: &str, tenants: Option<&[&str]>) -> OpenNetwork {
        OpenNetwork {
            network: Cidr::parse(network).unwrap_or_else(|_| panic!("{network}")),
            tenants: tenants.map(|list| list.iter().map(|t| t.to_string()).collect()),
        }
    }

    fn db_net(network: &str, ports: &[u16], tenants: Option<&[&str]>) -> ScriptDbNetwork {
        ScriptDbNetwork {
            network: Cidr::parse(network).unwrap_or_else(|_| panic!("{network}")),
            ports: ports.to_vec(),
            tenants: tenants.map(|list| list.iter().map(|t| t.to_string()).collect()),
        }
    }

    const HOST: &[&str] = &["127.0.0.1", "192.168.1.10", "fd00::10"];

    fn host_addrs() -> Vec<IpAddr> {
        HOST.iter().map(|a| ip(a)).collect()
    }

    /// Ammissione con il MongoDB del centralino su un altro host.
    fn admit(
        addr: &str,
        port: u16,
        tenant: &str,
        nets: &[OpenNetwork],
        list: &[ScriptDbNetwork],
    ) -> DbAdmission {
        let pairs = [(ip("10.200.0.1"), 27017)];
        let addrs = host_addrs();
        let own = OwnMongoSet {
            pairs: &pairs,
            resolved: true,
            host_addrs: Some(&addrs),
        };
        db_admission(
            ip(addr),
            port,
            tenant,
            nets,
            list,
            &own,
            &DestinationPolicy::default(),
        )
    }

    #[test]
    fn db_admission_table() {
        use DbAdmission::{Denied, Plain, Public};
        let none: &[OpenNetwork] = &[];
        let empty: &[ScriptDbNetwork] = &[];

        // Pubblico: sempre, anche senza reti né lista.
        for addr in ["93.184.216.34", "2606:4700::1111", "::ffff:93.184.216.34"] {
            assert_eq!(admit(addr, 5432, "acme", none, empty), Public, "{addr}");
        }

        // Interno: rete aperta ai webhook per il tenant o per tutti.
        let nets = [
            open("10.0.0.0/8", None),
            open("172.16.0.0/12", Some(&["acme"])),
        ];
        assert_eq!(admit("10.0.0.5", 5432, "acme", none, empty), Denied);
        assert_eq!(admit("10.0.0.5", 5432, "acme", &nets, empty), Plain);
        assert_eq!(admit("::ffff:10.0.0.5", 5432, "acme", &nets, empty), Plain);
        assert_eq!(admit("172.16.0.5", 3306, "acme", &nets, empty), Plain);
        assert_eq!(admit("172.16.0.5", 3306, "beta", &nets, empty), Denied);
        assert_eq!(admit("192.168.5.5", 3306, "acme", &nets, empty), Denied);

        // Interno: voce della lista dei database con la porta e il tenant.
        let list = [
            db_net("192.168.5.0/24", &[3306, 5432], Some(&["acme"])),
            db_net("fd00::/8", &[1433], None),
        ];
        assert_eq!(admit("192.168.5.5", 3306, "acme", none, &list), Plain);
        assert_eq!(admit("192.168.5.5", 5432, "acme", none, &list), Plain);
        assert_eq!(admit("192.168.5.5", 1433, "acme", none, &list), Denied);
        assert_eq!(admit("192.168.5.5", 3306, "beta", none, &list), Denied);
        assert_eq!(admit("fd00::5", 1433, "beta", none, &list), Plain);
        assert_eq!(admit("fd00::5", 1434, "beta", none, &list), Denied);

        // Loopback e link-local: solo nella lista dei database, mai da una
        // rete aperta ai webhook.
        let wide = [
            open("127.0.0.0/8", None),
            open("169.254.0.0/16", None),
            open("::1/128", None),
            open("fe80::/10", None),
        ];
        for addr in [
            "127.0.0.5",
            "::1",
            "::ffff:127.0.0.5",
            "169.254.1.1",
            "fe80::1",
        ] {
            assert_eq!(admit(addr, 5432, "acme", &wide, empty), Denied, "{addr}");
        }
        let list = [
            db_net("127.0.0.0/8", &[5432], None),
            db_net("::1/128", &[5432], None),
            db_net("169.254.0.0/16", &[5432], Some(&["acme"])),
            db_net("fe80::/10", &[5432], None),
        ];
        for addr in [
            "127.0.0.5",
            "::1",
            "::ffff:127.0.0.5",
            "169.254.1.1",
            "fe80::1",
        ] {
            assert_eq!(admit(addr, 5432, "acme", none, &list), Plain, "{addr}");
            assert_eq!(admit(addr, 5433, "acme", none, &list), Denied, "{addr}");
        }
        assert_eq!(admit("169.254.1.1", 5432, "beta", none, &list), Denied);

        // Ogni altro vietato: mai, nemmeno con voci che lo comprendono.
        let all = [
            db_net("0.0.0.0/0", &[5432], None),
            db_net("::/0", &[5432], None),
        ];
        let everything = [open("0.0.0.0/0", None), open("::/0", None)];
        for addr in [
            "0.0.0.0",
            "0.1.2.3",
            "::",
            "224.0.0.1",
            "255.255.255.255",
            "ff02::1",
            "2001::1",
            "64:ff9b:1::1",
        ] {
            assert_eq!(
                admit(addr, 5432, "acme", &everything, &all),
                Denied,
                "{addr}"
            );
        }

        // La politica dei test apre il loopback, non il link-local.
        let pairs = [(ip("10.200.0.1"), 27017)];
        let addrs = host_addrs();
        let own = OwnMongoSet {
            pairs: &pairs,
            resolved: true,
            host_addrs: Some(&addrs),
        };
        let policy = DestinationPolicy {
            allow_loopback: true,
            ..DestinationPolicy::default()
        };
        let check = |addr: &str| db_admission(ip(addr), 5432, "acme", none, empty, &own, &policy);
        assert_eq!(check("127.0.0.1"), Plain);
        assert_eq!(check("::1"), Plain);
        assert_eq!(check("169.254.1.1"), Denied);
    }

    #[test]
    fn own_mongo_blocked_even_when_admitted() {
        use DbAdmission::{Denied, OwnMongo, Plain, Public};
        let addrs = host_addrs();
        let policy = DestinationPolicy::default();
        let nets = [open("10.0.0.0/8", None), open("192.168.0.0/16", None)];
        let list = [
            db_net("10.0.0.0/8", &[27017, 5432], None),
            db_net("127.0.0.0/8", &[27017, 5432], None),
            db_net("::1/128", &[27017], None),
        ];
        let check = |own: &OwnMongoSet<'_>, addr: &str, port: u16| {
            db_admission(ip(addr), port, "acme", &nets, &list, own, &policy)
        };

        // Coppia del MongoDB del centralino dentro una rete dei webhook e
        // una voce della lista: mai. Le altre porte restano ammesse.
        let pairs = [(ip("10.0.0.5"), 27017)];
        let own = OwnMongoSet {
            pairs: &pairs,
            resolved: true,
            host_addrs: Some(&addrs),
        };
        assert_eq!(check(&own, "10.0.0.5", 27017), OwnMongo);
        assert_eq!(check(&own, "::ffff:10.0.0.5", 27017), OwnMongo);
        assert_eq!(check(&own, "64:ff9b::a00:5", 27017), OwnMongo);
        assert_eq!(check(&own, "10.0.0.5", 5432), Plain);
        assert_eq!(check(&own, "10.0.0.6", 27017), Plain);
        // Su un altro host: il loopback di questo host resta della lista.
        assert_eq!(check(&own, "127.0.0.1", 27017), Plain);

        // Mai risolto: nessun indirizzo non pubblico, nemmeno nelle reti dei
        // webhook; i pubblici sì.
        let unknown = OwnMongoSet {
            pairs: &[],
            resolved: false,
            host_addrs: Some(&addrs),
        };
        assert_eq!(check(&unknown, "10.0.0.6", 5432), Denied);
        assert_eq!(check(&unknown, "192.168.3.3", 5432), Denied);
        assert_eq!(check(&unknown, "127.0.0.1", 5432), Denied);
        assert_eq!(check(&unknown, "93.184.216.34", 5432), Public);
        let test_loopback = DestinationPolicy {
            allow_loopback: true,
            ..DestinationPolicy::default()
        };
        assert_eq!(
            db_admission(
                ip("127.0.0.1"),
                5432,
                "acme",
                &nets,
                &list,
                &unknown,
                &test_loopback
            ),
            Denied
        );

        // Sul loopback: la porta è chiusa su tutto `127.0.0.0/8`, `::1` e gli
        // IP delle interfacce di questo host, anche con la politica dei test.
        for own_ip in [
            "127.0.0.1",
            "::1",
            "0.0.0.0",
            "192.168.1.10",
            "::ffff:127.0.0.1",
        ] {
            let pairs = [(normalize_ip(ip(own_ip)), 27017)];
            let own = OwnMongoSet {
                pairs: &pairs,
                resolved: true,
                host_addrs: Some(&addrs),
            };
            for addr in [
                "127.0.0.1",
                "127.0.0.2",
                "127.255.0.9",
                "::1",
                "192.168.1.10",
                "fd00::10",
            ] {
                assert_eq!(check(&own, addr, 27017), OwnMongo, "{own_ip} {addr}");
            }
            assert_eq!(
                db_admission(
                    ip("127.0.0.2"),
                    27017,
                    "acme",
                    &nets,
                    &list,
                    &own,
                    &test_loopback
                ),
                OwnMongo
            );
            // Un altro host della rete, o un'altra porta, no.
            assert_eq!(check(&own, "192.168.1.11", 27017), Plain, "{own_ip}");
            assert_eq!(check(&own, "127.0.0.2", 5432), Plain, "{own_ip}");
        }

        // Indirizzi dell'host sconosciuti: la porta è chiusa ovunque.
        let pairs = [(ip("127.0.0.1"), 27017)];
        let blind = OwnMongoSet {
            pairs: &pairs,
            resolved: true,
            host_addrs: None,
        };
        assert_eq!(check(&blind, "10.0.0.9", 27017), OwnMongo);
        assert_eq!(check(&blind, "93.184.216.34", 27017), OwnMongo);
        assert_eq!(check(&blind, "10.0.0.9", 5432), Plain);
    }

    #[test]
    fn db_tls_decision_table() {
        use DbAdmission::{Denied, OwnMongo, Plain, Public};
        let public = [Public];
        let internal = [Plain];
        let mixed = [Plain, Public];
        let wants = [
            (
                TlsWant::VerifyFull,
                Ok(TlsPlan::Verify),
                Ok(TlsPlan::Verify),
            ),
            (
                TlsWant::VerifyCa,
                Err(DbCode::Insecure),
                Ok(TlsPlan::Verify),
            ),
            (
                TlsWant::Require,
                Err(DbCode::Insecure),
                Ok(TlsPlan::NoVerify),
            ),
            (TlsWant::Prefer, Err(DbCode::Insecure), Ok(TlsPlan::Prefer)),
            (
                TlsWant::Disable,
                Err(DbCode::Insecure),
                Ok(TlsPlan::Disable),
            ),
        ];
        for (want, to_public, to_internal) in wants {
            assert_eq!(tls_plan(want, &public), to_public, "{want:?} pubblico");
            assert_eq!(tls_plan(want, &mixed), to_public, "{want:?} misto");
            assert_eq!(tls_plan(want, &internal), to_internal, "{want:?} interno");
            assert_eq!(tls_plan(want, &[]), Err(DbCode::Blocked));
            assert_eq!(tls_plan(want, &[Plain, Denied]), Err(DbCode::Blocked));
            assert_eq!(tls_plan(want, &[Public, OwnMongo]), Err(DbCode::Blocked));
        }
    }

    #[tokio::test]
    async fn wire_budget_resets_per_operation() {
        let (mut server, client) = tokio::io::duplex(64 * 1024);
        let budget = WireBudget::new(3_000);
        let mut stream = CountedStream::new(client, budget.clone());
        let mut buffer = vec![0_u8; 1_000];

        // Prima operazione: 2 000 byte, dentro il limite.
        server
            .write_all(&[1_u8; 2_000])
            .await
            .unwrap_or_else(|e| panic!("{e}"));
        stream
            .read_exact(&mut buffer)
            .await
            .unwrap_or_else(|e| panic!("{e}"));
        stream
            .read_exact(&mut buffer)
            .await
            .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(budget.used(), 2_000);

        // Operazione nuova: il conto riparte, altri 2 000 byte passano.
        budget.reset();
        assert_eq!(budget.used(), 0);
        server
            .write_all(&[2_u8; 2_000])
            .await
            .unwrap_or_else(|e| panic!("{e}"));
        stream
            .read_exact(&mut buffer)
            .await
            .unwrap_or_else(|e| panic!("{e}"));
        stream
            .read_exact(&mut buffer)
            .await
            .unwrap_or_else(|e| panic!("{e}"));
        assert!(!budget.exceeded());

        // Senza riazzerare, oltre 3 000: chiuso, e resta chiuso.
        server
            .write_all(&[3_u8; 2_000])
            .await
            .unwrap_or_else(|e| panic!("{e}"));
        let mut big = vec![0_u8; 4_000];
        let mut total = 0;
        let failed = loop {
            match stream.read(&mut big).await {
                Ok(n) => total += n,
                Err(_) => break true,
            }
            if total > 2_000 {
                break false;
            }
        };
        assert!(failed);
        assert!(budget.exceeded());
        budget.reset();
        assert!(stream.read(&mut big).await.is_err());
        assert!(stream.write_all(b"x").await.is_err());
    }

    #[test]
    fn db_code_wire_names() {
        let codes = [
            (DbCode::NotGranted, "not_granted"),
            (DbCode::InvalidRequest, "invalid_request"),
            (DbCode::Limit, "limit"),
            (DbCode::Timeout, "timeout"),
            (DbCode::Blocked, "blocked"),
            (DbCode::Insecure, "insecure"),
            (DbCode::Tls, "tls"),
            (DbCode::Network, "network"),
            (DbCode::Auth, "auth"),
            (DbCode::ReadOnly, "read_only"),
            (DbCode::Database, "database"),
            (DbCode::UnsupportedType, "unsupported_type"),
            (DbCode::TooLarge, "too_large"),
            (DbCode::SecretUnavailable, "secret_unavailable"),
            (DbCode::InvalidSecret, "invalid_secret"),
            (DbCode::Audit, "audit"),
        ];
        for (code, name) in codes {
            assert_eq!(code.as_str(), name);
        }
    }

    #[test]
    fn host_addresses_from_proc() {
        let fib = "Main:\n  +-- 0.0.0.0/0 3 0 4\n     |-- 0.0.0.0\n        /0 universe UNICAST\n\
                   \x20    +-- 127.0.0.0/8 2 0 2\n           |-- 127.0.0.0\n              /8 host LOCAL\n\
                   \x20          |-- 127.0.0.1\n              /32 host LOCAL\n\
                   \x20       |-- 127.255.255.255\n           /32 link BROADCAST\n\
                   \x20          |-- 192.168.1.10\n              /32 host LOCAL\n\
                   Local:\n           |-- 192.168.1.10\n              /32 host LOCAL\n";
        assert_eq!(
            parse_fib_trie(fib),
            vec![ip("127.0.0.1"), ip("192.168.1.10")]
        );
        let inet6 = "00000000000000000000000000000001 01 80 10 80       lo\n\
                     fd000000000000000000000000000010 02 40 00 00 enp1s0\n\
                     nonsense\n";
        assert_eq!(parse_if_inet6(inet6), vec![ip("::1"), ip("fd00::10")]);
        // Su Linux le tabelle ci sono e il loopback c'è sempre.
        let found = host_addresses().unwrap_or_default();
        assert!(found.contains(&ip("127.0.0.1")), "{found:?}");
    }
}
