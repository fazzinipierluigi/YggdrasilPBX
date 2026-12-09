//! Stato degli interni (spec §6.4), puro: registrazione dagli endpoint PJSIP
//! (`GET /ari/endpoints/PJSIP` ed `EndpointStateChange`, che arriva anche da
//! `PeerStatusChange` e `ContactStatusChange`: alla REGISTER Asterisk 22.11
//! manda solo questi due) e attività dai canali attivi dell'endpoint `{slug}-{n}` (`ActiveCall.endpoint`), con la
//! regola con cui Asterisk calcola il device dei suoi hint.
//!
//! Ogni metodo di [`ExtensionTracker`] restituisce solo i cambiamenti di
//! `registered`, `status` o `ringing`, come coppie (tenant, dato): chi lo usa
//! li pubblica come `extension.state`.

use std::collections::{BTreeMap, HashMap, HashSet};

use yggdrasil_ari::{ActiveCalls, AriEndpoint, endpoint_identifier};

use super::model::{ExtensionStateData, ExtensionStatus};

/// `(busy, ringing)` dagli stati ARI dei canali di un endpoint: `Ringing` →
/// squilla; `Down` e `Rsrvd` ignorati (come `NOT_INUSE`); ogni altro stato
/// (`Ring`, `Up`, `Busy`, `Dialing`, …) → occupato.
pub fn activity<'a>(channel_states: impl IntoIterator<Item = &'a str>) -> (bool, bool) {
    let mut busy = false;
    let mut ringing = false;
    for state in channel_states {
        match state {
            "Ringing" => ringing = true,
            "Down" | "Rsrvd" => {}
            _ => busy = true,
        }
    }
    (busy, ringing)
}

/// Esito di [`ExtensionTracker::endpoint_changed`].
#[derive(Debug, Clone, PartialEq, Default)]
pub struct EndpointChange {
    /// Cambiamenti da pubblicare.
    pub changes: Vec<(String, ExtensionStateData)>,
    /// Tenant di un endpoint che ha la forma di un interno ma non è
    /// nell'elenco (o tenant mai caricato): va riletto l'elenco degli
    /// interni di questo tenant.
    pub unknown_tenant: Option<String>,
}

/// Stato degli interni di tutti i tenant.
#[derive(Debug, Default)]
pub struct ExtensionTracker {
    /// Interni per tenant e per numero, con l'ultimo stato calcolato.
    tenants: BTreeMap<String, BTreeMap<String, ExtensionStateData>>,
    /// Endpoint `{slug}-{n}` `online` per Asterisk.
    online: HashSet<String>,
    /// `(busy, ringing)` per endpoint `{slug}-{n}` con canali attivi.
    activity: HashMap<String, (bool, bool)>,
}

/// Tenant e numero di un endpoint `{slug}-{n}`, con lo slug fra quelli noti
/// (regola di [`endpoint_identifier`]: slug uguale, mai un prefisso). Solo
/// identificatori di sole cifre (gli interni): trunk e postazioni no.
fn extension_of<'a, 'b>(resource: &'b str, slugs: &'a [String]) -> Option<(&'a str, &'b str)> {
    slugs.iter().find_map(|slug| {
        endpoint_identifier(resource, slug)
            .filter(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
            .map(|n| (slug.as_str(), n))
    })
}

fn offline(number: &str, name: &str) -> ExtensionStateData {
    ExtensionStateData {
        extension: number.to_string(),
        name: name.to_string(),
        registered: false,
        status: ExtensionStatus::Offline,
        ringing: false,
    }
}

impl ExtensionTracker {
    /// Sostituisce l'elenco degli interni (numero, nome) di un tenant. Un
    /// interno nuovo parte da `offline` (escono solo le differenze da lì);
    /// uno tolto sparisce senza evento.
    pub fn set_extensions(
        &mut self,
        tenant: &str,
        extensions: Vec<(String, String)>,
    ) -> Vec<(String, ExtensionStateData)> {
        let old = self.tenants.remove(tenant).unwrap_or_default();
        let current = extensions
            .into_iter()
            .map(|(number, name)| {
                let mut data = old
                    .get(&number)
                    .cloned()
                    .unwrap_or_else(|| offline(&number, &name));
                data.name = name;
                (number, data)
            })
            .collect();
        self.tenants.insert(tenant.to_string(), current);
        self.refresh()
    }

    /// Sostituisce lo stato di registrazione di tutti gli endpoint
    /// (`GET /ari/endpoints/PJSIP`): un endpoint assente è non registrato.
    pub fn set_endpoints(
        &mut self,
        endpoints: &[AriEndpoint],
        slugs: &[String],
    ) -> Vec<(String, ExtensionStateData)> {
        self.online = endpoints
            .iter()
            .filter(|e| e.technology == "PJSIP" && e.state.as_deref() == Some("online"))
            .filter(|e| extension_of(&e.resource, slugs).is_some())
            .map(|e| e.resource.clone())
            .collect();
        self.refresh()
    }

    /// Un endpoint ha cambiato stato (`EndpointStateChange`, o
    /// `PeerStatusChange` e `ContactStatusChange` tradotti da `yggdrasil-ari`).
    pub fn endpoint_changed(&mut self, endpoint: &AriEndpoint, slugs: &[String]) -> EndpointChange {
        if endpoint.technology != "PJSIP" {
            return EndpointChange::default();
        }
        let Some((tenant, number)) = extension_of(&endpoint.resource, slugs) else {
            return EndpointChange::default();
        };
        if endpoint.state.as_deref() == Some("online") {
            self.online.insert(endpoint.resource.clone());
        } else {
            self.online.remove(&endpoint.resource);
        }
        let known = self
            .tenants
            .get(tenant)
            .is_some_and(|extensions| extensions.contains_key(number));
        EndpointChange {
            changes: self.refresh(),
            unknown_tenant: (!known).then(|| tenant.to_string()),
        }
    }

    /// Sostituisce i canali attivi. `Unavailable` (ARI non raggiungibile)
    /// non cambia nulla: lo stato si ricalcola quando i canali tornano noti.
    pub fn set_calls(
        &mut self,
        calls: &ActiveCalls,
        slugs: &[String],
    ) -> Vec<(String, ExtensionStateData)> {
        let ActiveCalls::Known(calls) = calls else {
            return Vec::new();
        };
        let mut states: HashMap<&str, Vec<&str>> = HashMap::new();
        for call in calls {
            if extension_of(&call.endpoint, slugs).is_some() {
                states
                    .entry(call.endpoint.as_str())
                    .or_default()
                    .push(call.state.as_str());
            }
        }
        self.activity = states
            .into_iter()
            .map(|(endpoint, states)| (endpoint.to_string(), activity(states)))
            .collect();
        self.refresh()
    }

    /// Stati degli interni di un tenant, per numero.
    pub fn states(&self, tenant: &str) -> Vec<ExtensionStateData> {
        self.tenants
            .get(tenant)
            .map(|extensions| extensions.values().cloned().collect())
            .unwrap_or_default()
    }

    /// Ricalcola ogni interno; restituisce quelli con `registered`, `status`
    /// o `ringing` cambiati.
    fn refresh(&mut self) -> Vec<(String, ExtensionStateData)> {
        let mut changes = Vec::new();
        for (tenant, extensions) in &mut self.tenants {
            for (number, data) in extensions.iter_mut() {
                let endpoint = format!("{tenant}-{number}");
                let registered = self.online.contains(&endpoint);
                let (busy, ringing) = self.activity.get(&endpoint).copied().unwrap_or_default();
                let status = if busy {
                    ExtensionStatus::Busy
                } else if ringing {
                    ExtensionStatus::Ringing
                } else if registered {
                    ExtensionStatus::Idle
                } else {
                    ExtensionStatus::Offline
                };
                if (data.registered, data.status, data.ringing) != (registered, status, ringing) {
                    data.registered = registered;
                    data.status = status;
                    data.ringing = ringing;
                    changes.push((tenant.clone(), data.clone()));
                }
            }
        }
        changes
    }
}

#[cfg(test)]
mod tests {
    use yggdrasil_ari::ActiveCall;

    use super::*;

    fn slugs(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| (*s).to_string()).collect()
    }

    fn ep(resource: &str, state: &str) -> AriEndpoint {
        AriEndpoint {
            technology: "PJSIP".to_string(),
            resource: resource.to_string(),
            state: Some(state.to_string()),
        }
    }

    fn channel(endpoint: &str, state: &str, n: usize) -> ActiveCall {
        ActiveCall {
            channel_id: format!("1.{n}"),
            name: format!("PJSIP/{endpoint}-0000000{n}"),
            endpoint: endpoint.to_string(),
            caller: "100".to_string(),
            connected: "101".to_string(),
            state: state.to_string(),
            since_unix: 0,
        }
    }

    fn calls(list: &[(&str, &str)]) -> ActiveCalls {
        ActiveCalls::Known(
            list.iter()
                .enumerate()
                .map(|(n, (endpoint, state))| channel(endpoint, state, n))
                .collect(),
        )
    }

    fn exts(list: &[(&str, &str)]) -> Vec<(String, String)> {
        list.iter()
            .map(|(n, name)| ((*n).to_string(), (*name).to_string()))
            .collect()
    }

    fn data(
        extension: &str,
        name: &str,
        registered: bool,
        status: ExtensionStatus,
        ringing: bool,
    ) -> ExtensionStateData {
        ExtensionStateData {
            extension: extension.to_string(),
            name: name.to_string(),
            registered,
            status,
            ringing,
        }
    }

    #[test]
    fn activity_rules() {
        assert_eq!(activity([]), (false, false));
        assert_eq!(activity(["Ringing"]), (false, true));
        assert_eq!(activity(["Down"]), (false, false));
        assert_eq!(activity(["Rsrvd"]), (false, false));
        for busy in [
            "Up",
            "Ring",
            "Busy",
            "Dialing",
            "Dialing Offhook",
            "Pre-ring",
            "Unknown",
        ] {
            assert_eq!(activity([busy]), (true, false), "{busy}");
        }
        assert_eq!(activity(["Up", "Ringing", "Down"]), (true, true));
    }

    #[test]
    fn status_priority() {
        let s = slugs(&["acme"]);
        let mut t = ExtensionTracker::default();
        assert!(
            t.set_extensions("acme", exts(&[("100", "Mario")]))
                .is_empty()
        );
        assert_eq!(
            t.states("acme"),
            [data("100", "Mario", false, ExtensionStatus::Offline, false)]
        );
        assert_eq!(
            t.set_endpoints(&[ep("acme-100", "online")], &s),
            [(
                "acme".to_string(),
                data("100", "Mario", true, ExtensionStatus::Idle, false)
            )]
        );
        assert_eq!(
            t.set_calls(&calls(&[("acme-100", "Up"), ("acme-100", "Ringing")]), &s),
            [(
                "acme".to_string(),
                data("100", "Mario", true, ExtensionStatus::Busy, true)
            )]
        );
        assert_eq!(
            t.set_calls(&calls(&[("acme-100", "Ringing")]), &s),
            [(
                "acme".to_string(),
                data("100", "Mario", true, ExtensionStatus::Ringing, true)
            )]
        );
        assert_eq!(
            t.set_calls(&calls(&[]), &s),
            [(
                "acme".to_string(),
                data("100", "Mario", true, ExtensionStatus::Idle, false)
            )]
        );
        assert_eq!(
            t.set_endpoints(&[ep("acme-100", "offline")], &s),
            [(
                "acme".to_string(),
                data("100", "Mario", false, ExtensionStatus::Offline, false)
            )]
        );
        // Occupato anche senza registrazione.
        assert_eq!(
            t.set_calls(&calls(&[("acme-100", "Up")]), &s),
            [(
                "acme".to_string(),
                data("100", "Mario", false, ExtensionStatus::Busy, false)
            )]
        );
    }

    #[test]
    fn only_extensions_not_trunks() {
        let s = slugs(&["acme"]);
        let mut t = ExtensionTracker::default();
        t.set_extensions("acme", exts(&[("100", "Mario")]));
        let change = t.endpoint_changed(&ep("acme-trunk1", "online"), &s);
        assert_eq!(change, EndpointChange::default());
        assert!(
            t.set_endpoints(&[ep("acme-trunk1", "online")], &s)
                .is_empty()
        );
        assert!(t.set_calls(&calls(&[("acme-trunk1", "Up")]), &s).is_empty());
        assert_eq!(
            t.states("acme"),
            [data("100", "Mario", false, ExtensionStatus::Offline, false)]
        );
    }

    #[test]
    fn endpoint_of_prefix_tenant_not_mixed() {
        let s = slugs(&["acme", "acme-100"]);
        let mut t = ExtensionTracker::default();
        t.set_extensions("acme", exts(&[("100", "Mario"), ("200", "Carla")]));
        t.set_extensions("acme-100", exts(&[("200", "Anna")]));
        let change = t.endpoint_changed(&ep("acme-100-200", "online"), &s);
        assert_eq!(
            change.changes,
            [(
                "acme-100".to_string(),
                data("200", "Anna", true, ExtensionStatus::Idle, false)
            )]
        );
        assert_eq!(change.unknown_tenant, None);
        assert_eq!(
            t.set_calls(&calls(&[("acme-100-200", "Up")]), &s),
            [(
                "acme-100".to_string(),
                data("200", "Anna", true, ExtensionStatus::Busy, false)
            )]
        );
        assert_eq!(
            t.states("acme"),
            [
                data("100", "Mario", false, ExtensionStatus::Offline, false),
                data("200", "Carla", false, ExtensionStatus::Offline, false)
            ]
        );
        // `acme-100` è l'interno 100 di `acme`.
        assert_eq!(
            t.set_calls(&calls(&[("acme-100", "Ringing")]), &s),
            [
                (
                    "acme".to_string(),
                    data("100", "Mario", false, ExtensionStatus::Ringing, true)
                ),
                (
                    "acme-100".to_string(),
                    data("200", "Anna", true, ExtensionStatus::Idle, false)
                )
            ]
        );
    }

    #[test]
    fn no_event_without_change() {
        let s = slugs(&["acme"]);
        let mut t = ExtensionTracker::default();
        t.set_extensions("acme", exts(&[("100", "Mario"), ("101", "Luisa")]));
        assert_eq!(
            t.endpoint_changed(&ep("acme-100", "online"), &s)
                .changes
                .len(),
            1
        );
        assert!(
            t.endpoint_changed(&ep("acme-100", "online"), &s)
                .changes
                .is_empty()
        );
        assert!(
            t.set_endpoints(&[ep("acme-100", "online"), ep("acme-101", "offline")], &s)
                .is_empty()
        );
        assert_eq!(t.set_calls(&calls(&[("acme-100", "Up")]), &s).len(), 1);
        // Un canale in più dello stesso tipo non cambia nulla.
        assert!(
            t.set_calls(&calls(&[("acme-100", "Up"), ("acme-100", "Dialing")]), &s)
                .is_empty()
        );
        // Solo il nome cambia: nessun evento, lo stato tiene il nome nuovo.
        assert!(
            t.set_extensions("acme", exts(&[("100", "Mario R."), ("101", "Luisa")]))
                .is_empty()
        );
        assert_eq!(t.states("acme")[0].name, "Mario R.");
    }

    #[test]
    fn unavailable_calls_change_nothing() {
        let s = slugs(&["acme"]);
        let mut t = ExtensionTracker::default();
        t.set_extensions("acme", exts(&[("100", "Mario")]));
        t.set_endpoints(&[ep("acme-100", "online")], &s);
        assert_eq!(t.set_calls(&calls(&[("acme-100", "Up")]), &s).len(), 1);
        assert!(t.set_calls(&ActiveCalls::Unavailable, &s).is_empty());
        assert_eq!(
            t.states("acme"),
            [data("100", "Mario", true, ExtensionStatus::Busy, false)]
        );
    }

    #[test]
    fn unknown_endpoint_asks_reload() {
        let s = slugs(&["acme"]);
        let mut t = ExtensionTracker::default();
        t.set_extensions("acme", exts(&[("100", "Mario")]));
        let change = t.endpoint_changed(&ep("acme-101", "online"), &s);
        assert!(change.changes.is_empty());
        assert_eq!(change.unknown_tenant.as_deref(), Some("acme"));
        // L'elenco riletto porta l'interno con la registrazione già vista.
        assert_eq!(
            t.set_extensions("acme", exts(&[("100", "Mario"), ("101", "Luisa")])),
            [(
                "acme".to_string(),
                data("101", "Luisa", true, ExtensionStatus::Idle, false)
            )]
        );
        // Tenant mai caricato: si chiede l'elenco.
        let change = t.endpoint_changed(&ep("beta-100", "online"), &slugs(&["acme", "beta"]));
        assert_eq!(change.unknown_tenant.as_deref(), Some("beta"));
        // Slug sconosciuto: nulla.
        assert_eq!(
            t.endpoint_changed(&ep("zeta-100", "online"), &s),
            EndpointChange::default()
        );
        // Un interno tolto dall'elenco sparisce senza evento.
        assert!(
            t.set_extensions("acme", exts(&[("101", "Luisa")]))
                .is_empty()
        );
        assert_eq!(t.states("acme").len(), 1);
    }
}
