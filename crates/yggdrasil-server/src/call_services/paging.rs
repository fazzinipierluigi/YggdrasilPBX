//! Paging nell'applicazione `yggdrasil-services` (spec §4). Argomenti di
//! `Stasis()` scritti dal dialplan (`config_gen_services.rs`):
//! `page,{slug},{gruppo}`, dopo il controllo di chi può chiamare il gruppo.
//! Il dialplan scrive anche `YGG_AGENT` (l'interno di chi chiama), il ramo di
//! riserva (l'occupato) e `TIMEOUT(absolute)` a durata massima + 30 s.
//!
//! Una sessione per annuncio, con un bridge `mixing` [`bridge_id`] legato al
//! canale di chi chiama. I telefoni sono **tutti quelli registrati** di ogni
//! membro, escluso chi chiama: i contatti dell'AOR `{slug}-{interno}` letti
//! come fa il dialplan (`PJSIP_AOR`, `PJSIP_CONTACT`, con l'URI ripulito
//! dagli stessi caratteri), ciascuno chiamato con `originate` verso
//! l'applicazione con gli argomenti `{PAGE_MEMBER_ARG},{canale di chi
//! chiama}` e le intestazioni della risposta automatica del gruppo. Con
//! «salta gli occupati» un membro il cui `DEVICE_STATE` è in uso, occupato,
//! in attesa o squilla in uso non è chiamato.
//!
//! Il telefono che risponde entra in Stasis con il suo `StasisStart`: il
//! dispatcher lo consegna a questa sessione (non ne apre una nuova). Al primo
//! che entra chi chiama risponde ed entra nel bridge; i membri entrano muti
//! in `one_way`. Nessun telefono da chiamare, o tutti caduti prima di
//! rispondere: chi chiama va al ramo di riserva (l'occupato). L'annuncio
//! finisce quando chi chiama riaggancia, alla durata massima o alla
//! riconnessione di ARI (spec §2: chiuso, perché è breve e senza stato da
//! salvare); un membro può uscire riagganciando. In ogni uscita il bridge è
//! distrutto. Nessun log riporta numeri.

use super::{ServicesAri, Session, SessionEvent, tenant_db, to_fallback};
use mongodb::Database;
use std::collections::{BTreeMap, HashSet};
use std::time::Duration;
use yggdrasil_ari::{AppOriginate, StasisEvent};
use yggdrasil_telephony::config_gen::{PAGE_LIMIT_MARGIN_S, SERVICES_APP};
use yggdrasil_telephony::extension::find_extension;
use yggdrasil_telephony::page_group::{PageGroup, PageMode, find_page_group};

/// Primo argomento dello `StasisStart` di un telefono chiamato dal paging;
/// il secondo è il canale di chi chiama.
pub const PAGE_MEMBER_ARG: &str = "page-member";
/// Prefisso del bridge di un annuncio; il resto è il canale di chi chiama.
pub const PAGE_BRIDGE_PREFIX: &str = "ygg-page-";
/// Interno di chi chiama, scritto dal dialplan prima di `Stasis()`.
const CALLER_VAR: &str = "YGG_AGENT";
/// Stati di un device occupato.
const BUSY_STATES: [&str; 4] = ["INUSE", "BUSY", "RINGINUSE", "ONHOLD"];

/// Bridge dell'annuncio di chi chiama da `caller`.
pub fn bridge_id(caller: &str) -> String {
    format!("{PAGE_BRIDGE_PREFIX}{caller}")
}

/// Caratteri che restano negli URI e nei nomi dei contatti (come il
/// `FILTER` del dialplan: niente `&`, `,`, parentesi, `$`, virgolette).
fn safe(c: char) -> bool {
    c.is_ascii_alphanumeric() || "-.:@_;=+[]".contains(c)
}

/// Valore non vuoto di una variabile o funzione letta sul canale.
async fn variable(ari: &dyn ServicesAri, channel: &str, name: &str) -> Option<String> {
    ari.get_variable(channel, name)
        .await
        .ok()
        .flatten()
        .filter(|value| !value.is_empty())
}

/// `page,{slug},{gruppo}`.
pub async fn page(session: Session, args: &[String]) {
    let found = match args {
        [_, slug, group] => find(&session, slug, group).await,
        _ => None,
    };
    let ari = session.ari.clone();
    let caller = session.channel.clone();
    let Some((slug, db, group)) = found else {
        tracing::warn!("paging: argomenti non validi; ramo di riserva");
        to_fallback(ari.as_ref(), &caller).await;
        return;
    };
    let phones = phones(ari.as_ref(), &caller, &slug, &db, &group).await;
    if phones.is_empty() {
        tracing::info!("paging: nessun membro raggiungibile; occupato");
        to_fallback(ari.as_ref(), &caller).await;
        return;
    }
    let bridge = bridge_id(&caller);
    if let Err(error) = ari.create_bridge(&bridge, "mixing").await {
        tracing::warn!("paging: bridge non creato: {error}; ramo di riserva");
        // Può esistere anche se la risposta è un errore.
        let _ = ari.destroy_bridge(&bridge).await;
        to_fallback(ari.as_ref(), &caller).await;
        return;
    }
    let mut page = Page {
        session,
        bridge,
        mute: group.mode == PageMode::OneWay,
        members: HashSet::new(),
        joined: HashSet::new(),
        caller_in: false,
    };
    page.originate(&group, phones).await;
    if page.members.is_empty() {
        tracing::warn!("paging: nessun telefono chiamato; occupato");
        page.busy().await;
        return;
    }
    tracing::info!(phones = page.members.len(), "paging: annuncio avviato");
    page.run(Duration::from_secs(u64::from(group.max_seconds)))
        .await;
}

/// Tenant e gruppo, solo dagli argomenti.
async fn find(session: &Session, slug: &str, group: &str) -> Option<(String, Database, PageGroup)> {
    let (slug, db) = tenant_db(&session.context, slug).await?;
    match find_page_group(&db, group).await {
        Ok(group) => Some((slug.as_str().to_string(), db, group?)),
        Err(error) => {
            tracing::warn!("paging: gruppo non letto: {error}");
            None
        }
    }
}

/// Endpoint di ogni telefono registrato dei membri da chiamare: esclusi chi
/// chiama, gli interni spariti e, con `skip_busy`, gli occupati.
async fn phones(
    ari: &dyn ServicesAri,
    caller: &str,
    slug: &str,
    db: &Database,
    group: &PageGroup,
) -> Vec<String> {
    let me = variable(ari, caller, CALLER_VAR).await;
    let mut endpoints = Vec::new();
    for member in &group.members {
        if me.as_deref() == Some(member.as_str()) {
            continue;
        }
        match find_extension(db, member).await {
            Ok(Some(_)) => {}
            Ok(None) => continue,
            Err(error) => {
                tracing::warn!("paging: membro non letto: {error}; saltato");
                continue;
            }
        }
        let aor = format!("{slug}-{member}");
        if group.skip_busy
            && let Some(state) = variable(ari, caller, &format!("DEVICE_STATE(PJSIP/{aor})")).await
            && BUSY_STATES.contains(&state.as_str())
        {
            continue;
        }
        let contacts = variable(ari, caller, &format!("PJSIP_AOR({aor},contact)"))
            .await
            .unwrap_or_default();
        for contact in contacts.split(',').map(str::trim) {
            if contact.is_empty() || !contact.chars().all(safe) {
                continue;
            }
            let uri: String = variable(ari, caller, &format!("PJSIP_CONTACT({contact},uri)"))
                .await
                .unwrap_or_default()
                .chars()
                .filter(|c| safe(*c))
                .collect();
            if !uri.is_empty() {
                endpoints.push(format!("PJSIP/{aor}/{uri}"));
            }
        }
    }
    endpoints
}

/// Un annuncio in corso.
struct Page {
    session: Session,
    bridge: String,
    /// Membri muti (`one_way`).
    mute: bool,
    /// Canali dei telefoni chiamati e non ancora caduti.
    members: HashSet<String>,
    /// Quelli entrati nel bridge.
    joined: HashSet<String>,
    /// Chi chiama ha risposto ed è nel bridge.
    caller_in: bool,
}

impl Page {
    fn ari(&self) -> &dyn ServicesAri {
        self.session.ari.as_ref()
    }

    fn caller(&self) -> &str {
        &self.session.channel
    }

    /// Chiama ogni telefono; i canali creati sono legati alla sessione.
    async fn originate(&mut self, group: &PageGroup, phones: Vec<String>) {
        let mut variables: BTreeMap<String, String> = group
            .auto_answer
            .headers()
            .into_iter()
            .map(|(name, value)| (format!("PJSIP_HEADER(add,{name})"), value.to_string()))
            .collect();
        // Lo stesso limite di chi chiama: se ARI resta giù nessuno aspetta.
        variables.insert(
            "TIMEOUT(absolute)".to_string(),
            group
                .max_seconds
                .saturating_add(PAGE_LIMIT_MARGIN_S)
                .to_string(),
        );
        for endpoint in phones {
            let request = AppOriginate {
                endpoint,
                app: SERVICES_APP.to_string(),
                app_args: vec![PAGE_MEMBER_ARG.to_string(), self.caller().to_string()],
                originator: Some(self.caller().to_string()),
                caller_id: None,
                timeout_s: group.max_seconds,
                variables: variables.clone(),
            };
            match self.ari().originate_to_app(&request).await {
                Ok(channel) => {
                    self.session.bind(&channel);
                    self.members.insert(channel);
                }
                Err(error) => tracing::warn!("paging: telefono non chiamato: {error}"),
            }
        }
    }

    /// Eventi fino alla fine dell'annuncio, al più per `max`.
    async fn run(mut self, max: Duration) {
        let until = tokio::time::Instant::now() + max;
        loop {
            let event = tokio::select! {
                event = self.session.next() => event,
                () = tokio::time::sleep_until(until) => {
                    tracing::info!("paging: durata massima raggiunta");
                    self.close(true).await;
                    return;
                }
            };
            match event {
                Some(SessionEvent::Stasis(StasisEvent::Start { channel, args }))
                    if channel != self.caller()
                        && args.len() == 2
                        && args[0] == PAGE_MEMBER_ARG
                        && args[1] == self.caller() =>
                {
                    self.join(channel).await;
                }
                Some(SessionEvent::Stasis(
                    StasisEvent::End { channel } | StasisEvent::Destroyed { channel, .. },
                )) => {
                    if channel == self.caller() {
                        self.close(false).await;
                        return;
                    }
                    self.joined.remove(&channel);
                    if self.members.remove(&channel) && self.members.is_empty() && !self.caller_in {
                        tracing::info!("paging: nessun telefono ha risposto; occupato");
                        self.busy().await;
                        return;
                    }
                }
                Some(SessionEvent::Reconnected) => {
                    self.close(true).await;
                    return;
                }
                // `Stop`: chi chiama è passato a un'altra sessione.
                Some(SessionEvent::Stop) | None => {
                    self.close(false).await;
                    return;
                }
                Some(_) => {}
            }
        }
    }

    /// Un telefono ha risposto: entra nel bridge, dopo chi chiama se è il
    /// primo. Uno `StasisStart` ripetuto non cambia nulla.
    async fn join(&mut self, member: String) {
        if self.joined.contains(&member) {
            return;
        }
        // Legato dal dispatcher anche se l'originate non ha ancora risposto.
        self.members.insert(member.clone());
        if !self.caller_in {
            if let Err(error) = self.ari().answer(self.caller()).await {
                tracing::debug!("paging: risposta: {error}");
            }
            match self
                .ari()
                .add_to_bridge(&self.bridge, self.caller(), None, false)
                .await
            {
                Ok(()) => self.caller_in = true,
                Err(error) => {
                    // Senza chi chiama l'annuncio non ha senso: si chiude.
                    tracing::warn!("paging: chi chiama non entra nel bridge: {error}");
                    let caller = self.caller().to_string();
                    let _ = self.ari().hangup(&caller).await;
                    return;
                }
            }
        }
        match self
            .ari()
            .add_to_bridge(&self.bridge, &member, None, self.mute)
            .await
        {
            Ok(()) => {
                self.joined.insert(member);
            }
            Err(error) => {
                tracing::warn!("paging: telefono non entra nel bridge: {error}");
                let _ = self.ari().hangup(&member).await;
                self.members.remove(&member);
            }
        }
    }

    /// Fine dell'annuncio: chiude i telefoni (e chi chiama, se `caller`),
    /// poi distrugge il bridge.
    async fn close(self, caller: bool) {
        let ari = self.ari();
        if caller && let Err(error) = ari.hangup(self.caller()).await {
            tracing::debug!("riaggancio: {error}");
        }
        for member in &self.members {
            if let Err(error) = ari.hangup(member).await {
                tracing::debug!("riaggancio: {error}");
            }
        }
        if let Err(error) = ari.destroy_bridge(&self.bridge).await {
            tracing::debug!("paging: bridge: {error}");
        }
    }

    /// Nessun telefono raggiungibile: bridge distrutto, chi chiama
    /// all'occupato.
    async fn busy(self) {
        let ari = self.ari();
        if let Err(error) = ari.destroy_bridge(&self.bridge).await {
            tracing::debug!("paging: bridge: {error}");
        }
        to_fallback(ari, self.caller()).await;
    }
}
