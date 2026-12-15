//! Famiglie e chiavi AstDB di Yggdrasil in un posto solo: dialplan generato
//! e server le costruiscono da qui.
//!
//! Tutte stanno sotto `ygg/{slug}/…` (vedi il client in `yggdrasil-ari`,
//! che rifiuta famiglie fuori da `ygg/`). Una chiave è `{famiglia}/{chiave}`.

/// Radice delle famiglie AstDB di Yggdrasil.
pub const ROOT: &str = "ygg";

/// Famiglia `ygg/{slug}/{name}`.
pub fn family(slug: &str, name: &str) -> String {
    format!("{ROOT}/{slug}/{name}")
}

/// Chiave `{family}/{key}`.
pub fn key(family: &str, key: &str) -> String {
    format!("{family}/{key}")
}

/// `ygg/{slug}/at`: interno → postazione che occupa.
pub fn family_at(slug: &str) -> String {
    family(slug, "at")
}

/// `ygg/{slug}/hotdesk`: postazione → interno che la occupa.
pub fn family_hotdesk(slug: &str) -> String {
    family(slug, "hotdesk")
}

/// `ygg/{slug}/dnd`: non disturbare dell'interno (`1` attivo, `0` spento).
pub fn family_dnd(slug: &str) -> String {
    family(slug, "dnd")
}

/// `ygg/{slug}/followme`: follow-me dell'interno (`1` attivo, `0` spento).
pub fn family_followme(slug: &str) -> String {
    family(slug, "followme")
}

/// `ygg/{slug}/secretary`: filtro segreteria dell'interno (`1` attivo).
pub fn family_secretary(slug: &str) -> String {
    family(slug, "secretary")
}

/// `ygg/{slug}/rg`: ultimo membro che ha risposto nel ring group (strategia
/// `memory`).
pub fn family_rg(slug: &str) -> String {
    family(slug, "rg")
}

/// `ygg/{slug}/qpause/{queue}`: pausa degli operatori della coda.
pub fn family_qpause(slug: &str, queue: &str) -> String {
    format!("{}/{queue}", family(slug, "qpause"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn families_and_keys() {
        assert_eq!(family_at("acme"), "ygg/acme/at");
        assert_eq!(family_hotdesk("acme"), "ygg/acme/hotdesk");
        assert_eq!(family_dnd("acme"), "ygg/acme/dnd");
        assert_eq!(family_followme("acme"), "ygg/acme/followme");
        assert_eq!(family_secretary("acme"), "ygg/acme/secretary");
        assert_eq!(family_rg("acme"), "ygg/acme/rg");
        assert_eq!(family_qpause("acme", "500"), "ygg/acme/qpause/500");
        assert_eq!(key(&family_at("acme"), "101"), "ygg/acme/at/101");
    }
}
