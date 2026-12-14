//! Modello delle chiamate attive osservate via ARI ([`crate::run_events`]).
//!
//! Lo stato è per canale: una chiamata fra due interni sono due canali
//! (`PJSIP/acme-100-…` e `PJSIP/acme-101-…`). Il tenant non è nel modello:
//! chi legge lo stato lo ricava dal nome del canale con [`tenant_of`] e
//! l'elenco aggiornato dei tenant.

use serde::{Deserialize, Serialize};

use crate::client::{AriChannel, CallerId};

/// Un canale attivo.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActiveCall {
    /// Id ARI del canale (`1697530000.1`).
    pub channel_id: String,
    /// Nome del canale (`PJSIP/acme-100-00000001`), da cui [`tenant_of`].
    pub name: String,
    /// Endpoint del canale (`acme-100`): il nome senza tecnologia e senza il
    /// suffisso univoco finale.
    pub endpoint: String,
    /// Numero del chiamante (o il nome, se il numero manca).
    pub caller: String,
    /// Numero della linea connessa (o il nome, se il numero manca).
    pub connected: String,
    /// Stato ARI del canale (`Down`, `Ring`, `Ringing`, `Up`, ...).
    pub state: String,
    /// Creazione del canale, in secondi Unix.
    pub since_unix: i64,
}

/// Stato delle chiamate attive pubblicato sul canale `watch`.
/// `Unavailable` (ARI non raggiungibile) è distinto da una lista vuota.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(tag = "status", content = "calls", rename_all = "snake_case")]
pub enum ActiveCalls {
    #[default]
    Unavailable,
    Known(Vec<ActiveCall>),
}

impl ActiveCall {
    pub(crate) fn from_channel(channel: &AriChannel) -> Self {
        Self {
            channel_id: channel.id.clone(),
            name: channel.name.clone(),
            endpoint: endpoint_of(&channel.name),
            caller: display(&channel.caller),
            connected: display(&channel.connected),
            state: channel.state.clone(),
            since_unix: parse_ari_time(&channel.creationtime).unwrap_or_else(now_unix),
        }
    }
}

/// Tenant di un canale `PJSIP/{slug}-{identificatore}-{id del canale}`.
/// L'endpoint è la parte fra `PJSIP/` e l'ultimo `-`; lo slug è la parte
/// dell'endpoint prima del suo ultimo `-`, perché gli identificatori di
/// interni e trunk non contengono trattini mentre gli slug sì. Lo slug va
/// accettato solo se è uno di quelli noti. Non il prefisso più lungo: con i
/// tenant `acme` e `acme-100` il canale `PJSIP/acme-100-00000001` è
/// dell'interno 100 di `acme`. `None` per gli altri canali (non PJSIP o di
/// endpoint senza tenant), visibili solo alla piattaforma.
pub fn tenant_of(channel_name: &str, known_tenants: &[String]) -> Option<String> {
    let rest = channel_name.strip_prefix("PJSIP/")?;
    let (endpoint, _channel_id) = rest.rsplit_once('-')?;
    let (slug, _identifier) = split_endpoint(endpoint)?;
    known_tenants
        .iter()
        .find(|known| known.as_str() == slug)
        .cloned()
}

/// Nome di endpoint `{slug}-{identificatore}` diviso all'ultimo `-`.
fn split_endpoint(endpoint: &str) -> Option<(&str, &str)> {
    endpoint.rsplit_once('-')
}

/// Identificatore (interno o trunk) di un endpoint `{slug}-{identificatore}`
/// (`resource` di ARI) se è del tenant `tenant`: stessa regola di
/// [`tenant_of`], con lo slug uguale esattamente a `tenant`. `None` per gli
/// endpoint di altri tenant (anche con uno slug che inizia come `tenant`) o
/// senza trattino.
pub fn endpoint_identifier<'a>(endpoint: &'a str, tenant: &str) -> Option<&'a str> {
    let (slug, identifier) = split_endpoint(endpoint)?;
    (slug == tenant).then_some(identifier)
}

/// Identificatore (interno, trunk o browser) di un endpoint
/// `{slug}-{identificatore}` senza controllare lo slug: `acme-100` → `100`,
/// `acme-166.web` → `166.web`; senza `-` l'endpoint intero. Per il numero
/// dell'interno passare poi da [`device_of`].
pub fn identifier_of(endpoint: &str) -> &str {
    split_endpoint(endpoint).map_or(endpoint, |(_, identifier)| identifier)
}

/// Suffisso del dispositivo WebRTC (telefono nel browser) dell'interno:
/// endpoint, auth, aor e utente SIP `{slug}-{numero}.web` (spec 12 §10.1).
/// Il `.` non è ammesso negli identificatori né negli slug: nessun interno o
/// trunk può finire così, e `rsplit_once('-')` divide come per il telefono
/// (`PJSIP/acme-166.web-0000001a` → endpoint `acme-166.web` → identificatore
/// `166.web`). Provato su Asterisk 22.11 nel Task 1 del pezzo 12a
/// (`docs/progress/tasks/2026-12-14-prova-webrtc.md`).
pub const WEB_DEVICE_SUFFIX: &str = ".web";

/// Dispositivo dell'interno da cui viene un identificatore di endpoint.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Device {
    /// Telefono (o qualunque endpoint che non è il browser, trunk compresi).
    Phone,
    /// Telefono nel browser (endpoint `{slug}-{numero}.web`).
    Browser,
}

/// Numero dell'interno e dispositivo di un identificatore di endpoint (la
/// parte dopo lo slug, come la dà [`endpoint_identifier`]): `"166.web"` →
/// `("166", Browser)`, `"166"` → `("166", Phone)`. Toglie solo l'ultimo
/// suffisso (`"166.web.web"` → `("166.web", Browser)`) e mai fino a lasciare
/// un numero vuoto (`".web"` → `(".web", Phone)`); i trunk restano come sono.
pub fn device_of(identifier: &str) -> (&str, Device) {
    match identifier.strip_suffix(WEB_DEVICE_SUFFIX) {
        Some(number) if !number.is_empty() => (number, Device::Browser),
        _ => (identifier, Device::Phone),
    }
}

/// Nome dell'endpoint del browser dell'interno `number` del tenant `slug`:
/// `{slug}-{number}.web`.
pub fn web_endpoint(slug: &str, number: &str) -> String {
    format!("{slug}-{number}{WEB_DEVICE_SUFFIX}")
}

/// Endpoint di un canale, la parte fra la tecnologia e l'ultimo `-`:
/// `PJSIP/acme-100-00000001` → `acme-100`, `PJSIP/acme-166.web-0000001a` →
/// `acme-166.web`. Senza `/` divide il nome intero (`acme-100-00000001` →
/// `acme-100`); senza `-` lo restituisce com'è.
pub fn endpoint_of(channel_name: &str) -> String {
    let rest = channel_name
        .split_once('/')
        .map_or(channel_name, |(_, rest)| rest);
    rest.rsplit_once('-')
        .map_or(rest, |(endpoint, _)| endpoint)
        .to_string()
}

fn display(id: &CallerId) -> String {
    if id.number.is_empty() {
        id.name.clone()
    } else {
        id.number.clone()
    }
}

fn now_unix() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
}

/// Istante ARI (`2026-10-17T10:00:00.000+0200`; frazione facoltativa,
/// fuso `±HHMM`, `±HH:MM` o `Z`) in secondi Unix.
fn parse_ari_time(s: &str) -> Option<i64> {
    parse_ari_time_ms(s).map(|ms| ms.div_euclid(1000))
}

/// Istante ARI (stesso formato di `parse_ari_time`) in millisecondi Unix:
/// la frazione (se c'è) diventa i millisecondi, troncata oltre la terza
/// cifra. Pubblica per il collettore del registro chiamate
/// (`creationtime` dei canali dell'istantanea).
pub fn parse_ari_time_ms(s: &str) -> Option<i64> {
    let num = |a: usize, b: usize| -> Option<i64> {
        let t = s.get(a..b)?;
        if t.is_empty() || !t.bytes().all(|c| c.is_ascii_digit()) {
            return None;
        }
        t.parse().ok()
    };
    let sep = |i: usize, c: u8| s.as_bytes().get(i) == Some(&c);
    if !(sep(4, b'-') && sep(7, b'-') && sep(10, b'T') && sep(13, b':') && sep(16, b':')) {
        return None;
    }
    let (year, month, day) = (num(0, 4)?, num(5, 7)?, num(8, 10)?);
    let (hour, minute, second) = (num(11, 13)?, num(14, 16)?, num(17, 19)?);
    if !(1..=12).contains(&month)
        || !(1..=31).contains(&day)
        || hour > 23
        || minute > 59
        || second > 60
    {
        return None;
    }

    let mut rest = s.get(19..)?;
    let mut millis = 0;
    if let Some(fraction) = rest.strip_prefix('.') {
        let digits = fraction.bytes().take_while(u8::is_ascii_digit).count();
        if digits == 0 {
            return None;
        }
        for (i, c) in fraction.bytes().take(digits.min(3)).enumerate() {
            millis += i64::from(c - b'0') * 10_i64.pow(2 - i as u32);
        }
        rest = fraction.get(digits..)?;
    }
    let offset_seconds = match rest {
        "Z" => 0,
        _ => {
            let sign = match rest.as_bytes().first() {
                Some(b'+') => 1,
                Some(b'-') => -1,
                _ => return None,
            };
            let hhmm = rest.get(1..)?.replace(':', "");
            if hhmm.len() != 4 || !hhmm.bytes().all(|c| c.is_ascii_digit()) {
                return None;
            }
            let hours: i64 = hhmm.get(..2)?.parse().ok()?;
            let minutes: i64 = hhmm.get(2..)?.parse().ok()?;
            sign * (hours * 3600 + minutes * 60)
        }
    };

    let days = days_from_civil(year, month, day);
    let seconds = days * 86_400 + hour * 3600 + minute * 60 + second - offset_seconds;
    Some(seconds * 1000 + millis)
}

/// Giorni dal 1970-01-01 (algoritmo `days_from_civil` di H. Hinnant).
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

#[cfg(test)]
mod tests {
    use super::*;

    fn slugs(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn tenant_of_with_slugs_that_contain_dashes() {
        let known = slugs(&["a", "a-b"]);
        assert_eq!(tenant_of("PJSIP/a-b-100-0001", &known), Some("a-b".into()));
        assert_eq!(tenant_of("PJSIP/a-100-0001", &known), Some("a".into()));
    }

    /// Fix I1 (review finale): il prefisso più lungo sbagliava quando uno
    /// slug coincide con `{altro slug}-{identificatore}`. Lo slug è ciò che
    /// precede l'ultimo `-` dell'endpoint (gli identificatori non hanno
    /// trattini).
    #[test]
    fn tenant_of_uses_the_endpoint_not_the_longest_prefix() {
        // Interno 100 di acme accanto al tenant `acme-100`.
        let known = slugs(&["acme", "acme-100"]);
        assert_eq!(
            tenant_of("PJSIP/acme-100-00000001", &known),
            Some("acme".into())
        );
        assert_eq!(
            tenant_of("PJSIP/acme-100-100-00000002", &known),
            Some("acme-100".into())
        );
        // Trunk `two` di acme accanto al tenant `acme-two`.
        let known = slugs(&["acme", "acme-two"]);
        assert_eq!(
            tenant_of("PJSIP/acme-two-00000003", &known),
            Some("acme".into())
        );
        assert_eq!(
            tenant_of("PJSIP/acme-two-100-00000004", &known),
            Some("acme-two".into())
        );
    }

    #[test]
    fn tenant_of_requires_dash_after_slug() {
        assert_eq!(tenant_of("PJSIP/acmex-100-0001", &slugs(&["acme"])), None);
        assert_eq!(tenant_of("PJSIP/acme", &slugs(&["acme"])), None);
    }

    #[test]
    fn tenant_of_ignores_non_pjsip_and_unknown() {
        let known = slugs(&["acme"]);
        assert_eq!(tenant_of("Local/acme-100@ctx-0001;1", &known), None);
        assert_eq!(tenant_of("PJSIP/beta-100-0001", &known), None);
        assert_eq!(tenant_of("PJSIP/acme-100-0001", &[]), None);
    }

    #[test]
    fn endpoint_strips_technology_and_unique_suffix() {
        assert_eq!(endpoint_of("PJSIP/acme-100-00000001"), "acme-100");
        assert_eq!(endpoint_of("PJSIP/a-b-100-0001"), "a-b-100");
        assert_eq!(endpoint_of("strano"), "strano");
        // Senza tecnologia (il resto dopo `PJSIP/`): stessa divisione.
        assert_eq!(endpoint_of("acme-166.web-0000001a"), "acme-166.web");
    }

    #[test]
    fn identifier_of_cases() {
        assert_eq!(identifier_of("acme-100"), "100");
        assert_eq!(identifier_of("my-co-166.web"), "166.web");
        assert_eq!(identifier_of("acme-trunk_1"), "trunk_1");
        assert_eq!(identifier_of("senza"), "senza");
    }

    #[test]
    fn parse_ari_time_handles_offsets_and_fraction() {
        // 2026-10-17T08:00:00Z
        let utc = 1_792_224_000;
        assert_eq!(parse_ari_time("2026-10-17T10:00:00.000+0200"), Some(utc));
        assert_eq!(parse_ari_time("2026-10-17T08:00:00Z"), Some(utc));
        assert_eq!(parse_ari_time("2026-10-17T03:30:00-04:30"), Some(utc));
        assert_eq!(parse_ari_time("1970-01-01T00:00:00.5+0000"), Some(0));
        assert_eq!(
            parse_ari_time("2024-02-29T00:00:00+0000"),
            Some(1_709_164_800)
        );
    }

    #[test]
    fn parse_ari_time_rejects_malformed() {
        for bad in [
            "",
            "2026-10-17",
            "2026-13-17T10:00:00+0200",
            "2026-10-17T10:00:00",
            "2026-10-17T10:00:00.+0200",
            "2026-10-17T10:00:00+02",
            "2026-10-17 10:00:00+0200",
            "2026-10-17T10:00:00+0200x",
            "2026-10-17T1à:00:00+0200",
        ] {
            assert_eq!(parse_ari_time(bad), None, "{bad}");
        }
    }

    #[test]
    fn active_calls_serialize_with_status_tag() {
        let unavailable = serde_json::to_value(ActiveCalls::Unavailable).unwrap();
        assert_eq!(unavailable, serde_json::json!({ "status": "unavailable" }));
        let known = serde_json::to_value(ActiveCalls::Known(vec![])).unwrap();
        assert_eq!(known, serde_json::json!({ "status": "known", "calls": [] }));
    }

    #[test]
    fn device_of_cases() {
        assert_eq!(WEB_DEVICE_SUFFIX, ".web");
        assert_eq!(device_of("166"), ("166", Device::Phone));
        assert_eq!(device_of("166.web"), ("166", Device::Browser));
        // Trunk: invariato.
        let trunk = endpoint_identifier("acme-trunk_1", "acme").unwrap();
        assert_eq!(device_of(trunk), ("trunk_1", Device::Phone));
        // Slug con trattini: l'identificatore viene da `endpoint_identifier`.
        let browser = endpoint_identifier("my-co-166.web", "my-co").unwrap();
        assert_eq!(browser, "166.web");
        assert_eq!(device_of(browser), ("166", Device::Browser));
        // Solo l'ultimo suffisso.
        assert_eq!(device_of("166.web.web"), ("166.web", Device::Browser));
        // Il numero sarebbe vuoto: non è un browser.
        assert_eq!(device_of(".web"), (".web", Device::Phone));
        assert_eq!(device_of(""), ("", Device::Phone));
    }

    #[test]
    fn web_endpoint_format() {
        assert_eq!(web_endpoint("acme", "166"), "acme-166.web");
        assert_eq!(web_endpoint("my-co", "2001"), "my-co-2001.web");
        // Il canale del browser torna al numero con le funzioni di sempre.
        let channel = format!("PJSIP/{}-0000001a", web_endpoint("acme", "166"));
        assert_eq!(endpoint_of(&channel), "acme-166.web");
        assert_eq!(
            tenant_of(&channel, &slugs(&["acme"])),
            Some("acme".to_string())
        );
        let identifier = endpoint_identifier("acme-166.web", "acme").unwrap();
        assert_eq!(device_of(identifier), ("166", Device::Browser));
    }
}
