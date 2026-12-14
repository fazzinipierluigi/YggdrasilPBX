//! Firma del digest nel proxy (spec 12 §12): il browser risponde alla sfida
//! di Asterisk con una password segnaposto e il proxy sostituisce il solo
//! valore di `response` con quello calcolato sulla password vera (RFC 2617,
//! MD5, `qop` assente o `auth`). Funzioni pure, senza I/O.

use md5::{Digest, Md5};

use super::sip::{self, DeviceId, Violation};

/// I campi del digest del browser che servono alla firma. Niente `Debug`
/// derivato: `nonce` e `cnonce` non vanno mai nei log.
#[derive(Clone, PartialEq, Eq)]
pub struct DigestFields {
    pub username: String,
    pub realm: String,
    pub nonce: String,
    pub uri: String,
    pub qop: Option<String>,
    pub nc: Option<String>,
    pub cnonce: Option<String>,
    /// `Authorization` o `Proxy-Authorization`.
    pub header: &'static str,
}

impl std::fmt::Debug for DigestFields {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DigestFields")
            .field("header", &self.header)
            .finish_non_exhaustive()
    }
}

/// Lunghezza di `response`: 32 cifre esadecimali.
const RESPONSE_LEN: usize = 32;

/// Un parametro del digest: nome in minuscole, valore senza virgolette né
/// escape, posizione del valore grezzo (dentro le virgolette) nel testo.
struct Param {
    name: String,
    value: String,
    span: (usize, usize),
}

/// I campi di un valore `Digest …` di `Authorization` (§12): schema
/// `Digest`, `algorithm` assente o `MD5`, `qop` assente o `auth`, `username`,
/// `realm`, `nonce`, `uri` e `response` (32 cifre esadecimali) presenti, `nc`
/// e `cnonce` presenti con `qop`, nessun parametro ripetuto.
pub fn parse(value: &str) -> Result<DigestFields, Violation> {
    parse_params(value).and_then(|params| fields(&params))
}

/// `MD5(HA1:nonce:nc:cnonce:auth:HA2)` con `qop`, `MD5(HA1:nonce:HA2)`
/// senza; `HA1 = MD5(username:realm:password)`, `HA2 = MD5(METODO:uri)`.
/// 32 cifre esadecimali minuscole.
pub fn response(fields: &DigestFields, method: &str, password: &str) -> String {
    let ha1 = md5_hex(&format!("{}:{}:{password}", fields.username, fields.realm));
    let ha2 = md5_hex(&format!("{method}:{}", fields.uri));
    match (&fields.qop, &fields.nc, &fields.cnonce) {
        (Some(qop), Some(nc), Some(cnonce)) => {
            md5_hex(&format!("{ha1}:{}:{nc}:{cnonce}:{qop}:{ha2}", fields.nonce))
        }
        _ => md5_hex(&format!("{ha1}:{}:{ha2}", fields.nonce)),
    }
}

/// Il messaggio con il solo valore di `response` sostituito da quello
/// calcolato con `password`: `username` deve essere il proprio dispositivo e
/// `uri` il Request-URI inoltrato, altrimenti `auth`. Stessa lunghezza, corpo
/// e `Content-Length` invariati.
pub fn sign(
    message: &str,
    own: &DeviceId,
    request_uri: &str,
    method: &str,
    password: &str,
) -> Result<String, Violation> {
    let parsed = sip::parse(message)?;
    let header = parsed.authorization()?.ok_or(Violation::Auth)?;
    let params = parse_params(header.value)?;
    let fields = fields(&params)?;
    if fields.username != own.user || fields.uri != request_uri {
        return Err(Violation::Auth);
    }
    let Some(param) = params.iter().find(|param| param.name == "response") else {
        return Err(Violation::Auth);
    };
    let computed = response(&fields, method, password);
    let start = header.offset + param.span.0;
    let end = header.offset + param.span.1;
    if end - start != computed.len() {
        return Err(Violation::Auth);
    }
    let mut signed = String::with_capacity(message.len());
    signed.push_str(&message[..start]);
    signed.push_str(&computed);
    signed.push_str(&message[end..]);
    Ok(signed)
}

fn md5_hex(text: &str) -> String {
    Md5::digest(text.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// Lo schema `Digest` e i parametri, con le posizioni dei valori.
fn parse_params(value: &str) -> Result<Vec<Param>, Violation> {
    let bytes = value.as_bytes();
    let scheme_end = value.find([' ', '\t']).ok_or(Violation::Auth)?;
    if !value[..scheme_end].eq_ignore_ascii_case("Digest") {
        return Err(Violation::Auth);
    }
    let mut params: Vec<Param> = Vec::new();
    let mut at = scheme_end;
    loop {
        while at < bytes.len() && matches!(bytes[at], b' ' | b'\t') {
            at += 1;
        }
        if at >= bytes.len() {
            break;
        }
        let name_start = at;
        while at < bytes.len() && !matches!(bytes[at], b'=' | b',' | b' ' | b'\t') {
            at += 1;
        }
        let name = value[name_start..at].to_ascii_lowercase();
        while at < bytes.len() && matches!(bytes[at], b' ' | b'\t') {
            at += 1;
        }
        if name.is_empty() || at >= bytes.len() || bytes[at] != b'=' {
            return Err(Violation::Auth);
        }
        at += 1;
        while at < bytes.len() && matches!(bytes[at], b' ' | b'\t') {
            at += 1;
        }
        let (parsed, span) = if bytes.get(at) == Some(&b'"') {
            at += 1;
            let start = at;
            let mut unescaped = String::new();
            loop {
                match bytes.get(at) {
                    None => return Err(Violation::Auth),
                    Some(b'"') => break,
                    Some(b'\\') => {
                        let next = value[at + 1..].chars().next().ok_or(Violation::Auth)?;
                        unescaped.push(next);
                        at += 1 + next.len_utf8();
                    }
                    Some(_) => {
                        let next = value[at..].chars().next().ok_or(Violation::Auth)?;
                        unescaped.push(next);
                        at += next.len_utf8();
                    }
                }
            }
            let span = (start, at);
            at += 1;
            (unescaped, span)
        } else {
            let start = at;
            while at < bytes.len() && !matches!(bytes[at], b',' | b' ' | b'\t' | b'"') {
                at += 1;
            }
            if at == start {
                return Err(Violation::Auth);
            }
            (value[start..at].to_string(), (start, at))
        };
        if params.iter().any(|param| param.name == name) {
            return Err(Violation::Auth);
        }
        params.push(Param {
            name,
            value: parsed,
            span,
        });
        while at < bytes.len() && matches!(bytes[at], b' ' | b'\t') {
            at += 1;
        }
        match bytes.get(at) {
            None => break,
            Some(b',') => at += 1,
            Some(_) => return Err(Violation::Auth),
        }
    }
    Ok(params)
}

/// Le regole del §12 sui parametri.
fn fields(params: &[Param]) -> Result<DigestFields, Violation> {
    let get = |name: &str| {
        params
            .iter()
            .find(|param| param.name == name)
            .map(|param| param.value.clone())
    };
    let required = |name: &str| {
        get(name)
            .filter(|value| !value.is_empty())
            .ok_or(Violation::Auth)
    };
    if get("algorithm").is_some_and(|algorithm| !algorithm.eq_ignore_ascii_case("MD5")) {
        return Err(Violation::Auth);
    }
    let qop = get("qop");
    if qop.as_deref().is_some_and(|qop| qop != "auth") {
        return Err(Violation::Auth);
    }
    let response = required("response")?;
    if response.len() != RESPONSE_LEN || !response.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(Violation::Auth);
    }
    let (nc, cnonce) = if qop.is_some() {
        (Some(required("nc")?), Some(required("cnonce")?))
    } else {
        (None, None)
    };
    Ok(DigestFields {
        username: required("username")?,
        realm: required("realm")?,
        nonce: required("nonce")?,
        uri: required("uri")?,
        qop,
        nc,
        cnonce,
        header: "Authorization",
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const OWN: &str = "acme-166.web";

    fn own() -> DeviceId {
        DeviceId {
            user: OWN.to_string(),
        }
    }

    fn hex(data: &[u8]) -> String {
        use md5::Digest;
        md5::Md5::digest(data)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect()
    }

    /// `REGISTER` con il digest `params` del browser.
    fn register(params: &str, body: &str) -> String {
        format!(
            "REGISTER sip:pbx SIP/2.0\r\nVia: SIP/2.0/WSS h.invalid;branch=z9hG4bK1\r\n\
             From: <sip:{OWN}@pbx>;tag=1\r\nTo: <sip:{OWN}@pbx>\r\nCall-ID: c\r\n\
             CSeq: 2 REGISTER\r\nAuthorization: Digest {params}\r\n\
             Content-Length: {}\r\n\r\n{body}",
            body.len()
        )
    }

    const GOOD: &str = "username=\"acme-166.web\", realm=\"asterisk\", nonce=\"1734-abc\", \
                        uri=\"sip:pbx\", response=\"0123456789abcdef0123456789abcdef\", \
                        algorithm=MD5, qop=auth, nc=00000001, cnonce=\"c0ffee\", opaque=\"op/aq\"";

    #[test]
    fn rfc2617_vectors() {
        // RFC 2617 §3.5.
        let fields = parse(
            "Digest username=\"Mufasa\", realm=\"testrealm@host.com\", \
             nonce=\"dcd98b7102dd2f0e8b11d0f600bfb0c093\", uri=\"/dir/index.html\", \
             qop=auth, nc=00000001, cnonce=\"0a4f113b\", \
             response=\"6629fae49393a05397450978507c4ef1\", \
             opaque=\"5ccc069c403ebaf9f0171e9517f40e41\"",
        )
        .unwrap();
        assert_eq!(
            response(&fields, "GET", "Circle Of Life"),
            "6629fae49393a05397450978507c4ef1"
        );
        // Senza `qop`: MD5(HA1:nonce:HA2).
        let fields = parse(
            "Digest username=\"Mufasa\", realm=\"testrealm@host.com\", \
             nonce=\"dcd98b7102dd2f0e8b11d0f600bfb0c093\", uri=\"/dir/index.html\", \
             response=\"00000000000000000000000000000000\"",
        )
        .unwrap();
        let ha1 = hex(b"Mufasa:testrealm@host.com:Circle Of Life");
        let ha2 = hex(b"GET:/dir/index.html");
        let expected = hex(format!("{ha1}:dcd98b7102dd2f0e8b11d0f600bfb0c093:{ha2}").as_bytes());
        let computed = response(&fields, "GET", "Circle Of Life");
        assert_eq!(computed, expected);
        assert_eq!(computed.len(), 32);
        assert!(
            computed
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        );
    }

    #[test]
    fn parse_fields() {
        let fields = parse(&format!("Digest {GOOD}")).unwrap();
        assert_eq!(fields.username, OWN);
        assert_eq!(fields.realm, "asterisk");
        assert_eq!(fields.nonce, "1734-abc");
        assert_eq!(fields.uri, "sip:pbx");
        assert_eq!(fields.qop.as_deref(), Some("auth"));
        assert_eq!(fields.nc.as_deref(), Some("00000001"));
        assert_eq!(fields.cnonce.as_deref(), Some("c0ffee"));
        // Schema senza maiuscole, `algorithm` assente, `qop` fra virgolette,
        // stringhe con sequenze di escape.
        let fields = parse(
            "digest username=\"a\\\"b\",realm=\"r\",nonce=\"n\",uri=\"sip:x\",\
             response=\"0123456789abcdef0123456789abcdef\",qop=\"auth\",nc=1,cnonce=\"c\"",
        )
        .unwrap();
        assert_eq!(fields.username, "a\"b");
        assert_eq!(fields.qop.as_deref(), Some("auth"));
    }

    /// Review Focus 2: `uri` diverso, `username` altrui, `qop=auth-int`,
    /// `algorithm=SHA-256`, `nc`/`cnonce` mancanti con `qop`: violazione
    /// `auth`.
    #[test]
    fn digest_refusals() {
        let refused = |params: &str| parse(&format!("Digest {params}"));
        for bad in [
            GOOD.replace("qop=auth", "qop=auth-int"),
            GOOD.replace("qop=auth", "qop=\"auth,auth-int\""),
            GOOD.replace("algorithm=MD5", "algorithm=SHA-256"),
            GOOD.replace("algorithm=MD5", "algorithm=MD5-sess"),
            GOOD.replace(", nc=00000001", ""),
            GOOD.replace(", cnonce=\"c0ffee\"", ""),
            GOOD.replace("realm=\"asterisk\", ", ""),
            GOOD.replace("nonce=\"1734-abc\", ", ""),
            GOOD.replace("uri=\"sip:pbx\", ", ""),
            GOOD.replace("username=\"acme-166.web\", ", ""),
            GOOD.replace(", response=\"0123456789abcdef0123456789abcdef\"", ""),
            GOOD.replace("0123456789abcdef0123456789abcdef", "0123"),
            GOOD.replace(
                "0123456789abcdef0123456789abcdef",
                "0123456789abcdef0123456789abcdeg",
            ),
            format!("{GOOD}, realm=\"altro\""),
            GOOD.replace("realm=\"asterisk\"", "realm=\"asterisk"),
            GOOD.replace("realm=\"asterisk\"", "realm"),
        ] {
            assert_eq!(refused(&bad).err(), Some(Violation::Auth), "{bad}");
        }
        assert_eq!(parse(&format!("Basic {GOOD}")).err(), Some(Violation::Auth));
        assert_eq!(parse("Digest").err(), Some(Violation::Auth));

        // `sign`: `uri` diverso dal Request-URI e `username` altrui.
        let message = register(GOOD, "");
        assert_eq!(
            sign(&message, &own(), "sip:altro", "REGISTER", "pw").err(),
            Some(Violation::Auth)
        );
        let other = DeviceId {
            user: "acme-216.web".to_string(),
        };
        assert_eq!(
            sign(&message, &other, "sip:pbx", "REGISTER", "pw").err(),
            Some(Violation::Auth)
        );
        // Senza `Authorization` non c'è niente da firmare.
        let bare = message.replace(&format!("Authorization: Digest {GOOD}\r\n"), "");
        assert_eq!(
            sign(&bare, &own(), "sip:pbx", "REGISTER", "pw").err(),
            Some(Violation::Auth)
        );
    }

    #[test]
    fn sign_keeps_length() {
        let body = "v=0\r\no=- 1 1 IN IP4 127.0.0.1\r\n";
        let message = register(GOOD, body);
        let password = "Abcdefghijklmnopqrstuvwxyz012345";
        let signed = sign(&message, &own(), "sip:pbx", "REGISTER", password).unwrap();
        assert_eq!(signed.len(), message.len());
        assert!(signed.ends_with(&format!("Content-Length: {}\r\n\r\n{body}", body.len())));
        let ha1 = hex(format!("{OWN}:asterisk:{password}").as_bytes());
        let ha2 = hex(b"REGISTER:sip:pbx");
        let expected = hex(format!("{ha1}:1734-abc:00000001:c0ffee:auth:{ha2}").as_bytes());
        assert_eq!(
            signed,
            message.replace("0123456789abcdef0123456789abcdef", &expected)
        );
        // `Proxy-Authorization` allo stesso modo; `opaque` resta.
        let proxied = message.replace("Authorization:", "Proxy-Authorization:");
        let signed = sign(&proxied, &own(), "sip:pbx", "REGISTER", password).unwrap();
        assert!(signed.contains(&format!("response=\"{expected}\"")));
        assert!(signed.contains("opaque=\"op/aq\""));
    }
}
