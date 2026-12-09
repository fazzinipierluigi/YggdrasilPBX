//! Macchina a stati pura di una chiamata in Stasis (spec §8.2): riceve gli
//! ingressi ([`Input`]) dal dispatcher e dal runner e restituisce le azioni
//! ([`Action`]) da eseguire con ARI, in ordine. Nessun I/O e nessun
//! orologio: le risposte di ARI tornano come ingressi.
//!
//! Stati ([`State`]): `Guarding` (guardia da annullare) → `Checking`
//! (tenant da controllare) → `Ringing` (bridge e gamba richiesti, la gamba
//! squilla) → `Talking`; più `Resulting` (esito da applicare), `Abandoned` e
//! `Closed`. Il `Bridging` della spec coincide con `Ringing`: la macchina non
//! vede la fine delle richieste di bridge e gamba, e un `AriFailed` arriva
//! solo da quelle finché la gamba non risponde o esce.
//!
//! Il runner esegue le azioni di un ingresso in ordine e si ferma alla prima
//! che fallisce, mandando `AriFailed`. `Hangup` e `DestroyBridge` di una
//! risorsa mai creata non fanno danni (ARI risponde 404).

use yggdrasil_ari::{AppCreate, tenant_of};
use yggdrasil_telephony::config_gen::{
    CALLS_APP, DIAL_CAUSE_VAR, SC_HANDLED_VAR, dial_leg_context,
};

/// Primo argomento di `Stasis()` per chi chiama.
pub const DIAL_ARG: &str = "dial";
/// Primo argomento di `Stasis()` per la gamba.
pub const LEG_ARG: &str = "leg";
/// Tipo del bridge della chiamata.
pub const BRIDGE_TYPE: &str = "mixing";
/// Variabile del `Dial` letta dal dialplan dopo la subroutine.
pub const DIALSTATUS_VAR: &str = "DIALSTATUS";
/// `DIALSTATUS` scritto quando l'esito della gamba manca o è illeggibile.
pub const UNREADABLE_STATUS: &str = "CHANUNAVAIL";
/// `YGG_DIALCAUSE` scritto quando l'esito della gamba manca o è illeggibile.
pub const UNREADABLE_CAUSE: &str = "0";

/// Id del bridge della chiamata: `ygg-call-{uniqueid}`.
pub fn bridge_id(uniqueid: &str) -> String {
    format!("ygg-call-{uniqueid}")
}

/// Id del `;1` della gamba: `ygg-leg-{uniqueid}`.
pub fn leg_id(uniqueid: &str) -> String {
    format!("ygg-leg-{uniqueid}")
}

/// Richiesta `POST /channels/create` della gamba di chi chiama (`caller_id`,
/// id del suo canale, e `uniqueid`) nel tenant `slug`: `Local` verso
/// `tenant-{slug}-sys_dleg` con exten l'`uniqueid`, argomenti `leg,{slug}`,
/// figlia di chi chiama (stesso `linkedid`).
pub fn leg_request(slug: &str, caller_id: &str, uniqueid: &str) -> AppCreate {
    let leg = leg_id(uniqueid);
    AppCreate {
        endpoint: format!("Local/{uniqueid}@{}/n", dial_leg_context(slug)),
        app: CALLS_APP.to_string(),
        app_args: vec![LEG_ARG.to_string(), slug.to_string()],
        other_channel_id: format!("{leg}-2"),
        channel_id: leg,
        originator: Some(caller_id.to_string()),
    }
}

/// Esito `<DIALSTATUS>,<HANGUPCAUSE>` letto da `SHARED(YGG_SC_RESULT)`.
/// `None` se il valore è vuoto, se manca la virgola o se una delle due parti
/// non ha la forma attesa (stato in maiuscole, causa numerica): il server
/// scrive in `DIALSTATUS` solo valori che il `Dial()` stesso scriverebbe.
pub fn parse_result(raw: &str) -> Option<(String, String)> {
    let (status, cause) = raw.trim().split_once(',')?;
    let status_ok = !status.is_empty() && status.bytes().all(|b| b.is_ascii_uppercase());
    let cause_ok = !cause.is_empty() && cause.bytes().all(|b| b.is_ascii_digit());
    (status_ok && cause_ok).then(|| (status.to_string(), cause.to_string()))
}

/// Ingressi della sessione.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Input {
    /// `StasisStart` di un canale in `yggdrasil-calls`: `caller` è l'id del
    /// canale, `args` gli argomenti di `Stasis()`.
    Start {
        caller: String,
        uniqueid: String,
        channel_name: String,
        args: Vec<String>,
    },
    /// `TIMEOUT(absolute)=0` scritto (204).
    GuardCleared,
    /// `TIMEOUT(absolute)=0` rifiutato (404, 409): il canale è già uscito.
    GuardFailed,
    /// Esito del controllo del tenant (`active`: esiste e non è sospeso).
    TenantChecked { active: bool },
    /// Un'azione ARI della sessione è fallita.
    AriFailed,
    /// La gamba ha risposto.
    LegAnswered,
    /// La gamba è uscita (`ChannelDestroyed` o `StasisEnd`).
    LegDestroyed,
    /// Chi chiama è uscito (`ChannelDestroyed` o `StasisEnd`).
    CallerDestroyed,
    /// Esito della gamba letto da chi chiama ([`parse_result`]); `None` se
    /// manca o è illeggibile.
    Result(Option<(String, String)>),
    /// `StasisStart` di `channel` con `replace_channel` = `replaced`: un
    /// trasferimento ha messo `channel` nel bridge al posto di `replaced`.
    Transfer { channel: String, replaced: String },
}

/// Azioni da eseguire con ARI, in ordine. Quelle senza canale riguardano
/// chi chiama ([`CallSession::caller`]), la gamba ([`CallSession::leg`]) o
/// il bridge ([`CallSession::bridge`]) della sessione.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    /// Scrive `TIMEOUT(absolute)=0` su chi chiama.
    ClearGuard,
    /// Controlla che il tenant `slug` sia attivo.
    CheckTenant { slug: String },
    /// Crea il bridge [`BRIDGE_TYPE`] `id`.
    CreateBridge { id: String },
    /// Aggiunge `channel` al bridge della chiamata.
    AddToBridge { channel: String },
    /// Crea la gamba.
    CreateLeg(AppCreate),
    /// `dial` della gamba con chi chiama come `caller`, senza `timeout`.
    DialLeg,
    /// Risponde a chi chiama (idempotente: 204 anche se già risposto).
    Answer,
    /// Registra la chiamata nel `CallRegistry`.
    Register,
    /// Toglie la chiamata dal `CallRegistry`.
    Unregister,
    /// Toglie `channel` dal bridge della chiamata.
    RemoveFromBridge { channel: String },
    /// Distrugge il bridge della chiamata.
    DestroyBridge,
    /// Legge `SHARED(YGG_SC_RESULT)` da chi chiama e risponde con
    /// [`Input::Result`].
    ReadResult,
    /// Scrive una variabile su chi chiama.
    SetVar { name: &'static str, value: String },
    /// Riporta chi chiama nel dialplan, alla priorità successiva.
    Continue,
    /// Chiude `channel` con il motivo `normal`.
    Hangup { channel: String },
    /// La sessione finisce senza altre azioni.
    Abandon,
}

/// Stato della sessione.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    /// Nessuna chiamata (prima di `Start`, o `Start` della gamba).
    Idle,
    /// `TIMEOUT(absolute)=0` richiesto.
    Guarding,
    /// Tenant in controllo.
    Checking,
    /// Bridge e gamba richiesti; la gamba squilla.
    Ringing,
    /// La gamba ha risposto.
    Talking,
    /// La gamba è uscita senza risposta; esito da leggere.
    Resulting,
    /// Guardia scaduta: il canale è uscito da Stasis da solo.
    Abandoned,
    /// Chiamata finita (anche con il ripiego).
    Closed,
}

/// Sessione di una chiamata: una per canale di chi chiama.
#[derive(Debug, Clone)]
pub struct CallSession {
    state: State,
    caller: String,
    uniqueid: String,
    channel_name: String,
    slug: String,
    /// Id del `;1` della gamba, una volta richiesta.
    leg: Option<String>,
}

impl Default for CallSession {
    fn default() -> Self {
        Self::new()
    }
}

impl CallSession {
    pub fn new() -> Self {
        Self {
            state: State::Idle,
            caller: String::new(),
            uniqueid: String::new(),
            channel_name: String::new(),
            slug: String::new(),
            leg: None,
        }
    }

    pub fn state(&self) -> State {
        self.state
    }

    /// Id del canale di chi chiama; dopo un trasferimento, quello del canale
    /// che lo ha sostituito nel bridge.
    pub fn caller(&self) -> &str {
        &self.caller
    }

    /// Id del `;1` della gamba; vuoto prima della richiesta.
    pub fn leg(&self) -> &str {
        self.leg.as_deref().unwrap_or_default()
    }

    /// Id del bridge della chiamata; vuoto prima di `Start`.
    pub fn bridge(&self) -> String {
        if self.uniqueid.is_empty() {
            String::new()
        } else {
            bridge_id(&self.uniqueid)
        }
    }

    pub fn slug(&self) -> &str {
        &self.slug
    }

    /// `uniqueid` del canale di chi chiama all'ingresso in Stasis.
    pub fn uniqueid(&self) -> &str {
        &self.uniqueid
    }

    /// La sessione è finita e si può scartare.
    pub fn is_finished(&self) -> bool {
        matches!(self.state, State::Abandoned | State::Closed)
    }

    /// Ingresso che corrisponde alla fine di `channel`: `CallerDestroyed`
    /// per chi chiama (o chi lo ha sostituito), `LegDestroyed` per la gamba,
    /// `None` per un altro canale, come quello sostituito da un
    /// trasferimento.
    pub fn end_of(&self, channel: &str) -> Option<Input> {
        if self.state == State::Idle {
            return None;
        }
        if channel == self.caller {
            Some(Input::CallerDestroyed)
        } else if self.leg.as_deref() == Some(channel) {
            Some(Input::LegDestroyed)
        } else {
            None
        }
    }

    /// Applica un ingresso e restituisce le azioni da eseguire, in ordine.
    /// Un ingresso che non vale nello stato corrente non fa nulla.
    pub fn on(&mut self, input: Input) -> Vec<Action> {
        match (self.state, input) {
            (
                State::Idle,
                Input::Start {
                    caller,
                    uniqueid,
                    channel_name,
                    args,
                },
            ) => self.start(caller, uniqueid, channel_name, &args),
            (State::Guarding, Input::GuardCleared) => self.guard_cleared(),
            (State::Guarding, Input::GuardFailed | Input::AriFailed) => {
                self.state = State::Abandoned;
                vec![Action::Abandon]
            }
            (State::Checking, Input::TenantChecked { active: true }) => self.bridge_and_dial(),
            (State::Checking, Input::TenantChecked { active: false } | Input::AriFailed) => {
                self.fall_back()
            }
            (State::Guarding | State::Checking, Input::CallerDestroyed) => {
                self.state = State::Closed;
                Vec::new()
            }
            (State::Ringing, Input::AriFailed) => {
                let mut actions = self.close_ringing();
                actions.push(Action::Continue);
                actions
            }
            (State::Ringing, Input::LegAnswered) => {
                self.state = State::Talking;
                vec![Action::Answer, Action::Register]
            }
            (State::Ringing, Input::LegDestroyed) => {
                self.state = State::Resulting;
                vec![
                    Action::RemoveFromBridge {
                        channel: self.caller.clone(),
                    },
                    Action::DestroyBridge,
                    Action::ReadResult,
                ]
            }
            (State::Ringing, Input::CallerDestroyed) => self.close_ringing(),
            (State::Resulting, Input::Result(result)) => self.apply_result(result),
            (State::Resulting, Input::AriFailed) => self.apply_result(None),
            (State::Resulting, Input::CallerDestroyed) => {
                self.state = State::Closed;
                Vec::new()
            }
            (State::Talking, Input::LegDestroyed) => {
                let caller = self.caller.clone();
                self.close_talking(caller)
            }
            (State::Talking, Input::CallerDestroyed) => {
                let leg = self.leg().to_string();
                self.close_talking(leg)
            }
            (State::Talking, Input::Transfer { channel, replaced }) => {
                if replaced == self.caller {
                    self.caller = channel;
                } else if self.leg.as_deref() == Some(replaced.as_str()) {
                    self.leg = Some(channel);
                }
                Vec::new()
            }
            _ => Vec::new(),
        }
    }

    fn start(
        &mut self,
        caller: String,
        uniqueid: String,
        channel_name: String,
        args: &[String],
    ) -> Vec<Action> {
        self.caller = caller;
        self.uniqueid = uniqueid;
        self.channel_name = channel_name;
        match args {
            [kind, slug] if kind == DIAL_ARG && !slug.is_empty() => {
                self.slug = slug.clone();
                self.state = State::Guarding;
                vec![Action::ClearGuard]
            }
            // La gamba non apre una sessione: il dispatcher l'ha legata alla
            // sessione di chi chiama prima di crearla.
            [kind, ..] if kind == LEG_ARG => {
                *self = Self::new();
                Vec::new()
            }
            _ => self.fall_back(),
        }
    }

    /// Guardia annullata: un canale PJSIP di un altro tenant torna subito al
    /// `Dial()` classico; altrimenti si controlla il tenant.
    fn guard_cleared(&mut self) -> Vec<Action> {
        let pjsip = self.channel_name.starts_with("PJSIP/");
        if pjsip && tenant_of(&self.channel_name, std::slice::from_ref(&self.slug)).is_none() {
            return self.fall_back();
        }
        self.state = State::Checking;
        vec![Action::CheckTenant {
            slug: self.slug.clone(),
        }]
    }

    fn bridge_and_dial(&mut self) -> Vec<Action> {
        let request = leg_request(&self.slug, &self.caller, &self.uniqueid);
        let leg = request.channel_id.clone();
        self.leg = Some(leg.clone());
        self.state = State::Ringing;
        vec![
            Action::CreateBridge { id: self.bridge() },
            Action::AddToBridge {
                channel: self.caller.clone(),
            },
            Action::CreateLeg(request),
            Action::AddToBridge { channel: leg },
            Action::DialLeg,
        ]
    }

    /// Ripiego: `continue` senza `YGG_SC_HANDLED`, la subroutine fa il
    /// `Dial()` classico.
    fn fall_back(&mut self) -> Vec<Action> {
        self.state = State::Closed;
        vec![Action::Continue]
    }

    /// Chiude gamba e bridge prima della risposta.
    fn close_ringing(&mut self) -> Vec<Action> {
        self.state = State::Closed;
        vec![
            Action::Hangup {
                channel: self.leg().to_string(),
            },
            Action::DestroyBridge,
        ]
    }

    /// Una parte è uscita dopo la risposta: si chiude `other`.
    fn close_talking(&mut self, other: String) -> Vec<Action> {
        self.state = State::Closed;
        vec![
            Action::Hangup { channel: other },
            Action::DestroyBridge,
            Action::Unregister,
        ]
    }

    /// Copia l'esito della gamba su chi chiama e lo riporta nel dialplan.
    fn apply_result(&mut self, result: Option<(String, String)>) -> Vec<Action> {
        self.state = State::Closed;
        let (status, cause) =
            result.unwrap_or_else(|| (UNREADABLE_STATUS.to_string(), UNREADABLE_CAUSE.to_string()));
        vec![
            Action::SetVar {
                name: DIALSTATUS_VAR,
                value: status,
            },
            Action::SetVar {
                name: DIAL_CAUSE_VAR,
                value: cause,
            },
            Action::SetVar {
                name: SC_HANDLED_VAR,
                value: "1".to_string(),
            },
            Action::Continue,
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const UID: &str = "1795506737.1";
    const NAME: &str = "PJSIP/acme-100-00000001";
    const LEG: &str = "ygg-leg-1795506737.1";

    fn start_input(args: &[&str]) -> Input {
        Input::Start {
            caller: UID.to_string(),
            uniqueid: UID.to_string(),
            channel_name: NAME.to_string(),
            args: args.iter().map(|a| a.to_string()).collect(),
        }
    }

    fn started() -> CallSession {
        let mut session = CallSession::new();
        session.on(start_input(&["dial", "acme"]));
        session
    }

    fn ringing() -> CallSession {
        let mut session = started();
        session.on(Input::GuardCleared);
        session.on(Input::TenantChecked { active: true });
        session
    }

    fn talking() -> CallSession {
        let mut session = ringing();
        session.on(Input::LegAnswered);
        session
    }

    fn resulting() -> CallSession {
        let mut session = ringing();
        session.on(Input::LegDestroyed);
        session
    }

    fn set(name: &'static str, value: &str) -> Action {
        Action::SetVar {
            name,
            value: value.to_string(),
        }
    }

    fn sets_handled(actions: &[Action]) -> bool {
        actions
            .iter()
            .any(|a| matches!(a, Action::SetVar { name, .. } if *name == "YGG_SC_HANDLED"))
    }

    #[test]
    fn guard_cleared_before_any_ari_call() {
        let mut session = CallSession::new();
        let actions = session.on(start_input(&["dial", "acme"]));
        assert_eq!(actions, [Action::ClearGuard]);
        assert_eq!(session.state(), State::Guarding);
    }

    #[test]
    fn guard_cleared_checks_tenant() {
        let mut session = started();
        let actions = session.on(Input::GuardCleared);
        assert_eq!(
            actions,
            [Action::CheckTenant {
                slug: "acme".to_string()
            }]
        );
        assert_eq!(session.state(), State::Checking);
    }

    #[test]
    fn tenant_active_bridges_and_dials() {
        let mut session = started();
        session.on(Input::GuardCleared);
        let actions = session.on(Input::TenantChecked { active: true });
        assert_eq!(
            actions,
            [
                Action::CreateBridge {
                    id: "ygg-call-1795506737.1".to_string()
                },
                Action::AddToBridge {
                    channel: UID.to_string()
                },
                Action::CreateLeg(leg_request("acme", UID, UID)),
                Action::AddToBridge {
                    channel: LEG.to_string()
                },
                Action::DialLeg,
            ]
        );
        assert_eq!(session.state(), State::Ringing);
        assert_eq!(session.bridge(), "ygg-call-1795506737.1");
        assert_eq!(session.leg(), LEG);
        assert_eq!(session.caller(), UID);
        assert_eq!(session.slug(), "acme");
        assert_eq!(session.uniqueid(), UID);
    }

    #[test]
    fn guard_failed_abandons() {
        let mut session = started();
        assert_eq!(session.on(Input::GuardFailed), [Action::Abandon]);
        assert_eq!(session.state(), State::Abandoned);
        assert!(session.is_finished());
        // Nessuna azione dopo l'abbandono.
        assert!(session.on(Input::GuardCleared).is_empty());
        assert!(session.on(Input::TenantChecked { active: true }).is_empty());
    }

    #[test]
    fn ari_failure_of_the_guard_abandons() {
        let mut session = started();
        assert_eq!(session.on(Input::AriFailed), [Action::Abandon]);
        assert_eq!(session.state(), State::Abandoned);
    }

    #[test]
    fn tenant_mismatch_falls_back() {
        // Tenant non attivo.
        let mut session = started();
        session.on(Input::GuardCleared);
        let actions = session.on(Input::TenantChecked { active: false });
        assert_eq!(actions, [Action::Continue]);
        assert!(!sets_handled(&actions));
        assert_eq!(session.state(), State::Closed);

        // Canale PJSIP di un altro tenant: nessun controllo, subito il
        // ripiego.
        for (name, slug) in [
            ("PJSIP/other-100-00000001", "acme"),
            // `acme-100` non è prefisso di `acme`: il canale è dell'interno
            // 100 di `acme`.
            ("PJSIP/acme-100-00000001", "acme-100"),
            ("PJSIP/acme-00000001", "acme"),
        ] {
            let mut session = CallSession::new();
            session.on(Input::Start {
                caller: UID.to_string(),
                uniqueid: UID.to_string(),
                channel_name: name.to_string(),
                args: vec!["dial".to_string(), slug.to_string()],
            });
            let actions = session.on(Input::GuardCleared);
            assert_eq!(actions, [Action::Continue], "{name} {slug}");
            assert!(session.is_finished());
        }
    }

    #[test]
    fn non_pjsip_channel_checks_tenant() {
        let mut session = CallSession::new();
        session.on(Input::Start {
            caller: UID.to_string(),
            uniqueid: UID.to_string(),
            channel_name: "IAX2/acme-1".to_string(),
            args: vec!["dial".to_string(), "acme".to_string()],
        });
        assert_eq!(
            session.on(Input::GuardCleared),
            [Action::CheckTenant {
                slug: "acme".to_string()
            }]
        );
    }

    #[test]
    fn tenant_check_failure_falls_back() {
        let mut session = started();
        session.on(Input::GuardCleared);
        assert_eq!(session.on(Input::AriFailed), [Action::Continue]);
        assert_eq!(session.state(), State::Closed);
    }

    #[test]
    fn create_leg_failure_falls_back() {
        let mut session = ringing();
        let actions = session.on(Input::AriFailed);
        assert_eq!(
            actions,
            [
                Action::Hangup {
                    channel: LEG.to_string()
                },
                Action::DestroyBridge,
                Action::Continue,
            ]
        );
        assert!(!sets_handled(&actions));
        assert_eq!(session.state(), State::Closed);
        // La fine della gamba dopo il ripiego non fa nulla.
        assert!(session.on(Input::LegDestroyed).is_empty());
    }

    #[test]
    fn answer_registers() {
        let mut session = ringing();
        assert_eq!(
            session.on(Input::LegAnswered),
            [Action::Answer, Action::Register]
        );
        assert_eq!(session.state(), State::Talking);
    }

    #[test]
    fn leg_destroyed_while_ringing_reads_result() {
        let mut session = ringing();
        assert_eq!(
            session.on(Input::LegDestroyed),
            [
                Action::RemoveFromBridge {
                    channel: UID.to_string()
                },
                Action::DestroyBridge,
                Action::ReadResult,
            ]
        );
        assert_eq!(session.state(), State::Resulting);
    }

    #[test]
    fn no_answer_sets_status_and_continues() {
        let mut session = resulting();
        let actions = session.on(Input::Result(Some(("BUSY".to_string(), "17".to_string()))));
        assert_eq!(
            actions,
            [
                set("DIALSTATUS", "BUSY"),
                set("YGG_DIALCAUSE", "17"),
                set("YGG_SC_HANDLED", "1"),
                Action::Continue,
            ]
        );
        assert_eq!(session.state(), State::Closed);
        assert!(session.is_finished());
    }

    #[test]
    fn result_unreadable_is_chanunavail() {
        let expected = [
            set("DIALSTATUS", "CHANUNAVAIL"),
            set("YGG_DIALCAUSE", "0"),
            set("YGG_SC_HANDLED", "1"),
            Action::Continue,
        ];
        let mut session = resulting();
        assert_eq!(session.on(Input::Result(None)), expected);
        // Lettura dell'esito fallita: stesso ripiego.
        let mut session = resulting();
        assert_eq!(session.on(Input::AriFailed), expected);
    }

    #[test]
    fn caller_gone_before_result() {
        let mut session = resulting();
        assert!(session.on(Input::CallerDestroyed).is_empty());
        assert!(session.is_finished());
        let actions = session.on(Input::Result(Some(("BUSY".to_string(), "17".to_string()))));
        assert!(!actions.contains(&Action::Continue), "{actions:?}");
        assert!(actions.is_empty());
    }

    #[test]
    fn caller_hangup_while_ringing() {
        let mut session = ringing();
        assert_eq!(
            session.on(Input::CallerDestroyed),
            [
                Action::Hangup {
                    channel: LEG.to_string()
                },
                Action::DestroyBridge,
            ]
        );
        assert!(session.is_finished());
    }

    #[test]
    fn caller_hangup_before_bridge() {
        // Prima del bridge e della gamba non c'è nulla da chiudere.
        let mut session = started();
        assert!(session.on(Input::CallerDestroyed).is_empty());
        assert!(session.is_finished());

        let mut session = started();
        session.on(Input::GuardCleared);
        assert!(session.on(Input::CallerDestroyed).is_empty());
        assert!(session.is_finished());
        assert!(session.on(Input::TenantChecked { active: true }).is_empty());
    }

    #[test]
    fn talking_hangup_closes_other_side() {
        let mut session = talking();
        assert_eq!(
            session.on(Input::LegDestroyed),
            [
                Action::Hangup {
                    channel: UID.to_string()
                },
                Action::DestroyBridge,
                Action::Unregister,
            ]
        );
        assert!(session.is_finished());

        let mut session = talking();
        assert_eq!(
            session.on(Input::CallerDestroyed),
            [
                Action::Hangup {
                    channel: LEG.to_string()
                },
                Action::DestroyBridge,
                Action::Unregister,
            ]
        );
        assert!(session.is_finished());
        // Un'altra fine dopo la chiusura non fa nulla.
        assert!(session.on(Input::LegDestroyed).is_empty());
    }

    #[test]
    fn transfer_replaces_caller() {
        let mut session = talking();
        let actions = session.on(Input::Transfer {
            channel: "1795506737.9".to_string(),
            replaced: UID.to_string(),
        });
        assert!(actions.is_empty());
        assert_eq!(session.state(), State::Talking);
        assert_eq!(session.caller(), "1795506737.9");

        // La fine del canale sostituito non è una fine della chiamata.
        assert_eq!(session.end_of(UID), None);
        assert_eq!(session.state(), State::Talking);

        // Il canale nuovo conta come chi chiama.
        assert_eq!(session.end_of("1795506737.9"), Some(Input::CallerDestroyed));
        assert_eq!(session.end_of(LEG), Some(Input::LegDestroyed));
        assert_eq!(
            session.on(Input::LegDestroyed),
            [
                Action::Hangup {
                    channel: "1795506737.9".to_string()
                },
                Action::DestroyBridge,
                Action::Unregister,
            ]
        );
    }

    #[test]
    fn transfer_of_an_unknown_channel_is_ignored() {
        let mut session = talking();
        assert!(
            session
                .on(Input::Transfer {
                    channel: "x".to_string(),
                    replaced: "y".to_string(),
                })
                .is_empty()
        );
        assert_eq!(session.caller(), UID);
        assert_eq!(session.end_of("x"), None);
    }

    #[test]
    fn end_of_before_and_after_the_leg() {
        let session = started();
        assert_eq!(session.end_of(UID), Some(Input::CallerDestroyed));
        // Prima della gamba nessun altro canale è della sessione.
        assert_eq!(session.end_of(LEG), None);
        assert_eq!(ringing().end_of(LEG), Some(Input::LegDestroyed));
    }

    #[test]
    fn leg_start_not_a_session() {
        let mut session = CallSession::new();
        assert!(session.on(start_input(&["leg", "acme"])).is_empty());
        assert_eq!(session.state(), State::Idle);
        assert!(!session.is_finished());
    }

    #[test]
    fn unknown_args_fall_back() {
        for args in [&[][..], &["dial"], &["dial", ""], &["park", "acme"]] {
            let mut session = CallSession::new();
            let actions = session.on(start_input(args));
            assert_eq!(actions, [Action::Continue], "{args:?}");
            assert!(session.is_finished());
        }
    }

    #[test]
    fn inputs_out_of_order_are_ignored() {
        let mut session = CallSession::new();
        assert!(session.on(Input::LegAnswered).is_empty());
        assert!(session.on(Input::GuardCleared).is_empty());
        assert_eq!(session.state(), State::Idle);

        let mut session = started();
        // Un secondo `Start` non riapre la sessione.
        assert!(session.on(start_input(&["dial", "acme"])).is_empty());
        assert!(session.on(Input::LegAnswered).is_empty());
        assert!(session.on(Input::Result(None)).is_empty());
        assert_eq!(session.state(), State::Guarding);

        let mut session = talking();
        assert!(session.on(Input::LegAnswered).is_empty());
        assert!(session.on(Input::AriFailed).is_empty());
        assert_eq!(session.state(), State::Talking);
    }

    #[test]
    fn parse_result_cases() {
        let ok = |s: &str, c: &str| Some((s.to_string(), c.to_string()));
        assert_eq!(parse_result("BUSY,17"), ok("BUSY", "17"));
        assert_eq!(parse_result("NOANSWER,19"), ok("NOANSWER", "19"));
        assert_eq!(parse_result("CHANUNAVAIL,0"), ok("CHANUNAVAIL", "0"));
        assert_eq!(parse_result(" CONGESTION,34\n"), ok("CONGESTION", "34"));
        assert_eq!(parse_result(""), None);
        assert_eq!(parse_result("BUSY"), None);
        assert_eq!(parse_result("BUSY,"), None);
        assert_eq!(parse_result(",17"), None);
        assert_eq!(parse_result("BUSY,abc"), None);
        assert_eq!(parse_result("busy;x,17"), None);
        assert_eq!(parse_result("BUSY,17,1"), None);
    }

    #[test]
    fn leg_request_values() {
        assert_eq!(
            leg_request("acme", "1795506737.1", "1795506737.1"),
            AppCreate {
                endpoint: "Local/1795506737.1@tenant-acme-sys_dleg/n".to_string(),
                app: "yggdrasil-calls".to_string(),
                app_args: vec!["leg".to_string(), "acme".to_string()],
                channel_id: "ygg-leg-1795506737.1".to_string(),
                other_channel_id: "ygg-leg-1795506737.1-2".to_string(),
                originator: Some("1795506737.1".to_string()),
            }
        );
        assert_eq!(bridge_id("1.2"), "ygg-call-1.2");
        assert_eq!(leg_id("1.2"), "ygg-leg-1.2");
    }
}
