//! Stato degli interni (spec §6.4), puro: registrazione dagli endpoint PJSIP
//! (`GET /ari/endpoints/PJSIP` ed `EndpointStateChange`, che arriva anche da
//! `PeerStatusChange` e `ContactStatusChange`: alla REGISTER Asterisk 22.11
//! manda solo questi due) e attività dai canali attivi dell'endpoint `{slug}-{n}` (`ActiveCall.endpoint`), con la
//! regola con cui Asterisk calcola il device dei suoi hint.
//!
//! Dal pezzo 6 della Fase 4 (spec §7 e §10.2):
//! - `dnd` è la copia del non disturbare (MongoDB e `presence.changed`);
//! - le postazioni condivise non hanno uno stato loro. Chi ne occupa una
//!   (`desk`) conta anche l'endpoint della postazione: registrato se uno dei
//!   due endpoint è `online`, attività dai canali di tutti e due.
//!
//! Dal pezzo 12a (spec 12 §10.2 e §13.9): il telefono nel browser
//! (`{slug}-{n}.web`) è un secondo dispositivo dell'interno. `online` e
//! `activity` restano per endpoint e [`ExtensionTracker::refresh`] li unisce
//! per numero: `devices.phone` (telefono o postazione occupata),
//! `devices.browser`, `registered` = uno dei due, attività di tutti.
//!
//! Ogni metodo di [`ExtensionTracker`] restituisce solo i cambiamenti di
//! `registered`, `devices`, `status`, `ringing`, `dnd` o `desk`, come coppie
//! (tenant, dato): chi lo usa li pubblica come `extension.state`.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use yggdrasil_ari::{ActiveCalls, AriEndpoint, device_of, endpoint_identifier, web_endpoint};

use super::model::{ExtensionDevices, ExtensionStateData, ExtensionStatus};
use crate::services::hotdesk::HotDeskEvent;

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
    /// Interni per tenant e per numero, con l'ultimo stato calcolato. Mai le
    /// postazioni condivise.
    tenants: BTreeMap<String, BTreeMap<String, ExtensionStateData>>,
    /// Postazioni condivise per tenant.
    desks: BTreeMap<String, BTreeSet<String>>,
    /// Occupazione delle postazioni per tenant: postazione → occupante.
    occupancy: BTreeMap<String, BTreeMap<String, String>>,
    /// Interni in non disturbare per tenant.
    dnd: BTreeMap<String, BTreeSet<String>>,
    /// Endpoint `{slug}-{n}` e `{slug}-{n}.web` `online` per Asterisk.
    online: HashSet<String>,
    /// `(busy, ringing)` per endpoint `{slug}-{n}` e `{slug}-{n}.web` con
    /// canali attivi.
    activity: HashMap<String, (bool, bool)>,
}

/// Tenant e numero di un endpoint `{slug}-{n}` o del suo browser
/// `{slug}-{n}.web` ([`device_of`]), con lo slug fra quelli noti (regola di
/// [`endpoint_identifier`]: slug uguale, mai un prefisso). Solo numeri di
/// sole cifre (interni e postazioni): i trunk no.
fn extension_of<'a, 'b>(resource: &'b str, slugs: &'a [String]) -> Option<(&'a str, &'b str)> {
    slugs.iter().find_map(|slug| {
        endpoint_identifier(resource, slug)
            .map(|identifier| device_of(identifier).0)
            .filter(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
            .map(|n| (slug.as_str(), n))
    })
}

fn offline(number: &str, name: &str) -> ExtensionStateData {
    ExtensionStateData {
        extension: number.to_string(),
        name: name.to_string(),
        registered: false,
        devices: ExtensionDevices::default(),
        status: ExtensionStatus::Offline,
        ringing: false,
        dnd: false,
        desk: None,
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
            .is_some_and(|extensions| extensions.contains_key(number))
            || self
                .desks
                .get(tenant)
                .is_some_and(|desks| desks.contains(number));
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

    /// Il non disturbare di un interno (copia in MongoDB o
    /// `presence.changed`). Un interno sconosciuto lo ricorda per quando
    /// arriva nell'elenco.
    pub fn set_dnd(
        &mut self,
        tenant: &str,
        extension: &str,
        dnd: bool,
    ) -> Vec<(String, ExtensionStateData)> {
        let set = self.dnd.entry(tenant.to_string()).or_default();
        if dnd {
            set.insert(extension.to_string());
        } else {
            set.remove(extension);
        }
        self.refresh()
    }

    /// Sostituisce gli interni in non disturbare di un tenant (lettura della
    /// copia in MongoDB).
    pub fn set_dnd_all(
        &mut self,
        tenant: &str,
        in_dnd: BTreeSet<String>,
    ) -> Vec<(String, ExtensionStateData)> {
        self.dnd.insert(tenant.to_string(), in_dnd);
        self.refresh()
    }

    /// Sostituisce le postazioni condivise di un tenant (libere e
    /// occupate). L'occupazione di una postazione che non lo è più si toglie.
    pub fn set_desk_numbers(
        &mut self,
        tenant: &str,
        desks: BTreeSet<String>,
    ) -> Vec<(String, ExtensionStateData)> {
        if let Some(occupancy) = self.occupancy.get_mut(tenant) {
            occupancy.retain(|desk, _| desks.contains(desk));
        }
        self.desks.insert(tenant.to_string(), desks);
        self.refresh()
    }

    /// Sostituisce l'occupazione delle postazioni di un tenant
    /// (postazione → occupante, dallo specchio `Extension::occupant`).
    pub fn set_desks(
        &mut self,
        tenant: &str,
        occupancy: BTreeMap<String, String>,
    ) -> Vec<(String, ExtensionStateData)> {
        self.occupancy.insert(tenant.to_string(), occupancy);
        self.refresh()
    }

    /// Un accesso o un'uscita dal telefono di una postazione
    /// (`UserEvent(YggHotDesk,…)`), con le regole dello specchio: chi entra
    /// lascia ogni altra postazione e prende il posto del precedente
    /// occupante; un'uscita libera la postazione solo se era sua. Una
    /// postazione o un occupante sconosciuti non cambiano nulla.
    pub fn hotdesk_event(
        &mut self,
        tenant: &str,
        event: &HotDeskEvent,
    ) -> Vec<(String, ExtensionStateData)> {
        let (desk, user) = match event {
            HotDeskEvent::Login { desk, user } | HotDeskEvent::Logout { desk, user } => {
                (desk, user)
            }
        };
        let known = self
            .desks
            .get(tenant)
            .is_some_and(|desks| desks.contains(desk))
            && self
                .tenants
                .get(tenant)
                .is_some_and(|extensions| extensions.contains_key(user));
        if !known {
            return Vec::new();
        }
        let occupancy = self.occupancy.entry(tenant.to_string()).or_default();
        match event {
            HotDeskEvent::Login { .. } => {
                occupancy.retain(|_, occupant| occupant != user);
                occupancy.insert(desk.clone(), user.clone());
            }
            HotDeskEvent::Logout { .. } => {
                if occupancy.get(desk) == Some(user) {
                    occupancy.remove(desk);
                }
            }
        }
        self.refresh()
    }

    /// Dimentica postazioni, occupazione e non disturbare di un tenant
    /// cancellato (gli interni li toglie [`Self::set_extensions`]).
    pub fn forget_tenant(&mut self, tenant: &str) -> Vec<(String, ExtensionStateData)> {
        self.desks.remove(tenant);
        self.occupancy.remove(tenant);
        self.dnd.remove(tenant);
        self.refresh()
    }

    /// Stati degli interni di un tenant, per numero.
    pub fn states(&self, tenant: &str) -> Vec<ExtensionStateData> {
        self.tenants
            .get(tenant)
            .map(|extensions| extensions.values().cloned().collect())
            .unwrap_or_default()
    }

    /// Lo stato di un interno (non di una postazione), per la risorsa
    /// `Presence` della v1.
    pub fn state_of(&self, tenant: &str, extension: &str) -> Option<ExtensionStateData> {
        self.tenants.get(tenant)?.get(extension).cloned()
    }

    /// Ricalcola ogni interno; restituisce quelli con `registered`,
    /// `devices`, `status`, `ringing`, `dnd` o `desk` cambiati. Telefono,
    /// postazione occupata e browser dell'interno contano insieme.
    fn refresh(&mut self) -> Vec<(String, ExtensionStateData)> {
        let mut changes = Vec::new();
        let none = BTreeMap::new();
        for (tenant, extensions) in &mut self.tenants {
            let occupancy = self.occupancy.get(tenant).unwrap_or(&none);
            let in_dnd = self.dnd.get(tenant);
            for (number, data) in extensions.iter_mut() {
                let desk = occupancy
                    .iter()
                    .find(|(_, occupant)| *occupant == number)
                    .map(|(desk, _)| desk.clone());
                let mut phones = vec![format!("{tenant}-{number}")];
                if let Some(desk) = &desk {
                    phones.push(format!("{tenant}-{desk}"));
                }
                let browser = web_endpoint(tenant, number);
                let devices = ExtensionDevices {
                    phone: phones.iter().any(|e| self.online.contains(e)),
                    browser: self.online.contains(&browser),
                };
                let registered = devices.phone || devices.browser;
                let (busy, ringing) = phones
                    .iter()
                    .chain(std::iter::once(&browser))
                    .filter_map(|e| self.activity.get(e))
                    .fold((false, false), |(b, r), (busy, ringing)| {
                        (b || *busy, r || *ringing)
                    });
                let dnd = in_dnd.is_some_and(|set| set.contains(number));
                let status = if busy {
                    ExtensionStatus::Busy
                } else if ringing {
                    ExtensionStatus::Ringing
                } else if registered {
                    ExtensionStatus::Idle
                } else {
                    ExtensionStatus::Offline
                };
                let before = (
                    data.registered,
                    data.devices,
                    data.status,
                    data.ringing,
                    data.dnd,
                    data.desk.as_deref(),
                );
                if before != (registered, devices, status, ringing, dnd, desk.as_deref()) {
                    data.registered = registered;
                    data.devices = devices;
                    data.status = status;
                    data.ringing = ringing;
                    data.dnd = dnd;
                    data.desk = desk;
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
            devices: ExtensionDevices {
                phone: registered,
                browser: false,
            },
            status,
            ringing,
            dnd: false,
            desk: None,
        }
    }

    /// Come [`data`], con i due dispositivi.
    fn devices(
        extension: &str,
        (phone, browser): (bool, bool),
        status: ExtensionStatus,
        ringing: bool,
    ) -> ExtensionStateData {
        let mut state = data(extension, "Mario", phone || browser, status, ringing);
        state.devices = ExtensionDevices { phone, browser };
        state
    }

    /// Telefono, browser, tutti e due, nessuno: `registered` è l'unione e
    /// `offline` solo senza alcun dispositivo; la postazione occupata conta
    /// come telefono.
    #[test]
    fn state_devices_and_registered() {
        let s = slugs(&["acme"]);
        let cases = [
            (&["acme-166"][..], (true, false), ExtensionStatus::Idle),
            (&["acme-166.web"][..], (false, true), ExtensionStatus::Idle),
            (
                &["acme-166", "acme-166.web"][..],
                (true, true),
                ExtensionStatus::Idle,
            ),
            (&[][..], (false, false), ExtensionStatus::Offline),
        ];
        for (online, pair, status) in cases {
            let mut t = ExtensionTracker::default();
            t.set_extensions("acme", exts(&[("166", "Mario")]));
            let endpoints: Vec<AriEndpoint> = online.iter().map(|e| ep(e, "online")).collect();
            t.set_endpoints(&endpoints, &s);
            assert_eq!(
                t.state_of("acme", "166"),
                Some(devices("166", pair, status, false)),
                "{online:?}"
            );
        }
        // La postazione occupata e online è il telefono dell'interno.
        let mut t = ExtensionTracker::default();
        t.set_extensions("acme", exts(&[("166", "Mario")]));
        t.set_desk_numbers("acme", desks(&["190"]));
        t.set_desks("acme", seated(&[("190", "166")]));
        t.set_endpoints(
            &[ep("acme-190", "online"), ep("acme-166.web", "online")],
            &s,
        );
        let mut expected = devices("166", (true, true), ExtensionStatus::Idle, false);
        expected.desk = Some("190".to_string());
        assert_eq!(t.state_of("acme", "166"), Some(expected));
        // Il browser si spegne: resta il telefono, un solo cambiamento.
        let change = t.endpoint_changed(&ep("acme-166.web", "offline"), &s);
        assert_eq!(change.changes.len(), 1);
        assert_eq!(
            change.changes[0].1.devices,
            ExtensionDevices {
                phone: true,
                browser: false
            }
        );
        assert!(change.changes[0].1.registered);
    }

    /// I canali del browser contano per l'interno come quelli del telefono.
    #[test]
    fn refresh_merges_browser_activity() {
        let s = slugs(&["acme"]);
        let mut t = ExtensionTracker::default();
        t.set_extensions("acme", exts(&[("166", "Mario")]));
        t.set_endpoints(&[ep("acme-166.web", "online")], &s);
        assert_eq!(
            t.set_calls(&calls(&[("acme-166.web", "Up")]), &s),
            [(
                "acme".to_string(),
                devices("166", (false, true), ExtensionStatus::Busy, false)
            )]
        );
        assert_eq!(
            t.set_calls(&calls(&[("acme-166.web", "Ringing")]), &s),
            [(
                "acme".to_string(),
                devices("166", (false, true), ExtensionStatus::Ringing, true)
            )]
        );
        // Telefono occupato e browser che squilla: occupato e squilla.
        assert_eq!(
            t.set_calls(
                &calls(&[("acme-166", "Up"), ("acme-166.web", "Ringing")]),
                &s
            ),
            [(
                "acme".to_string(),
                devices("166", (false, true), ExtensionStatus::Busy, true)
            )]
        );
        assert_eq!(
            t.set_calls(&calls(&[]), &s),
            [(
                "acme".to_string(),
                devices("166", (false, true), ExtensionStatus::Idle, false)
            )]
        );
    }

    /// Il browser di un interno noto non chiede di rileggere l'elenco; quello
    /// di un interno sconosciuto sì, come il suo telefono.
    #[test]
    fn browser_endpoint_no_reload() {
        let s = slugs(&["acme"]);
        let mut t = ExtensionTracker::default();
        t.set_extensions("acme", exts(&[("166", "Mario")]));
        let change = t.endpoint_changed(&ep("acme-166.web", "online"), &s);
        assert_eq!(change.unknown_tenant, None);
        assert_eq!(
            change.changes,
            [(
                "acme".to_string(),
                devices("166", (false, true), ExtensionStatus::Idle, false)
            )]
        );
        let phone = t.endpoint_changed(&ep("acme-999", "online"), &s);
        let browser = t.endpoint_changed(&ep("acme-999.web", "online"), &s);
        assert_eq!(phone, browser);
        assert_eq!(browser.unknown_tenant.as_deref(), Some("acme"));
        assert!(browser.changes.is_empty());
        // L'elenco riletto porta 999 con il browser già visto.
        let reloaded = t.set_extensions("acme", exts(&[("166", "Mario"), ("999", "Mario")]));
        assert_eq!(
            reloaded,
            [(
                "acme".to_string(),
                devices("999", (true, true), ExtensionStatus::Idle, false)
            )]
        );
        // Un browser con un identificatore non di sole cifre non è un
        // interno: nessun cambiamento e nessuna rilettura.
        assert_eq!(
            t.endpoint_changed(&ep("acme-trunk1.web", "online"), &s),
            EndpointChange::default()
        );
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
    fn desks(list: &[&str]) -> BTreeSet<String> {
        list.iter().map(|s| (*s).to_string()).collect()
    }

    fn seated(list: &[(&str, &str)]) -> BTreeMap<String, String> {
        list.iter()
            .map(|(desk, user)| ((*desk).to_string(), (*user).to_string()))
            .collect()
    }

    #[test]
    fn dnd_changes_only_dnd() {
        let s = slugs(&["acme"]);
        let mut t = ExtensionTracker::default();
        t.set_extensions("acme", exts(&[("100", "Mario")]));
        t.set_endpoints(&[ep("acme-100", "online")], &s);
        let mut expected = data("100", "Mario", true, ExtensionStatus::Idle, false);
        expected.dnd = true;
        assert_eq!(
            t.set_dnd("acme", "100", true),
            [("acme".to_string(), expected.clone())]
        );
        assert!(t.set_dnd("acme", "100", true).is_empty());
        // Ricordato anche per un interno che arriva dopo.
        assert!(t.set_dnd("acme", "101", true).is_empty());
        t.set_extensions("acme", exts(&[("100", "Mario"), ("101", "Luisa")]));
        assert!(t.state_of("acme", "101").unwrap().dnd);
        assert_eq!(t.state_of("acme", "100"), Some(expected));
        assert_eq!(t.state_of("acme", "102"), None);
        assert_eq!(t.set_dnd_all("acme", BTreeSet::new()).len(), 2);
    }

    #[test]
    fn desk_counts_for_occupant_only() {
        let s = slugs(&["acme"]);
        let mut t = ExtensionTracker::default();
        t.set_extensions("acme", exts(&[("100", "Mario"), ("101", "Luisa")]));
        t.set_desk_numbers("acme", desks(&["190"]));
        // La postazione non ha uno stato suo e il suo endpoint è noto.
        assert_eq!(
            t.endpoint_changed(&ep("acme-190", "online"), &s),
            EndpointChange::default()
        );
        let mut seated_100 = data("100", "Mario", true, ExtensionStatus::Idle, false);
        seated_100.desk = Some("190".to_string());
        assert_eq!(
            t.set_desks("acme", seated(&[("190", "100")])),
            [("acme".to_string(), seated_100)]
        );
        let mut ringing = data("100", "Mario", true, ExtensionStatus::Ringing, true);
        ringing.desk = Some("190".to_string());
        assert_eq!(
            t.set_calls(&calls(&[("acme-190", "Ringing")]), &s),
            [("acme".to_string(), ringing)]
        );
        // 101 entra: 100 perde la postazione.
        let login = HotDeskEvent::Login {
            desk: "190".to_string(),
            user: "101".to_string(),
        };
        let changes = t.hotdesk_event("acme", &login);
        assert_eq!(changes.len(), 2);
        assert_eq!(
            t.state_of("acme", "100").unwrap(),
            data("100", "Mario", false, ExtensionStatus::Offline, false)
        );
        assert_eq!(
            t.state_of("acme", "101").unwrap().desk.as_deref(),
            Some("190")
        );
        // Postazione o occupante sconosciuti: nulla.
        for (desk, user) in [("191", "100"), ("190", "999"), ("100", "101")] {
            let event = HotDeskEvent::Login {
                desk: desk.to_string(),
                user: user.to_string(),
            };
            assert!(t.hotdesk_event("acme", &event).is_empty(), "{desk} {user}");
        }
        // La postazione non è più tale: l'occupazione sparisce.
        assert_eq!(t.set_desk_numbers("acme", BTreeSet::new()).len(), 1);
        assert_eq!(t.state_of("acme", "101").unwrap().desk, None);
    }
}
