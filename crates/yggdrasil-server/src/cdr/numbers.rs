//! Numeri del tenant per il registro chiamate e le registrazioni delle
//! sale: interni veri, code e numeri propri (code, DID delle rotte in
//! entrata, CallerID di rotte, trunk e interni), confrontati anche in forma
//! E.164 col paese predefinito del tenant. Una sola lettura per chiamata (o
//! sala) conclusa; nessuna cache.

use std::collections::{HashMap, HashSet};

use mongodb::Database;
use yggdrasil_telephony::TelephonyError;
use yggdrasil_telephony::cdr::number::{NormalizedNumber, normalize};
use yggdrasil_telephony::cdr::record::{Party, PartyKind};
use yggdrasil_telephony::extension::list_extensions;
use yggdrasil_telephony::queue::list_queues;
use yggdrasil_telephony::route::{list_inbound_routes, list_outbound_routes};
use yggdrasil_telephony::settings::get_settings;
use yggdrasil_telephony::trunk::list_trunks;

/// Numeri del tenant letti dal suo database.
#[derive(Debug, Clone, Default)]
pub struct TenantNumbers {
    /// Interni veri: numero → nome mostrato.
    pub names: HashMap<String, String>,
    /// Code: numero → nome mostrato.
    pub queue_names: HashMap<String, String>,
    /// Paese predefinito del tenant.
    pub country: String,
    /// Numeri propri, grezzi e in forma E.164.
    own: HashSet<String>,
}

impl TenantNumbers {
    /// Legge interni, impostazioni, code, rotte e trunk del tenant.
    pub async fn load(db: &Database) -> Result<TenantNumbers, TelephonyError> {
        let (extensions, settings, queues, inbound_routes, outbound_routes, trunks) = tokio::try_join!(
            list_extensions(db),
            get_settings(db),
            list_queues(db),
            list_inbound_routes(db),
            list_outbound_routes(db),
            list_trunks(db),
        )?;
        let country = settings.default_country;
        let mut own: HashSet<String> = HashSet::new();
        let own_numbers = queues
            .iter()
            .map(|q| q.number.as_str())
            .chain(
                inbound_routes
                    .iter()
                    .map(|r| r.did.as_str())
                    .filter(|did| *did != "any"),
            )
            .chain(
                outbound_routes
                    .iter()
                    .filter_map(|r| r.caller_id.as_deref()),
            )
            .chain(trunks.iter().filter_map(|t| t.caller_id.as_deref()))
            .chain(
                extensions
                    .iter()
                    .filter_map(|e| e.outbound_caller_id.as_deref()),
            );
        for number in own_numbers {
            own.insert(number.to_string());
            if let Some(e164) = normalize(number, &country).e164 {
                own.insert(e164);
            }
        }
        let names = extensions
            .into_iter()
            .map(|e| (e.number, e.display_name))
            .collect();
        let queue_names = queues
            .into_iter()
            .map(|q| (q.number, q.display_name))
            .collect();
        Ok(TenantNumbers {
            names,
            queue_names,
            country,
            own,
        })
    }

    /// `true` per un interno vero del tenant.
    pub fn is_extension(&self, number: &str) -> bool {
        self.names.contains_key(number)
    }

    /// `true` per un numero proprio del tenant, anche in forma E.164.
    pub fn is_own(&self, number: &str) -> bool {
        self.own.contains(number)
            || normalize(number, &self.country)
                .e164
                .is_some_and(|e164| self.own.contains(&e164))
    }

    /// Parte esterna, normalizzata col paese del tenant.
    pub fn external(&self, number: &str, name: &str) -> Party {
        party_external(normalize(number, &self.country), non_empty(name))
    }

    /// Interno del tenant, col suo nome se è un interno vero.
    pub fn extension(&self, number: &str) -> Party {
        Party {
            kind: PartyKind::Extension,
            number: number.to_string(),
            name: self.names.get(number).cloned(),
            e164: None,
            country: None,
            contact: None,
        }
    }

    /// Numero proprio del tenant.
    pub fn tenant_number(&self, number: &str, name: &str) -> Party {
        Party {
            kind: PartyKind::TenantNumber,
            number: number.to_string(),
            name: non_empty(name),
            e164: None,
            country: None,
            contact: None,
        }
    }

    /// Natura di una parte dagli interni veri del tenant, non dalla
    /// direzione: un numero fuori dagli interni non è mai un interno; un
    /// numero che non è del tenant è esterno.
    pub fn classify(&self, number: &str, name: &str) -> Party {
        if self.is_extension(number) {
            self.extension(number)
        } else if self.is_own(number) {
            self.tenant_number(number, name)
        } else {
            self.external(number, name)
        }
    }
}

fn non_empty(text: &str) -> Option<String> {
    (!text.is_empty()).then(|| text.to_string())
}

fn party_external(number: NormalizedNumber, name: Option<String>) -> Party {
    Party {
        kind: PartyKind::External,
        number: number.raw,
        name,
        e164: number.e164,
        country: number.country,
        contact: None,
    }
}

/// Aggiunge `value` se non è vuoto e non c'è già.
pub(crate) fn push_unique(list: &mut Vec<String>, value: &str) {
    if !value.is_empty() && !list.iter().any(|existing| existing == value) {
        list.push(value.to_string());
    }
}
