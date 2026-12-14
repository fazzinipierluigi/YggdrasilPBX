//! Analisi e regole dei messaggi SIP che il browser manda al proxy (spec 12
//! §11.5): funzioni pure, senza I/O.
//!
//! L'analisi è minima e severa: riga iniziale, intestazioni (forme compatte
//! comprese, nomi senza distinzione di maiuscole), `Content-Length` uguale al
//! corpo; il corpo non si guarda. Tutto quello che un client onesto (il
//! nostro, JsSIP) non manda è una violazione: il proxy non risponde mai in SIP
//! al posto di Asterisk.

use std::collections::VecDeque;
use std::time::Duration;

use tokio::time::Instant;

use super::digest::{self, DigestFields};
use super::{INVITES_PER_MIN, MAX_HEADERS, RATE_MAX, RATE_WINDOW_S};
use crate::services::call_control::valid_target;

/// Metodi che il browser può mandare (Ruling 9 della spec 12).
const ALLOWED_METHODS: [&str; 5] = ["REGISTER", "INVITE", "ACK", "BYE", "CANCEL"];
/// Finestra degli `INVITE` iniziali.
const INVITE_WINDOW: Duration = Duration::from_secs(60);

/// Il dispositivo della connessione: l'utente SIP `{slug}-{n}.web`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceId {
    pub user: String,
}

/// Motivo di una violazione (spec 12 §11.5 e §19).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Violation {
    Method,
    Identity,
    Target,
    Auth,
    Rate,
    Malformed,
}

impl Violation {
    /// Il motivo come va nell'audit e nei log.
    pub fn reason(self) -> &'static str {
        match self {
            Violation::Method => "method",
            Violation::Identity => "identity",
            Violation::Target => "target",
            Violation::Auth => "auth",
            Violation::Rate => "rate",
            Violation::Malformed => "malformed",
        }
    }
}

/// Cosa fare di un messaggio che rispetta le regole.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Rewrite {
    /// Inoltrato com'è.
    Forward,
    /// Inoltrato dopo la firma del digest (spec 12 §12).
    Sign(DigestFields),
}

/// La richiesta di un messaggio che rispetta le regole.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RequestInfo {
    pub method: String,
    /// Request-URI, com'è scritto.
    pub uri: String,
    /// `INVITE` senza tag nel `To` e con le credenziali: conta nel tetto al
    /// minuto. Il primo `INVITE` di una chiamata, senza credenziali, è quello
    /// che Asterisk sfida e non conta: ogni chiamata ne conta uno solo.
    pub initial_invite: bool,
}

/// Esito di [`inspect`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Checked {
    pub rewrite: Rewrite,
    /// `None` per le risposte.
    pub request: Option<RequestInfo>,
}

/// Le regole del §11.5 su un messaggio del browser.
pub fn check(message: &str, own: &DeviceId) -> Result<Rewrite, Violation> {
    inspect(message, own).map(|checked| checked.rewrite)
}

/// [`check`] con la richiesta, per la frequenza e la firma.
pub fn inspect(message: &str, own: &DeviceId) -> Result<Checked, Violation> {
    let parsed = parse(message)?;
    let Start::Request { method, uri } = parsed.start else {
        return Ok(Checked {
            rewrite: Rewrite::Forward,
            request: None,
        });
    };
    let from = parsed.single("from")?.ok_or(Violation::Malformed)?;
    let to = parsed.single("to")?.ok_or(Violation::Malformed)?;
    let authorization = parsed.authorization()?;
    if !ALLOWED_METHODS.contains(&method) {
        return Err(Violation::Method);
    }
    let (from, _) = split_address(from.value).ok_or(Violation::Identity)?;
    if uri_user(from) != Some(own.user.as_str()) {
        return Err(Violation::Identity);
    }
    let (to, to_params) = split_address(to.value).ok_or(Violation::Identity)?;
    if method == "REGISTER"
        && (uri_user(to) != Some(own.user.as_str()) || !contacts_are_own(&parsed, own))
    {
        return Err(Violation::Identity);
    }
    let initial = method == "INVITE" && !has_tag(to_params);
    if initial {
        let target = uri_user(uri).ok_or(Violation::Target)?;
        if !valid_target(target) {
            return Err(Violation::Target);
        }
    }
    let rewrite = match authorization {
        None => Rewrite::Forward,
        Some(header) => {
            let mut fields = digest::parse(header.value)?;
            if fields.username != own.user || fields.uri != uri {
                return Err(Violation::Auth);
            }
            fields.header = header.canonical_auth();
            Rewrite::Sign(fields)
        }
    };
    Ok(Checked {
        rewrite,
        request: Some(RequestInfo {
            method: method.to_string(),
            uri: uri.to_string(),
            initial_invite: initial && authorization.is_some(),
        }),
    })
}

/// Ogni `Contact` del `REGISTER` ha per utente il proprio dispositivo
/// (Ruling T5-a): così Asterisk mette il dispositivo nel `To` delle chiamate
/// in entrata, e il `From` delle richieste del browser in quei dialoghi
/// resta il proprio. `*` (togliere tutte le proprie registrazioni) e nessun
/// `Contact` (sola lettura) passano.
fn contacts_are_own(parsed: &Parsed<'_>, own: &DeviceId) -> bool {
    parsed
        .headers
        .iter()
        .filter(|header| header.name == "contact")
        .all(|header| {
            header.value == "*"
                || split_list(header.value).is_some_and(|entries| {
                    entries.into_iter().all(|entry| {
                        split_address(entry)
                            .is_some_and(|(uri, _)| uri_user(uri) == Some(own.user.as_str()))
                    })
                })
        })
}

/// Le voci di un'intestazione a lista, divise dalle virgole fuori dalle
/// virgolette e da `<…>`. Una voce vuota o virgolette non chiuse: `None`.
fn split_list(value: &str) -> Option<Vec<&str>> {
    let mut entries = Vec::new();
    let (mut quoted, mut escaped, mut angle) = (false, false, false);
    let mut start = 0;
    for (at, c) in value.char_indices() {
        if quoted {
            match (escaped, c) {
                (true, _) => escaped = false,
                (false, '\\') => escaped = true,
                (false, '"') => quoted = false,
                _ => {}
            }
            continue;
        }
        match c {
            '"' => quoted = true,
            '<' => angle = true,
            '>' => angle = false,
            ',' if !angle => {
                entries.push(value[start..at].trim());
                start = at + 1;
            }
            _ => {}
        }
    }
    if quoted {
        return None;
    }
    entries.push(value[start..].trim());
    (!entries.iter().any(|entry| entry.is_empty())).then_some(entries)
}

// ---------------------------------------------------------------------------
// Frequenza
// ---------------------------------------------------------------------------

/// Frequenza delle richieste di una connessione (§11.5): al più
/// [`RATE_MAX`] ogni [`RATE_WINDOW_S`] secondi e [`INVITES_PER_MIN`]
/// `INVITE` iniziali al minuto.
#[derive(Debug, Default)]
pub struct RateLimiter {
    requests: VecDeque<Instant>,
    invites: VecDeque<Instant>,
}

impl RateLimiter {
    /// Una richiesta in più adesso: `false` oltre un tetto (la richiesta non
    /// conta).
    pub fn allow(&mut self, now: Instant, initial_invite: bool) -> bool {
        let window = Duration::from_secs(RATE_WINDOW_S);
        prune(&mut self.requests, now, window);
        prune(&mut self.invites, now, INVITE_WINDOW);
        if self.requests.len() >= RATE_MAX
            || (initial_invite && self.invites.len() >= INVITES_PER_MIN)
        {
            return false;
        }
        self.requests.push_back(now);
        if initial_invite {
            self.invites.push_back(now);
        }
        true
    }
}

/// Toglie gli istanti più vecchi di `window`.
pub(crate) fn prune(times: &mut VecDeque<Instant>, now: Instant, window: Duration) {
    while times
        .front()
        .is_some_and(|at| now.saturating_duration_since(*at) >= window)
    {
        times.pop_front();
    }
}

// ---------------------------------------------------------------------------
// Analisi
// ---------------------------------------------------------------------------

/// Riga iniziale.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Start<'a> {
    Request { method: &'a str, uri: &'a str },
    Response,
}

/// Un'intestazione: nome in forma lunga e minuscole, valore senza spazi ai
/// lati, posizione del valore nel messaggio.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Header<'a> {
    pub(crate) name: &'static str,
    pub(crate) value: &'a str,
    pub(crate) offset: usize,
}

impl Header<'_> {
    fn canonical_auth(&self) -> &'static str {
        if self.name == "proxy-authorization" {
            "Proxy-Authorization"
        } else {
            "Authorization"
        }
    }
}

/// Un messaggio analizzato.
#[derive(Debug)]
pub(crate) struct Parsed<'a> {
    pub(crate) start: Start<'a>,
    pub(crate) headers: Vec<Header<'a>>,
}

impl<'a> Parsed<'a> {
    /// L'intestazione `name`, se c'è una volta sola; ripetuta: `malformed`.
    fn single(&self, name: &str) -> Result<Option<Header<'a>>, Violation> {
        let mut found = self.headers.iter().filter(|header| header.name == name);
        let first = found.next().copied();
        if found.next().is_some() {
            return Err(Violation::Malformed);
        }
        Ok(first)
    }

    /// L'unica `Authorization` o `Proxy-Authorization`; più d'una:
    /// `malformed`.
    pub(crate) fn authorization(&self) -> Result<Option<Header<'a>>, Violation> {
        let mut found = self.headers.iter().filter(|header| {
            header.name == "authorization" || header.name == "proxy-authorization"
        });
        let first = found.next().copied();
        if found.next().is_some() {
            return Err(Violation::Malformed);
        }
        Ok(first)
    }
}

/// Riga iniziale, intestazioni e corpo; ogni stranezza è `malformed`.
pub(crate) fn parse(message: &str) -> Result<Parsed<'_>, Violation> {
    let Some(end) = message.find("\r\n\r\n") else {
        return Err(Violation::Malformed);
    };
    let head = &message[..end];
    let body = &message[end + 4..];
    let mut offset = 0;
    let mut lines = head.split("\r\n").map(|line| {
        let at = offset;
        offset += line.len() + 2;
        (at, line)
    });
    let (_, first) = lines.next().ok_or(Violation::Malformed)?;
    let start = start_line(first)?;
    let mut headers = Vec::new();
    for (at, line) in lines {
        // Righe piegate o con il solo `\n`: il nostro client non le manda.
        if line.starts_with([' ', '\t']) || line.bytes().any(|b| b.is_ascii_control() && b != b'\t')
        {
            return Err(Violation::Malformed);
        }
        let (name, rest) = line.split_once(':').ok_or(Violation::Malformed)?;
        let name = name.trim_end_matches([' ', '\t']);
        if name.is_empty() || !name.bytes().all(is_token) {
            return Err(Violation::Malformed);
        }
        let rest_start = at + line.len() - rest.len();
        let value = rest.trim_start_matches([' ', '\t']);
        let value_start = rest_start + (rest.len() - value.len());
        let value = value.trim_end_matches([' ', '\t']);
        headers.push(Header {
            name: long_name(name),
            value,
            offset: value_start,
        });
        if headers.len() > MAX_HEADERS {
            return Err(Violation::Malformed);
        }
    }
    let parsed = Parsed { start, headers };
    let length = parsed
        .single("content-length")?
        .map(|header| {
            if header.value.is_empty() || !header.value.bytes().all(|b| b.is_ascii_digit()) {
                return Err(Violation::Malformed);
            }
            header
                .value
                .parse::<usize>()
                .map_err(|_| Violation::Malformed)
        })
        .transpose()?;
    if length.unwrap_or(0) != body.len() {
        return Err(Violation::Malformed);
    }
    Ok(parsed)
}

/// `METODO Request-URI SIP/2.0` oppure `SIP/2.0 NNN motivo`.
fn start_line(line: &str) -> Result<Start<'_>, Violation> {
    if let Some(rest) = line.strip_prefix("SIP/2.0 ") {
        let (code, reason) = rest.split_once(' ').ok_or(Violation::Malformed)?;
        if code.len() != 3
            || !code.bytes().all(|b| b.is_ascii_digit())
            || reason.bytes().any(|b| b.is_ascii_control())
        {
            return Err(Violation::Malformed);
        }
        return Ok(Start::Response);
    }
    let mut parts = line.split(' ');
    let (Some(method), Some(uri), Some("SIP/2.0"), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err(Violation::Malformed);
    };
    if method.is_empty()
        || !method.bytes().all(is_token)
        || uri.is_empty()
        || uri.bytes().any(|b| b.is_ascii_control())
    {
        return Err(Violation::Malformed);
    }
    Ok(Start::Request { method, uri })
}

/// Carattere di un `token` (RFC 3261 §25.1).
fn is_token(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b"-.!%*_+`'~".contains(&b)
}

/// Nome in forma lunga e minuscole (forme compatte dell'RFC 3261 §7.3.3 e
/// delle estensioni comuni); i nomi sconosciuti valgono come «altro».
fn long_name(name: &str) -> &'static str {
    const KNOWN: [(&str, &str); 25] = [
        ("from", "from"),
        ("f", "from"),
        ("to", "to"),
        ("t", "to"),
        ("call-id", "call-id"),
        ("i", "call-id"),
        ("contact", "contact"),
        ("m", "contact"),
        ("content-length", "content-length"),
        ("l", "content-length"),
        ("via", "via"),
        ("v", "via"),
        ("content-type", "content-type"),
        ("c", "content-type"),
        ("supported", "supported"),
        ("k", "supported"),
        ("subject", "subject"),
        ("s", "subject"),
        ("content-encoding", "content-encoding"),
        ("e", "content-encoding"),
        ("event", "event"),
        ("o", "event"),
        ("refer-to", "refer-to"),
        ("r", "refer-to"),
        ("authorization", "authorization"),
    ];
    if name.eq_ignore_ascii_case("proxy-authorization") {
        return "proxy-authorization";
    }
    KNOWN
        .iter()
        .find(|(known, _)| name.eq_ignore_ascii_case(known))
        .map_or("other", |(_, long)| long)
}

/// URI e parametri di un campo `From`/`To`: l'URI fra `<…>` (fuori dalle
/// virgolette del nome visualizzato) o, senza `<`, l'URI nudo prima dei
/// parametri. Virgolette non chiuse o `<` senza `>`: `None`.
fn split_address(value: &str) -> Option<(&str, &str)> {
    let mut quoted = false;
    let mut escaped = false;
    let mut open = None;
    for (at, c) in value.char_indices() {
        if quoted {
            match (escaped, c) {
                (true, _) => escaped = false,
                (false, '\\') => escaped = true,
                (false, '"') => quoted = false,
                _ => {}
            }
            continue;
        }
        match c {
            '"' => quoted = true,
            '<' => {
                open = Some(at);
                break;
            }
            _ => {}
        }
    }
    if quoted {
        return None;
    }
    let (uri, params) = match open {
        Some(at) => {
            let rest = &value[at + 1..];
            let close = rest.find('>')?;
            (&rest[..close], &rest[close + 1..])
        }
        None => match value.find(';') {
            Some(at) => (&value[..at], &value[at..]),
            None => (value, ""),
        },
    };
    Some((uri.trim(), params))
}

/// Utente di un URI `sip:`/`sips:` (prima di `:password` e di `@`).
fn uri_user(uri: &str) -> Option<&str> {
    let (scheme, rest) = uri.split_once(':')?;
    if !scheme.eq_ignore_ascii_case("sip") && !scheme.eq_ignore_ascii_case("sips") {
        return None;
    }
    let (userinfo, _host) = rest.split_once('@')?;
    Some(userinfo.split(':').next().unwrap_or(userinfo))
}

/// I parametri del campo hanno un `tag`.
fn has_tag(params: &str) -> bool {
    params.split(';').any(|param| {
        param
            .split('=')
            .next()
            .is_some_and(|name| name.trim().eq_ignore_ascii_case("tag"))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    const OWN: &str = "acme-166.web";

    fn own() -> DeviceId {
        DeviceId {
            user: OWN.to_string(),
        }
    }

    /// Richiesta con le intestazioni date (in ordine) e un corpo.
    fn request(start: &str, headers: &[&str], body: &str) -> String {
        let mut message = format!("{start}\r\n");
        for header in headers {
            message.push_str(header);
            message.push_str("\r\n");
        }
        message.push_str(&format!("Content-Length: {}\r\n\r\n{body}", body.len()));
        message
    }

    /// Richiesta `method` con `From`/`To` propri e niente corpo.
    fn own_request(method: &str, to_tag: bool) -> String {
        let to = if to_tag {
            "To: <sip:200@pbx>;tag=abc".to_string()
        } else {
            format!("To: <sip:{OWN}@pbx>")
        };
        request(
            &format!("{method} sip:200@pbx SIP/2.0"),
            &[
                "Via: SIP/2.0/WSS df7jal23ls0d.invalid;branch=z9hG4bK1",
                &format!("From: \"Mario\" <sip:{OWN}@pbx>;tag=x1"),
                &to,
                "Call-ID: c1",
                &format!("CSeq: 1 {method}"),
            ],
            "",
        )
    }

    #[test]
    fn check_methods() {
        for method in ["REGISTER", "INVITE", "ACK", "BYE", "CANCEL"] {
            // Il `To` del REGISTER è il proprio dispositivo.
            assert_eq!(
                check(&own_request(method, method != "REGISTER"), &own()).unwrap(),
                Rewrite::Forward,
                "{method}"
            );
        }
        for method in [
            "REFER",
            "SUBSCRIBE",
            "PUBLISH",
            "MESSAGE",
            "INFO",
            "UPDATE",
            "NOTIFY",
            "OPTIONS",
            "register",
        ] {
            assert_eq!(
                check(&own_request(method, true), &own()),
                Err(Violation::Method),
                "{method}"
            );
        }
        let response = "SIP/2.0 200 OK\r\nVia: SIP/2.0/WSS x;branch=z9hG4bK1\r\n\
                        From: <sip:999@pbx>;tag=1\r\nTo: <sip:888@pbx>;tag=2\r\n\
                        Call-ID: c\r\nCSeq: 1 INVITE\r\nContent-Length: 0\r\n\r\n";
        assert_eq!(check(response, &own()).unwrap(), Rewrite::Forward);
        assert_eq!(
            check("SIP/2.0 180 Ringing\r\nContent-Length: 0\r\n\r\n", &own()).unwrap(),
            Rewrite::Forward
        );
    }

    #[test]
    fn check_identity() {
        let other = "acme-216.web";
        // REGISTER: From e To propri.
        let register = |from: &str, to: &str| {
            request(
                "REGISTER sip:pbx SIP/2.0",
                &[
                    &format!("From: <sip:{from}@pbx>;tag=1"),
                    &format!("To: <sip:{to}@pbx>"),
                    "Call-ID: r",
                    "CSeq: 1 REGISTER",
                ],
                "",
            )
        };
        assert_eq!(
            check(&register(OWN, OWN), &own()).unwrap(),
            Rewrite::Forward
        );
        assert_eq!(
            check(&register(other, OWN), &own()),
            Err(Violation::Identity)
        );
        assert_eq!(
            check(&register(OWN, other), &own()),
            Err(Violation::Identity)
        );
        // INVITE: il To è il chiamato, conta solo il From.
        let invite = |from: &str| {
            request(
                "INVITE sip:200@pbx SIP/2.0",
                &[
                    &format!("f: <sip:{from}@pbx>;tag=1"),
                    "t: <sip:200@pbx>",
                    "i: c",
                    "CSeq: 1 INVITE",
                ],
                "",
            )
        };
        assert_eq!(check(&invite(OWN), &own()).unwrap(), Rewrite::Forward);
        assert_eq!(check(&invite(other), &own()), Err(Violation::Identity));
        // Forme compatte e nomi senza maiuscole anche per il REGISTER.
        let compact = request(
            "REGISTER sip:pbx SIP/2.0",
            &[
                &format!("f: sip:{OWN}@pbx;tag=1"),
                &format!("T: <sip:{other}@pbx>"),
            ],
            "",
        );
        assert_eq!(check(&compact, &own()), Err(Violation::Identity));
        let lower = request(
            "BYE sip:200@pbx SIP/2.0",
            &[
                &format!("fROM: <sip:{other}@pbx>;tag=1"),
                "to: <sip:200@pbx>;tag=2",
            ],
            "",
        );
        assert_eq!(check(&lower, &own()), Err(Violation::Identity));
        // Altro schema o niente utente.
        for from in ["<tel:166>", "<sip:pbx>", "<mailto:acme-166.web@pbx>"] {
            let message = request(
                "BYE sip:200@pbx SIP/2.0",
                &[&format!("From: {from};tag=1"), "To: <sip:200@pbx>;tag=2"],
                "",
            );
            assert_eq!(check(&message, &own()), Err(Violation::Identity), "{from}");
        }
    }

    /// Review Focus 1: l'utente si legge dall'URI fra `<…>` (o da quello
    /// nudo prima dei parametri), mai dal nome visualizzato; intestazioni
    /// d'identità ripetute, `Authorization` doppie e due messaggi in un
    /// frame sono `malformed`.
    #[test]
    fn check_identity_tricks() {
        let bye = |from: &str| {
            request(
                "BYE sip:200@pbx SIP/2.0",
                &[from, "To: <sip:200@pbx>;tag=2"],
                "",
            )
        };
        // Il nome visualizzato fra virgolette contiene l'URI altrui o il
        // proprio: conta solo l'URI fra `<…>`.
        assert_eq!(
            check(
                &bye("f: \"<sip:acme-216.web@pbx>\" <sip:acme-166.web@pbx>;tag=1"),
                &own()
            )
            .unwrap(),
            Rewrite::Forward
        );
        assert_eq!(
            check(
                &bye("f: \"sip:acme-166.web@pbx\" <sip:acme-216.web@pbx>;tag=1"),
                &own()
            ),
            Err(Violation::Identity)
        );
        assert_eq!(
            check(
                &bye("From: \"a \\\" <sip:acme-166.web@pbx>\" <sip:acme-216.web@pbx>;tag=1"),
                &own()
            ),
            Err(Violation::Identity)
        );
        // Nome visualizzato senza virgolette che sembra un URI.
        assert_eq!(
            check(
                &bye("From: sip:acme-166.web@pbx <sip:acme-216.web@pbx>;tag=1"),
                &own()
            ),
            Err(Violation::Identity)
        );
        // Parametri dell'URI e del campo, password nell'URI, `sips`.
        assert_eq!(
            check(
                &bye("From: <sips:acme-166.web:x@pbx;transport=ws>;tag=1"),
                &own()
            )
            .unwrap(),
            Rewrite::Forward
        );
        assert_eq!(
            check(&bye("From: sip:acme-166.web@pbx;tag=1"), &own()).unwrap(),
            Rewrite::Forward
        );
        // Un utente che contiene il proprio non basta.
        assert_eq!(
            check(&bye("From: <sip:acme-166.web2@pbx>;tag=1"), &own()),
            Err(Violation::Identity)
        );
        assert_eq!(
            check(&bye("From: <sip:xacme-166.web@pbx>;tag=1"), &own()),
            Err(Violation::Identity)
        );
        // Virgolette non chiuse o `<` senza `>`.
        assert_eq!(
            check(&bye("From: \"Mario <sip:acme-166.web@pbx>;tag=1"), &own()),
            Err(Violation::Identity)
        );
        assert_eq!(
            check(&bye("From: <sip:acme-166.web@pbx;tag=1"), &own()),
            Err(Violation::Identity)
        );
        // `From` ripetuta, anche fra forma lunga e compatta.
        let twice = request(
            "BYE sip:200@pbx SIP/2.0",
            &[
                "From: <sip:acme-166.web@pbx>;tag=1",
                "f: <sip:acme-216.web@pbx>;tag=1",
                "To: <sip:200@pbx>;tag=2",
            ],
            "",
        );
        assert_eq!(check(&twice, &own()), Err(Violation::Malformed));
        let to_twice = request(
            "REGISTER sip:pbx SIP/2.0",
            &[
                "From: <sip:acme-166.web@pbx>;tag=1",
                "To: <sip:acme-166.web@pbx>",
                "t: <sip:acme-216.web@pbx>",
            ],
            "",
        );
        assert_eq!(check(&to_twice, &own()), Err(Violation::Malformed));
        // `From` o `To` assenti.
        let no_from = request("BYE sip:200@pbx SIP/2.0", &["To: <sip:200@pbx>;tag=2"], "");
        assert_eq!(check(&no_from, &own()), Err(Violation::Malformed));
        // `Authorization` doppia, anche con `Proxy-Authorization`.
        let auth = "Authorization: Digest username=\"acme-166.web\", realm=\"asterisk\", \
                    nonce=\"n\", uri=\"sip:pbx\", response=\"0123456789abcdef0123456789abcdef\"";
        let proxy_auth = auth.replacen("Authorization", "Proxy-Authorization", 1);
        for second in [auth, proxy_auth.as_str()] {
            let doubled = request(
                "REGISTER sip:pbx SIP/2.0",
                &[
                    "From: <sip:acme-166.web@pbx>;tag=1",
                    "To: <sip:acme-166.web@pbx>",
                    auth,
                    second,
                ],
                "",
            );
            assert_eq!(check(&doubled, &own()), Err(Violation::Malformed));
        }
        // Due messaggi concatenati in un frame: il secondo nel corpo (oltre
        // il `Content-Length`) o al posto delle intestazioni.
        let first = own_request("BYE", true);
        let second = own_request("INVITE", false).replace(OWN, "acme-216.web");
        assert_eq!(
            check(&format!("{first}{second}"), &own()),
            Err(Violation::Malformed)
        );
        let inline = format!(
            "BYE sip:200@pbx SIP/2.0\r\nFrom: <sip:{OWN}@pbx>;tag=1\r\n\
             INVITE sip:200@pbx SIP/2.0\r\nTo: <sip:200@pbx>;tag=2\r\n\
             Content-Length: 0\r\n\r\n"
        );
        assert_eq!(check(&inline, &own()), Err(Violation::Malformed));
        // Righe piegate o con il solo `\n`.
        let folded = format!(
            "BYE sip:200@pbx SIP/2.0\r\nFrom: <sip:{OWN}@pbx>\r\n ;tag=1\r\n\
             To: <sip:200@pbx>;tag=2\r\nContent-Length: 0\r\n\r\n"
        );
        assert_eq!(check(&folded, &own()), Err(Violation::Malformed));
        let bare_lf = format!(
            "BYE sip:200@pbx SIP/2.0\r\nFrom: <sip:{OWN}@pbx>;tag=1\nTo: <sip:200@pbx>;tag=2\r\n\
             Content-Length: 0\r\n\r\n"
        );
        assert_eq!(check(&bare_lf, &own()), Err(Violation::Malformed));
        // Corpo senza `Content-Length` o di un'altra lunghezza.
        let no_length = format!(
            "BYE sip:200@pbx SIP/2.0\r\nFrom: <sip:{OWN}@pbx>;tag=1\r\n\
             To: <sip:200@pbx>;tag=2\r\n\r\nx"
        );
        assert_eq!(check(&no_length, &own()), Err(Violation::Malformed));
        let short = own_request("BYE", true).replace("Content-Length: 0", "l: 3");
        assert_eq!(check(&short, &own()), Err(Violation::Malformed));
    }

    #[test]
    fn check_targets() {
        let invite = |target: &str, to_tag: bool| {
            let to = if to_tag {
                format!("To: <sip:{target}@pbx>;tag=9")
            } else {
                format!("To: <sip:{target}@pbx>")
            };
            request(
                &format!("INVITE sip:{target}@pbx SIP/2.0"),
                &[&format!("From: <sip:{OWN}@pbx>;tag=1"), &to],
                "v=0\r\n",
            )
        };
        let thirty_two = "1".repeat(32);
        let thirty_three = "1".repeat(33);
        for target in ["200", "*76", "+39061234", thirty_two.as_str()] {
            assert_eq!(
                check(&invite(target, false), &own()).unwrap(),
                Rewrite::Forward,
                "{target}"
            );
        }
        for target in ["12ab", thirty_three.as_str(), "", "+", "%2A76"] {
            assert_eq!(
                check(&invite(target, false), &own()),
                Err(Violation::Target),
                "{target}"
            );
        }
        // In un dialogo (tag nel `To`) qualsiasi Request-URI.
        assert_eq!(
            check(&invite("12ab", true), &own()).unwrap(),
            Rewrite::Forward
        );
        // Request-URI senza utente o con un altro schema.
        let odd = request(
            "INVITE tel:200 SIP/2.0",
            &[&format!("From: <sip:{OWN}@pbx>;tag=1"), "To: <tel:200>"],
            "",
        );
        assert_eq!(check(&odd, &own()), Err(Violation::Target));
        // Parametri del Request-URI: conta l'utente.
        let params = request(
            "INVITE sip:200@pbx;user=phone SIP/2.0",
            &[&format!("From: <sip:{OWN}@pbx>;tag=1"), "To: <sip:200@pbx>"],
            "",
        );
        assert_eq!(check(&params, &own()).unwrap(), Rewrite::Forward);
    }

    #[test]
    fn check_malformed() {
        assert_eq!(check("", &own()), Err(Violation::Malformed));
        assert_eq!(check("\r\n\r\n", &own()), Err(Violation::Malformed));
        // Senza riga iniziale.
        let headless = format!(
            "From: <sip:{OWN}@pbx>;tag=1\r\nTo: <sip:200@pbx>;tag=2\r\nContent-Length: 0\r\n\r\n"
        );
        assert_eq!(check(&headless, &own()), Err(Violation::Malformed));
        // Riga iniziale storta.
        for start in [
            "BYE sip:200@pbx",
            "BYE sip:200@pbx SIP/3.0",
            "BYE  sip:200@pbx SIP/2.0",
            "SIP/2.0 OK",
            "SIP/2.0 2000 OK",
        ] {
            let message = request(
                start,
                &[
                    &format!("From: <sip:{OWN}@pbx>;tag=1"),
                    "To: <sip:200@pbx>;tag=2",
                ],
                "",
            );
            assert_eq!(
                check(&message, &own()),
                Err(Violation::Malformed),
                "{start}"
            );
        }
        // Intestazione senza `:` o con un nome non valido.
        for header in ["Senza due punti", ": vuoto", "Nome strano: x"] {
            let message = request(
                "BYE sip:200@pbx SIP/2.0",
                &[
                    &format!("From: <sip:{OWN}@pbx>;tag=1"),
                    "To: <sip:200@pbx>;tag=2",
                    header,
                ],
                "",
            );
            assert_eq!(
                check(&message, &own()),
                Err(Violation::Malformed),
                "{header}"
            );
        }
        // Senza la riga vuota della fine delle intestazioni.
        let open = format!("BYE sip:200@pbx SIP/2.0\r\nFrom: <sip:{OWN}@pbx>;tag=1\r\n");
        assert_eq!(check(&open, &own()), Err(Violation::Malformed));
        // 100 intestazioni passano, 101 no (il `Content-Length` conta).
        let many = |count: usize| {
            let mut headers = vec![
                format!("From: <sip:{OWN}@pbx>;tag=1"),
                "To: <sip:200@pbx>;tag=2".to_string(),
            ];
            while headers.len() < count - 1 {
                headers.push(format!("X-H{}: v", headers.len()));
            }
            let headers: Vec<&str> = headers.iter().map(String::as_str).collect();
            request("BYE sip:200@pbx SIP/2.0", &headers, "")
        };
        assert_eq!(check(&many(100), &own()).unwrap(), Rewrite::Forward);
        assert_eq!(check(&many(101), &own()), Err(Violation::Malformed));
        // Anche una risposta illeggibile.
        assert_eq!(
            check("SIP/2.0 200 OK\r\nSenza\r\n\r\n", &own()),
            Err(Violation::Malformed)
        );
    }

    #[test]
    fn check_auth_signs() {
        let message = request(
            "REGISTER sip:pbx SIP/2.0",
            &[
                &format!("From: <sip:{OWN}@pbx>;tag=1"),
                &format!("To: <sip:{OWN}@pbx>"),
                "Authorization: Digest username=\"acme-166.web\", realm=\"asterisk\", \
                 nonce=\"abc\", uri=\"sip:pbx\", response=\"0123456789abcdef0123456789abcdef\", \
                 algorithm=MD5, qop=auth, nc=00000001, cnonce=\"xyz\", opaque=\"op\"",
            ],
            "",
        );
        match check(&message, &own()).unwrap() {
            Rewrite::Sign(fields) => {
                assert_eq!(fields.username, OWN);
                assert_eq!(fields.uri, "sip:pbx");
                assert_eq!(fields.header, "Authorization");
                assert_eq!(fields.qop.as_deref(), Some("auth"));
            }
            other => panic!("attesa la firma, arrivato {other:?}"),
        }
        // `uri` diverso dal Request-URI e `username` altrui: `auth`.
        let wrong_uri = message.replace("uri=\"sip:pbx\"", "uri=\"sip:altro\"");
        assert_eq!(check(&wrong_uri, &own()), Err(Violation::Auth));
        let wrong_user = message.replace("username=\"acme-166.web\"", "username=\"acme-216.web\"");
        assert_eq!(check(&wrong_user, &own()), Err(Violation::Auth));
        let request_info = inspect(&message, &own()).unwrap().request.unwrap();
        assert_eq!(request_info.method, "REGISTER");
        assert_eq!(request_info.uri, "sip:pbx");
        assert!(!request_info.initial_invite);
        // Il primo INVITE, senza credenziali (quello sfidato), non conta nel
        // tetto; quello con le credenziali sì.
        let challenged = inspect(&own_request("INVITE", false), &own())
            .unwrap()
            .request
            .unwrap();
        assert!(!challenged.initial_invite);
        let authorized = own_request("INVITE", false).replace(
            "Content-Length: 0",
            "Authorization: Digest username=\"acme-166.web\", realm=\"asterisk\", \
             nonce=\"n\", uri=\"sip:200@pbx\", response=\"0123456789abcdef0123456789abcdef\"\r\n\
             Content-Length: 0",
        );
        let initial = inspect(&authorized, &own()).unwrap().request.unwrap();
        assert!(initial.initial_invite);
        let in_dialog = inspect(&own_request("INVITE", true), &own())
            .unwrap()
            .request
            .unwrap();
        assert!(!in_dialog.initial_invite);
    }

    /// Ruling T5-a: nel REGISTER ogni Contact ha per utente il proprio
    /// dispositivo; `*` e nessun Contact passano.
    #[test]
    fn check_register_contact() {
        let register = |contacts: &[&str]| {
            let mut headers = vec![
                format!("From: <sip:{OWN}@pbx>;tag=1"),
                format!("To: <sip:{OWN}@pbx>"),
            ];
            headers.extend(contacts.iter().map(|contact| contact.to_string()));
            let headers: Vec<&str> = headers.iter().map(String::as_str).collect();
            request("REGISTER sip:pbx SIP/2.0", &headers, "")
        };
        for good in [
            vec![],
            vec!["Contact: *"],
            vec!["Contact: <sip:acme-166.web@df7jal23ls0d.invalid;transport=ws>;expires=120"],
            vec!["m: \"Mario, casa\" <sip:acme-166.web@h.invalid;transport=ws>;+sip.ice"],
            vec![
                "Contact: <sip:acme-166.web@a.invalid>, <sip:acme-166.web@b.invalid>",
                "m: sip:acme-166.web@c.invalid;expires=0",
            ],
        ] {
            assert_eq!(
                check(&register(&good), &own()).unwrap(),
                Rewrite::Forward,
                "{good:?}"
            );
        }
        for bad in [
            vec!["Contact: <sip:x7d2k1@df7jal23ls0d.invalid;transport=ws>"],
            vec!["Contact: <sip:acme-216.web@h.invalid>"],
            vec!["Contact: <sip:acme-166.web@a.invalid>, <sip:altro@b.invalid>"],
            vec![
                "Contact: <sip:acme-166.web@a.invalid>",
                "m: <sip:altro@b.invalid>",
            ],
            vec!["Contact: \"<sip:acme-166.web@a>\" <sip:altro@b.invalid>"],
            vec!["Contact: <tel:166>"],
            vec!["Contact: <sip:acme-166.web@a.invalid>,"],
            vec!["Contact: <sip:acme-166.web@a.invalid"],
        ] {
            assert_eq!(
                check(&register(&bad), &own()),
                Err(Violation::Identity),
                "{bad:?}"
            );
        }
        // Fuori dal REGISTER il Contact non si guarda (lo sceglie il dialogo).
        let invite = request(
            "INVITE sip:200@pbx SIP/2.0",
            &[
                &format!("From: <sip:{OWN}@pbx>;tag=1"),
                "To: <sip:200@pbx>",
                "Contact: <sip:x7d2k1@h.invalid;transport=ws>",
            ],
            "",
        );
        assert_eq!(check(&invite, &own()).unwrap(), Rewrite::Forward);
    }

    #[test]
    fn rate_limits() {
        let start = Instant::now();
        let mut limiter = RateLimiter::default();
        for n in 0..RATE_MAX {
            assert!(limiter.allow(start + Duration::from_millis(n as u64), false));
        }
        // La 31ª richiesta in 10 s no; dopo 10 s dalla prima sì.
        assert!(!limiter.allow(start + Duration::from_secs(9), false));
        assert!(limiter.allow(start + Duration::from_secs(10), false));

        // L'11° INVITE iniziale nello stesso minuto no, anche con poche
        // richieste in 10 s; dopo un minuto dal primo sì.
        let mut limiter = RateLimiter::default();
        for n in 0..INVITES_PER_MIN {
            assert!(limiter.allow(start + Duration::from_secs(5 * n as u64), true));
        }
        assert!(!limiter.allow(start + Duration::from_secs(59), true));
        // Le altre richieste passano.
        assert!(limiter.allow(start + Duration::from_secs(59), false));
        assert!(limiter.allow(start + Duration::from_secs(60), true));
    }

    #[test]
    fn violation_reasons() {
        assert_eq!(Violation::Method.reason(), "method");
        assert_eq!(Violation::Identity.reason(), "identity");
        assert_eq!(Violation::Target.reason(), "target");
        assert_eq!(Violation::Auth.reason(), "auth");
        assert_eq!(Violation::Rate.reason(), "rate");
        assert_eq!(Violation::Malformed.reason(), "malformed");
    }
}
