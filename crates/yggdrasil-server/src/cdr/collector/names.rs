//! Parser dei nomi di canali e context usati dal collettore: gambe `Local`,
//! gambe del server, cellulare, subroutine e rotte. Funzioni pure.

use yggdrasil_ari::{AriChannel, device_of, endpoint_of, identifier_of};

use super::{C2C_RING_APP, COMMAND_APPS};

/// Oggetto di uno squillo: il numero composto (esterno) per un `Dial` verso
/// `…@{slug}-{trunk}`, altrimenti l'interno del peer senza slug (anche per
/// `{slug}-{interno}/{uri}`, un contatto di un interno con più telefoni).
pub(super) fn ring_subject(peer_name: &str, dialstring: &str) -> (String, bool) {
    let endpoint = endpoint_of(peer_name);
    // `{endpoint}/{uri}`: uno dei contatti di un interno con più telefoni
    // (il dialplan chiama `PJSIP/{endpoint}/{uri}` per ogni contatto). L'URI
    // contiene `@` ma non è un numero esterno.
    if dialstring
        .strip_prefix(endpoint.as_str())
        .is_some_and(|rest| rest.starts_with('/'))
    {
        return (identifier(&endpoint).to_string(), false);
    }
    match dialstring.split_once('@') {
        Some((number, _)) => {
            let number = number.rsplit_once('/').map_or(number, |(_, n)| n);
            (number.to_string(), true)
        }
        None => (identifier(&endpoint_of(peer_name)).to_string(), false),
    }
}

/// `acme-100` → `100`: gli identificatori non contengono `-`. Il browser di
/// un interno è l'interno (`acme-166.web` → `166`, spec 12 §10.2): i suoi
/// squilli, risposte e trasferimenti sono quelli dell'interno.
pub(super) fn identifier(endpoint: &str) -> &str {
    device_of(identifier_of(endpoint)).0
}

/// Gamba di un canale `Local`: `Local/{exten}@{context}-{seq};{n}` →
/// (`Local/{exten}@{context}-{seq}`, `n`).
pub(super) fn local_leg(name: &str) -> Option<(&str, &str)> {
    name.rsplit_once(';')
        .filter(|(base, leg)| base.starts_with("Local/") && matches!(*leg, "1" | "2"))
}

/// Le due gambe (diverse) dello stesso canale `Local`.
pub(super) fn local_siblings(a: &str, b: &str) -> bool {
    match (local_leg(a), local_leg(b)) {
        (Some((base_a, leg_a)), Some((base_b, leg_b))) => base_a == base_b && leg_a != leg_b,
        _ => false,
    }
}

/// Ultimo pezzo del context di un canale `Local` di un tenant:
/// `Local/m1@tenant-acme-rg_vendite-00000001;1` → `rg_vendite`. Un context
/// accorciato da `context_name` finisce con `-` e 20 cifre esadecimali: conta
/// il pezzo prima, che comincia ancora con il tipo.
pub(super) fn local_app_context(name: &str) -> Option<&str> {
    let rest = local_leg(name)
        .and_then(|(base, _)| base.split_once('@'))
        .and_then(|(_, context)| context.rsplit_once('-'))
        .and_then(|(context, _)| context.strip_prefix("tenant-"))?;
    let (head, last) = rest.rsplit_once('-')?;
    let is_hash = last.len() == 20 && last.bytes().all(|byte| byte.is_ascii_hexdigit());
    if is_hash {
        head.rsplit_once('-').map(|(_, app)| app)
    } else {
        Some(last)
    }
}

/// Gamba interna di ring group, follow-me, uscita esterna, operatore di coda,
/// ritorno a chi ha parcheggiato, segretaria del filtro, gamba del server
/// delle chiamate in Stasis o dei comandi sulle chiamate: non è uno squillo.
pub(super) fn is_app_leg(name: &str) -> bool {
    local_app_context(name).is_some_and(|app| {
        app.starts_with("rg_")
            || app.starts_with("fm_")
            || app.starts_with("sf_")
            || matches!(app, "ext_out" | "sys_agent" | "sys_svcring" | "sys_dleg")
    }) || is_c2c_ring_leg(name)
        || is_command_leg(name)
}

/// Una delle due gambe `Local/{uniqueid}@tenant-{slug}-sys_dleg` con cui il
/// server (`yggdrasil-calls`) chiama i destinatari di un `Dial()`.
pub(super) fn is_server_leg(name: &str) -> bool {
    local_app_context(name) == Some("sys_dleg")
}

/// Id del canale di chi chiama di una gamba del server: l'exten della gamba
/// è il suo `uniqueid`.
pub(super) fn server_leg_caller(name: &str) -> Option<&str> {
    local_leg(name)
        .filter(|_| is_server_leg(name))
        .and_then(|(base, _)| base.strip_prefix("Local/"))
        .and_then(|rest| rest.split_once('@'))
        .map(|(exten, _)| exten)
        .filter(|exten| !exten.is_empty())
}

/// Slug del tenant della gamba del server: `Local/…@tenant-{slug}-sys_dleg-…`
/// (anche con il context accorciato da `context_name`, se `-sys_dleg` è
/// rimasto intero).
pub(super) fn server_leg_slug(name: &str) -> Option<&str> {
    let context = local_leg(name)
        .and_then(|(base, _)| base.split_once('@'))
        .and_then(|(_, context)| context.rsplit_once('-'))
        .and_then(|(context, _)| context.strip_prefix("tenant-"))?;
    let context = match context.rsplit_once('-') {
        Some((head, last))
            if last.len() == 20 && last.bytes().all(|byte| byte.is_ascii_hexdigit()) =>
        {
            head
        }
        _ => context,
    };
    context
        .strip_suffix("-sys_dleg")
        .filter(|slug| !slug.is_empty())
}

/// Interno composto da `YGG_SC_ORIGIN` (`<context>,<exten>`) per la gamba
/// del server `leg`: l'exten, di sole cifre, di un context dello stesso
/// tenant della gamba, come [`dialed_extension`]. Il context è
/// `tenant-{slug}` o `tenant-{slug}-{tipo}…`, con il tipo che contiene `_`
/// (gli slug non ne hanno): `tenant-acme-due` non è un context di `acme`.
pub(super) fn origin_extension(value: &str, leg: &str) -> Option<String> {
    let (context, exten) = value.rsplit_once(',')?;
    let slug = server_leg_slug(leg)?;
    let same_tenant = context
        .strip_prefix("tenant-")
        .and_then(|rest| rest.strip_prefix(slug))
        .is_some_and(|rest| {
            rest.is_empty()
                || rest
                    .strip_prefix('-')
                    .and_then(|kind| kind.split('-').next())
                    .is_some_and(|kind| kind.contains('_'))
        });
    (same_tenant && !exten.is_empty() && exten.chars().all(|c| c.is_ascii_digit()))
        .then(|| exten.to_string())
}

/// Exten di un canale `Local`: `Local/{exten}@…;n` → `exten`.
pub(super) fn local_exten(name: &str) -> Option<&str> {
    local_leg(name)
        .and_then(|(base, _)| base.strip_prefix("Local/"))
        .and_then(|rest| rest.split_once('@'))
        .map(|(exten, _)| exten)
        .filter(|exten| !exten.is_empty())
}

/// Una delle due gambe d'anello del click-to-call
/// `Local/{A}@tenant-{slug}-sys_c2cring-…;n`.
pub(super) fn is_c2c_ring_leg(name: &str) -> bool {
    local_app_context(name) == Some(C2C_RING_APP)
}

/// Interno `A` della gamba d'anello del click-to-call (l'exten, di sole
/// cifre).
pub(super) fn c2c_extension(name: &str) -> Option<&str> {
    local_exten(name)
        .filter(|_| is_c2c_ring_leg(name))
        .filter(|exten| exten.chars().all(|c| c.is_ascii_digit()))
}

/// Una delle due gambe dei comandi del server verso `sys_cmd_{n}`,
/// `sys_cmdtr_{n}` o `sys_cmdas_{n}` (consultazione, gamba verso `D` del
/// click-to-call).
pub(super) fn is_command_leg(name: &str) -> bool {
    local_app_context(name).is_some_and(|app| {
        COMMAND_APPS
            .iter()
            .any(|prefix| app.strip_prefix(prefix).is_some_and(|n| !n.is_empty()))
    })
}

/// Gamba del context delle uscite esterne.
pub(super) fn is_external_leg(name: &str) -> bool {
    local_app_context(name) == Some("ext_out")
}

/// Interno proprietario della gamba del canale `Local` verso il cellulare
/// (`Local/{numero}@tenant-{slug}-mob_{interno}-{seq};{n}`).
pub(super) fn mobile_owner(name: &str) -> Option<String> {
    local_leg(name)
        .and_then(|(base, _)| base.split_once('@'))
        .and_then(|(_, context)| context.rsplit_once('-'))
        .and_then(|(context, _)| context.strip_prefix("tenant-"))
        .and_then(|rest| rest.rsplit_once("-mob_"))
        .filter(|(slug, extension)| !slug.is_empty() && !extension.is_empty())
        .map(|(_, extension)| extension.to_string())
}

/// Una delle due gambe del canale `Local` verso il cellulare.
pub(super) fn is_mobile_leg(name: &str) -> bool {
    mobile_owner(name).is_some()
}

/// La gamba `;2` del cellulare: quella che esegue il dialplan.
pub(super) fn is_mobile_second_leg(name: &str) -> bool {
    is_mobile_leg(name) && local_leg(name).is_some_and(|(_, leg)| leg == "2")
}

/// Interno chiamato con un `Dial` del dialplan di un tenant (non da una
/// coda né da una rotta in entrata): l'exten, di sole cifre, del chiamante.
pub(super) fn dialed_extension(caller: Option<&AriChannel>) -> Option<String> {
    caller
        .and_then(|c| c.dialplan.as_ref())
        .filter(|d| {
            d.app_name == "Dial"
                && d.context.starts_with("tenant-")
                && !d.exten.is_empty()
                && d.exten.chars().all(|c| c.is_ascii_digit())
        })
        .map(|d| d.exten.clone())
}

/// Context `tenant-{slug}-sys_dial` della subroutine che sostituisce ogni
/// `Dial()` del tenant.
pub(super) fn is_dial_subroutine(context: &str) -> bool {
    context
        .strip_prefix("tenant-")
        .and_then(|rest| rest.strip_suffix("-sys_dial"))
        .is_some_and(|slug| !slug.is_empty())
}

/// `LOCAL(ARG4)` e `LOCAL(ARG5)` di un `Gosub`: 4 o 5.
pub(super) fn gosub_origin_arg(variable: &str) -> Option<u8> {
    match variable {
        "LOCAL(ARG4)" => Some(4),
        "LOCAL(ARG5)" => Some(5),
        _ => None,
    }
}

/// Context `tenant-{slug}-out_{priorità}` di una rotta in uscita.
pub(super) fn is_outbound_route_context(context: &str) -> bool {
    context.strip_prefix("tenant-").is_some_and(|rest| {
        rest.rsplit_once("-out_").is_some_and(|(slug, priority)| {
            !slug.is_empty() && !priority.is_empty() && priority.chars().all(|c| c.is_ascii_digit())
        })
    })
}

/// Solo cifre e `+`, come `${FILTER(0-9+,…)}` del dialplan.
pub(super) fn filter_did(exten: &str) -> String {
    exten
        .chars()
        .filter(|c| c.is_ascii_digit() || *c == '+')
        .collect()
}
