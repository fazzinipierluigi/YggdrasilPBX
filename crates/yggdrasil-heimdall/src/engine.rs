//! Motore dei passi (spec §8, §11): percorre una sequenza compilata contro
//! le porte della chiamata, della rete e del portafoglio, e restituisce
//! l'esito con il registro dei passi.
//!
//! Due orologi: quello complessivo (`total`) avvolge tutta la sequenza, quello
//! del passo (`timeout_s`) la sola richiesta HTTP o la corsa di uno script.
//! Il riaggancio del chiamante annulla il passo in corso (il futuro viene
//! lasciato cadere: per uno script la porta uccide il processo).

use crate::compile::{CHttp, CIf, CReadDigits, CStep, CompiledFlow};
use crate::condition::evaluate_all;
use crate::error::StepErrorCode;
use crate::http::{loggable_url, method_str, prepare};
use crate::limits::{MAX_LOGGED_BODY, MAX_RESPONSE_BYTES};
use crate::mask::mask_secret;
use crate::pointer::extract;
use crate::ports::{
    CallError, CallPort, HttpPort, ScriptFailure, ScriptOrigin, ScriptPort, ScriptRun, SecretPort,
};
use crate::runs::{
    FlowRef, HttpRecord, ScriptRecord, StepRecord, StepResult, VarRecord, truncate_bytes,
};
use crate::vars::{PREDEFINED_NAMES, Predefined, SetNote, Vars};
use futures::future::BoxFuture;
use mongodb::bson::oid::ObjectId;
use std::collections::BTreeMap;
use std::time::Duration;
use tokio::time::Instant;
use yggdrasil_vault::SecretValue;
use yggdrasil_wire::destination::Destination;
use yggdrasil_wire::flow::Terminator;

/// Tutto ciò che serve a una esecuzione.
pub struct RunInput {
    pub flow: FlowRef,
    /// Id del documento di `flow_runs` dell'esecuzione: con `flow` fa
    /// l'origine delle corse degli script ([`ScriptOrigin`]).
    pub run_id: ObjectId,
    pub compiled: CompiledFlow,
    /// Tempo complessivo (`limits.total_s`).
    pub total: Duration,
    pub predefined: Predefined,
    /// Il canale non ha ancora risposto: il motore risponde al primo `play`
    /// o `read_digits`, mai prima.
    pub needs_answer: bool,
}

/// Come finisce l'esecuzione.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunEnd {
    /// In fondo alla sequenza.
    Completed,
    /// Passo `hangup`.
    Hangup,
    /// Passo `goto`: il server torna al dialplan. `path` è il percorso del
    /// passo (`2.then.0`): se la destinazione non si raggiunge, il registro
    /// dice `failed/call` su quel passo.
    Goto {
        destination: Destination,
        path: String,
    },
    CallerHangup,
    Failed {
        code: StepErrorCode,
        /// Percorso del passo, `2.then.0`.
        path: String,
    },
    TimedOut,
}

enum Flow {
    Continue,
    Stop(RunEnd),
}

struct Pending {
    path: String,
    kind: &'static str,
    started_ms: i64,
    /// Richiesta già partita: resta nel registro anche se il passo è annullato.
    http: Option<HttpRecord>,
}

struct Exec<'a> {
    call: &'a dyn CallPort,
    http: &'a dyn HttpPort,
    secrets: &'a dyn SecretPort,
    scripts: &'a dyn ScriptPort,
    /// Origine delle corse degli script di questa esecuzione.
    origin: ScriptOrigin,
    vars: Vars,
    records: Vec<StepRecord>,
    start: Instant,
    answered: bool,
    pending: Option<Pending>,
}

/// Esegue la sequenza. Il registro dei passi è completo anche se la
/// sequenza è interrotta: il passo in corso risulta `cancelled`.
pub async fn run(
    input: RunInput,
    call: &dyn CallPort,
    http: &dyn HttpPort,
    secrets: &dyn SecretPort,
    scripts: &dyn ScriptPort,
) -> (RunEnd, Vec<StepRecord>) {
    let RunInput {
        flow,
        run_id,
        compiled,
        total,
        predefined,
        needs_answer,
    } = input;
    tracing::debug!(kind = %flow.kind, number = %flow.number, "esecuzione avviata");
    let mut exec = Exec {
        call,
        http,
        secrets,
        scripts,
        origin: ScriptOrigin::from_flow(&flow, &run_id),
        vars: Vars::new(predefined),
        records: Vec::new(),
        start: Instant::now(),
        answered: !needs_answer,
        pending: None,
    };
    let end = {
        let steps = exec.steps(&compiled.steps, "", false);
        let body = async {
            tokio::select! {
                biased;
                () = call.hung_up() => RunEnd::CallerHangup,
                flow = steps => match flow {
                    Flow::Continue => RunEnd::Completed,
                    Flow::Stop(end) => end,
                },
            }
        };
        tokio::time::timeout(total, body)
            .await
            .unwrap_or(RunEnd::TimedOut)
    };
    exec.cancel_pending();
    (end, exec.records)
}

fn join(prefix: &str, index: usize) -> String {
    if prefix.is_empty() {
        index.to_string()
    } else {
        format!("{prefix}.{index}")
    }
}

impl<'a> Exec<'a> {
    fn now_ms(&self) -> i64 {
        i64::try_from(self.start.elapsed().as_millis()).unwrap_or(i64::MAX)
    }

    fn begin(&mut self, path: &str, kind: &'static str) {
        self.pending = Some(Pending {
            path: path.to_string(),
            kind,
            started_ms: self.now_ms(),
            http: None,
        });
    }

    #[allow(clippy::too_many_arguments)]
    fn end(
        &mut self,
        result: StepResult,
        error: Option<String>,
        http: Option<HttpRecord>,
        branch: Option<&str>,
        condition_results: Vec<bool>,
        vars: Vec<VarRecord>,
    ) {
        let Some(pending) = self.pending.take() else {
            return;
        };
        let now = self.now_ms();
        self.records.push(StepRecord {
            path: pending.path,
            kind: pending.kind.to_string(),
            started_ms: pending.started_ms,
            duration_ms: now - pending.started_ms,
            result,
            error,
            http: http.or(pending.http),
            branch: branch.map(str::to_string),
            condition_results,
            vars,
            script: None,
        });
    }

    /// Chiude il passo `script` in corso con la voce `script` del registro.
    fn end_script(
        &mut self,
        result: StepResult,
        error: Option<String>,
        vars: Vec<VarRecord>,
        record: ScriptRecord,
    ) {
        self.end(result, error, None, None, Vec::new(), vars);
        if let Some(last) = self.records.last_mut() {
            last.script = Some(record);
        }
    }

    fn end_simple(&mut self, result: StepResult, error: Option<String>) {
        self.end(result, error, None, None, Vec::new(), Vec::new());
    }

    fn cancel_pending(&mut self) {
        self.end_simple(StepResult::Cancelled, None);
    }

    fn var_record(&self, name: &str) -> VarRecord {
        VarRecord {
            name: name.to_string(),
            value: self.vars.get(name).to_string(),
        }
    }

    fn steps<'s>(
        &'s mut self,
        steps: &'s [CStep],
        prefix: &'s str,
        in_handler: bool,
    ) -> BoxFuture<'s, Flow> {
        Box::pin(async move {
            for (index, step) in steps.iter().enumerate() {
                let path = join(prefix, index);
                match self.step(step, &path, in_handler).await {
                    Flow::Continue => {}
                    stop => return stop,
                }
            }
            Flow::Continue
        })
    }

    async fn step(&mut self, step: &CStep, path: &str, in_handler: bool) -> Flow {
        match step {
            CStep::Http(http) => self.http_step(http, path, in_handler).await,
            CStep::If(branch) => self.if_step(branch, path, in_handler).await,
            CStep::Set { var, value } => {
                self.begin(path, "set");
                let text = value.render(&self.vars, crate::template::Escape::None);
                let note = self.vars.set(var, &text);
                let vars = vec![self.var_record(var)];
                self.end(
                    StepResult::Ok,
                    set_note_text(note).map(str::to_string),
                    None,
                    None,
                    Vec::new(),
                    vars,
                );
                Flow::Continue
            }
            CStep::Wait { seconds } => {
                self.begin(path, "wait");
                tokio::time::sleep(Duration::from_secs(u64::from(*seconds))).await;
                self.end_simple(StepResult::Ok, None);
                Flow::Continue
            }
            CStep::Play { sound } => {
                self.begin(path, "play");
                if let Err(code) = self.ensure_answer().await {
                    return self.fail(code, path);
                }
                match self.call.play(sound, false).await {
                    Ok(_) => {
                        self.end_simple(StepResult::Ok, None);
                        Flow::Continue
                    }
                    Err(error) => self.fail(error.code(), path),
                }
            }
            CStep::ReadDigits(digits) => self.read_digits(digits, path).await,
            CStep::Goto(destination) => {
                self.begin(path, "goto");
                self.end_simple(StepResult::Ok, None);
                Flow::Stop(RunEnd::Goto {
                    destination: destination.clone(),
                    path: path.to_string(),
                })
            }
            CStep::Hangup => {
                self.begin(path, "hangup");
                self.end_simple(StepResult::Ok, None);
                Flow::Stop(RunEnd::Hangup)
            }
            CStep::Script {
                script_id,
                timeout,
                outputs,
                destinations,
                on_error,
            } => {
                let step = ScriptCall {
                    script_id,
                    timeout: *timeout,
                    outputs,
                    destinations,
                    on_error: on_error.as_deref(),
                };
                self.script_step(step, path, in_handler).await
            }
        }
    }

    /// Tutte le variabili della sequenza al momento del passo: predefinite
    /// e dell'utente (spec degli script, §12.1).
    fn all_vars(&self) -> BTreeMap<String, String> {
        let mut all: BTreeMap<String, String> = PREDEFINED_NAMES
            .iter()
            .map(|name| ((*name).to_string(), self.vars.get(name).to_string()))
            .collect();
        all.extend(self.vars.snapshot());
        all
    }

    /// Passo `script` (spec degli script, §14.3): la porta riceve le
    /// variabili, gli `outputs` e le chiavi delle destinazioni; il tempo del
    /// passo lascia cadere il suo futuro (la porta uccide il processo).
    /// Riuscita: si assegnano le variabili fra gli `outputs` (regole del
    /// pezzo 2, §9.1) e una destinazione chiude come un `goto`. Errore:
    /// `on_error` con `error.code`, come per `http`.
    async fn script_step(&mut self, step: ScriptCall<'_>, path: &str, in_handler: bool) -> Flow {
        self.begin(path, "script");
        let request = ScriptRun {
            script_id: step.script_id.to_string(),
            vars: self.all_vars(),
            outputs: step.outputs.to_vec(),
            destinations: step.destinations.iter().map(|(k, _)| k.clone()).collect(),
            origin: self.origin.clone(),
        };
        let outcome =
            match tokio::time::timeout(step.timeout, self.scripts.run(request, step.timeout)).await
            {
                Err(_) => Err((StepErrorCode::Timeout, None)),
                Ok(Err(ScriptFailure { code, record })) => Err((code, Some(record))),
                Ok(Ok(outcome)) => match &outcome.destination {
                    // La porta controlla già la chiave: controllo difensivo.
                    Some(key) if !step.destinations.iter().any(|(k, _)| k == key) => {
                        Err((StepErrorCode::Script, Some(outcome.record)))
                    }
                    _ => Ok(outcome),
                },
            };
        let (code, record) = match outcome {
            Ok(outcome) => {
                let mut vars = Vec::new();
                for name in step.outputs {
                    if let Some(value) = outcome.vars.get(name) {
                        self.vars.set(name, value);
                        vars.push(self.var_record(name));
                    }
                }
                self.end_script(StepResult::Ok, None, vars, outcome.record);
                let chosen = outcome.destination.as_ref().and_then(|key| {
                    step.destinations
                        .iter()
                        .find(|(k, _)| k == key)
                        .map(|(_, destination)| destination.clone())
                });
                return match chosen {
                    Some(destination) => Flow::Stop(RunEnd::Goto {
                        destination,
                        path: path.to_string(),
                    }),
                    None => Flow::Continue,
                };
            }
            Err(failure) => failure,
        };
        let error = Some(code.as_str().to_string());
        let handler = step.on_error.filter(|_| !in_handler);
        let Some(handler) = handler else {
            match record {
                Some(record) => self.end_script(StepResult::Error, error, Vec::new(), record),
                None => self.end_simple(StepResult::Error, error),
            }
            return Flow::Stop(RunEnd::Failed {
                code,
                path: path.to_string(),
            });
        };
        self.vars.set("error.code", code.as_str());
        let vars = vec![self.var_record("error.code")];
        match record {
            Some(record) => self.end_script(StepResult::HandledError, error, vars, record),
            None => self.end(
                StepResult::HandledError,
                error,
                None,
                None,
                Vec::new(),
                vars,
            ),
        }
        let prefix = format!("{path}.on_error");
        self.steps(handler, &prefix, true).await
    }

    /// Chiude il passo in corso con errore e ferma la sequenza.
    fn fail(&mut self, code: StepErrorCode, path: &str) -> Flow {
        self.end_simple(StepResult::Error, Some(code.as_str().to_string()));
        Flow::Stop(RunEnd::Failed {
            code,
            path: path.to_string(),
        })
    }

    async fn ensure_answer(&mut self) -> Result<(), StepErrorCode> {
        if self.answered {
            return Ok(());
        }
        self.call.answer().await.map_err(CallError::code)?;
        self.answered = true;
        Ok(())
    }

    async fn if_step(&mut self, step: &CIf, path: &str, in_handler: bool) -> Flow {
        self.begin(path, "if");
        let outcome = evaluate_all(step.match_, &step.conditions, &self.vars);
        let (branch, list) = if outcome.result {
            ("then", &step.then)
        } else {
            ("else", &step.else_)
        };
        let note = (!outcome.notes.is_empty()).then(|| outcome.notes.join("; "));
        self.end(
            StepResult::Ok,
            note,
            None,
            Some(branch),
            outcome.results,
            Vec::new(),
        );
        let prefix = format!("{path}.{branch}");
        self.steps(list, &prefix, in_handler).await
    }

    async fn read_digits(&mut self, step: &CReadDigits, path: &str) -> Flow {
        self.begin(path, "read_digits");
        if let Err(code) = self.ensure_answer().await {
            return self.fail(code, path);
        }
        let terminator = step.terminator.map(|t| match t {
            Terminator::Hash => '#',
            Terminator::Star => '*',
        });
        let max = usize::from(step.max_digits);
        let wait = Duration::from_secs(u64::from(step.timeout_s));
        let mut digits = String::new();
        let mut next = match &step.prompt {
            Some(sound) => match self.call.play(sound, true).await {
                Ok(first) => first,
                Err(error) => return self.fail(error.code(), path),
            },
            None => None,
        };
        loop {
            if next.is_none() {
                next = match self.call.next_digit(wait).await {
                    Ok(digit) => digit,
                    Err(error) => return self.fail(error.code(), path),
                };
            }
            match next.take() {
                None => break,
                Some(digit) if Some(digit) == terminator => break,
                Some(digit) => {
                    digits.push(digit);
                    if digits.chars().count() >= max {
                        break;
                    }
                }
            }
        }
        let note = self.vars.set(&step.var, &digits);
        let vars = vec![self.var_record(&step.var)];
        self.end(
            StepResult::Ok,
            set_note_text(note).map(str::to_string),
            None,
            None,
            Vec::new(),
            vars,
        );
        Flow::Continue
    }

    async fn http_step(&mut self, step: &CHttp, path: &str, in_handler: bool) -> Flow {
        self.begin(path, "http");
        let (code, record) = match self.http_attempt(step).await {
            Ok((record, vars)) => {
                self.end(StepResult::Ok, None, Some(record), None, Vec::new(), vars);
                return Flow::Continue;
            }
            Err(failure) => failure,
        };
        if step.on_error.is_empty() || in_handler {
            self.end(
                StepResult::Error,
                Some(code.as_str().to_string()),
                record,
                None,
                Vec::new(),
                Vec::new(),
            );
            return Flow::Stop(RunEnd::Failed {
                code,
                path: path.to_string(),
            });
        }
        self.vars.set("error.code", code.as_str());
        let vars = vec![self.var_record("error.code")];
        self.end(
            StepResult::HandledError,
            Some(code.as_str().to_string()),
            record,
            None,
            Vec::new(),
            vars,
        );
        let prefix = format!("{path}.on_error");
        self.steps(&step.on_error, &prefix, true).await
    }

    /// La richiesta con credenziale, risposta, `status_var` ed `extract`.
    /// In errore restituisce il codice e quello che si sa della richiesta.
    async fn http_attempt(
        &mut self,
        step: &CHttp,
    ) -> Result<(HttpRecord, Vec<VarRecord>), (StepErrorCode, Option<HttpRecord>)> {
        let secret: Option<SecretValue> = match &step.auth {
            Some(auth) => Some(
                self.secrets
                    .resolve(&auth.secret_id)
                    .await
                    .map_err(|()| (StepErrorCode::SecretUnavailable, None))?,
            ),
            None => None,
        };
        let request = prepare(step, &self.vars, secret.as_ref()).map_err(|code| (code, None))?;
        let mut record = HttpRecord {
            method: method_str(request.method).to_string(),
            url: loggable_url(&request.url).to_string(),
            status: None,
            bytes: None,
            // Con una credenziale il corpo non si scrive: il segreto può
            // starci in forme che nessuna maschera riconosce (§14).
            request_body: match (&step.auth, &request.body) {
                (None, Some(body)) => Some(
                    truncate_bytes(&String::from_utf8_lossy(body), MAX_LOGGED_BODY).to_string(),
                ),
                _ => None,
            },
            response_body: None,
        };
        let limit = Duration::from_secs(u64::from(step.timeout_s));
        if let Some(pending) = &mut self.pending {
            pending.http = Some(record.clone());
        }
        let reply = match tokio::time::timeout(limit, self.http.send(request, limit)).await {
            Err(_) => return Err((StepErrorCode::Timeout, Some(record))),
            Ok(Err(code)) => return Err((code, Some(record))),
            Ok(Ok(reply)) => reply,
        };
        let mask = |text: &str| match &secret {
            Some(secret) => mask_secret(text, secret),
            None => text.to_string(),
        };
        record.status = Some(reply.status);
        // La porta legge al più 256 KiB (`too_large`): controllo difensivo.
        if reply.body.len() > MAX_RESPONSE_BYTES {
            return Err((StepErrorCode::TooLarge, Some(record)));
        }
        record.bytes = Some(u32::try_from(reply.body.len()).unwrap_or(u32::MAX));
        let text = mask(&String::from_utf8_lossy(&reply.body));
        record.response_body = Some(truncate_bytes(&text, MAX_LOGGED_BODY).to_string());
        if !step.any_status && !(200..300).contains(&reply.status) {
            return Err((StepErrorCode::Status, Some(record)));
        }
        let mut assigned: Vec<&str> = Vec::new();
        if let Some(var) = &step.status_var {
            self.vars.set(var, &mask(&reply.status.to_string()));
            assigned.push(var);
        }
        if !step.extract.is_empty() {
            let Ok(json) = serde_json::from_slice::<serde_json::Value>(&reply.body) else {
                return Err((StepErrorCode::InvalidJson, Some(record)));
            };
            for (var, pointer) in &step.extract {
                let value = extract(&json, pointer).unwrap_or_default();
                // Il segreto riflesso dal server non entra mai nelle variabili.
                self.vars.set(var, &mask(&value));
                assigned.push(var);
            }
        }
        let vars = assigned
            .iter()
            .map(|name| VarRecord {
                name: (*name).to_string(),
                value: self.vars.get(name).to_string(),
            })
            .collect();
        Ok((record, vars))
    }
}

/// I campi di un `CStep::Script`, presi in prestito.
struct ScriptCall<'s> {
    script_id: &'s str,
    timeout: Duration,
    outputs: &'s [String],
    destinations: &'s [(String, Destination)],
    on_error: Option<&'s [CStep]>,
}

fn set_note_text(note: SetNote) -> Option<&'static str> {
    match note {
        SetNote::Stored => None,
        SetNote::Truncated => Some("valore troncato a 4 KiB"),
        SetNote::TooMany => Some("troppe variabili: non assegnata"),
        SetNote::ReadOnly => Some("variabile predefinita: non assegnata"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compile::{Mode, compile};
    use crate::http::{HttpReply, PreparedRequest};
    use crate::ports::ScriptOutcome;
    use crate::runs::{ScriptErrorRecord, ScriptLogRecord};
    use mongodb::bson::oid::ObjectId;
    use serde_json::{Value, json};
    use std::collections::VecDeque;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};
    use yggdrasil_vault::SecretKind;
    use yggdrasil_wire::flow::Step;

    const SECRET_ID: &str = "6760a1b2c3d4e5f607182930";

    #[derive(Default)]
    struct FakeCall {
        events: Mutex<Vec<String>>,
        digits: Mutex<VecDeque<char>>,
        play_digit: Mutex<Option<char>>,
        hang_after: Option<Duration>,
        play_for: Duration,
        digit_delay: Duration,
        sound_missing: bool,
    }

    impl FakeCall {
        fn log(&self, event: String) {
            self.events.lock().unwrap().push(event);
        }
        fn events(&self) -> Vec<String> {
            self.events.lock().unwrap().clone()
        }
    }

    impl CallPort for FakeCall {
        fn answer(&self) -> BoxFuture<'_, Result<(), CallError>> {
            Box::pin(async move {
                self.log("answer".into());
                Ok(())
            })
        }
        fn play(
            &self,
            sound: &str,
            _stop_on_digit: bool,
        ) -> BoxFuture<'_, Result<Option<char>, CallError>> {
            let sound = sound.to_string();
            Box::pin(async move {
                self.log(format!("play:{sound}"));
                tokio::time::sleep(self.play_for).await;
                if self.sound_missing {
                    return Err(CallError::SoundMissing);
                }
                Ok(self.play_digit.lock().unwrap().take())
            })
        }
        fn next_digit(&self, _timeout: Duration) -> BoxFuture<'_, Result<Option<char>, CallError>> {
            Box::pin(async move {
                tokio::time::sleep(self.digit_delay).await;
                Ok(self.digits.lock().unwrap().pop_front())
            })
        }
        fn hung_up(&self) -> BoxFuture<'_, ()> {
            Box::pin(async move {
                match self.hang_after {
                    Some(after) => tokio::time::sleep(after).await,
                    None => std::future::pending().await,
                }
            })
        }
    }

    struct Scripted {
        delay: Duration,
        result: Result<(u16, Vec<u8>), StepErrorCode>,
    }

    fn reply(status: u16, body: &str) -> Scripted {
        Scripted {
            delay: Duration::ZERO,
            result: Ok((status, body.as_bytes().to_vec())),
        }
    }

    fn failure(code: StepErrorCode) -> Scripted {
        Scripted {
            delay: Duration::ZERO,
            result: Err(code),
        }
    }

    #[derive(Default)]
    struct FakeHttp {
        script: Mutex<VecDeque<Scripted>>,
        sent: Mutex<Vec<String>>,
        bodies: Mutex<Vec<String>>,
        cancelled: Arc<AtomicBool>,
    }

    impl FakeHttp {
        fn with(items: Vec<Scripted>) -> FakeHttp {
            FakeHttp {
                script: Mutex::new(items.into()),
                ..Default::default()
            }
        }
    }

    struct DropFlag {
        flag: Arc<AtomicBool>,
        done: bool,
    }

    impl Drop for DropFlag {
        fn drop(&mut self) {
            if !self.done {
                self.flag.store(true, Ordering::SeqCst);
            }
        }
    }

    impl HttpPort for FakeHttp {
        fn send(
            &self,
            request: PreparedRequest,
            _timeout: Duration,
        ) -> BoxFuture<'_, Result<HttpReply, StepErrorCode>> {
            self.sent.lock().unwrap().push(request.url.clone());
            self.bodies.lock().unwrap().push(
                String::from_utf8_lossy(request.body.as_deref().unwrap_or_default()).into_owned(),
            );
            let next = self
                .script
                .lock()
                .unwrap()
                .pop_front()
                .unwrap_or_else(|| reply(200, "{}"));
            let flag = self.cancelled.clone();
            Box::pin(async move {
                let mut guard = DropFlag { flag, done: false };
                tokio::time::sleep(next.delay).await;
                guard.done = true;
                next.result.map(|(status, body)| HttpReply { status, body })
            })
        }
    }

    struct FakeSecrets;

    impl SecretPort for FakeSecrets {
        fn resolve<'a>(&'a self, id: &'a str) -> BoxFuture<'a, Result<SecretValue, ()>> {
            Box::pin(async move {
                if id == SECRET_ID {
                    Ok(SecretValue {
                        kind: SecretKind::Token,
                        username: None,
                        value: "tok-123".to_string().into(),
                    })
                } else {
                    Err(())
                }
            })
        }
    }

    fn input(steps: Value, total_s: u64) -> RunInput {
        let steps: Vec<Step> = serde_json::from_value(steps).unwrap();
        RunInput {
            flow: FlowRef {
                kind: "actuator".into(),
                id: ObjectId::new(),
                number: "600".into(),
                name: "Cancello".into(),
            },
            run_id: ObjectId::parse_str(RUN_ID).unwrap(),
            compiled: compile(&steps, Mode::Actuator).unwrap(),
            total: Duration::from_secs(total_s),
            predefined: Predefined {
                caller_number: "+39333".into(),
                caller_name: String::new(),
                caller_extension: String::new(),
                dialed: "600".into(),
                call_id: "c1".into(),
                flow_kind: "actuator".into(),
                flow_name: "Cancello".into(),
                flow_number: "600".into(),
                tenant_slug: "acme".into(),
                now: "2026-12-20T10:00:00[Europe/Rome]".parse().unwrap(),
            },
            needs_answer: true,
        }
    }

    async fn go(steps: Value, call: &FakeCall, http: &FakeHttp) -> (RunEnd, Vec<StepRecord>) {
        run(
            input(steps, 120),
            call,
            http,
            &FakeSecrets,
            &FakeScripts::default(),
        )
        .await
    }

    fn get(url: &str) -> Value {
        json!({"type": "http", "method": "GET", "url": url})
    }

    fn var_of(record: &StepRecord, name: &str) -> String {
        record
            .vars
            .iter()
            .find(|v| v.name == name)
            .map(|v| v.value.clone())
            .unwrap_or_else(|| "<assente>".into())
    }

    #[tokio::test(start_paused = true)]
    async fn every_step_type_runs() {
        let http = FakeHttp::with(vec![reply(200, r#"{"s":"open"}"#)]);
        let call = FakeCall::default();
        let steps = json!([
            {"type": "set", "var": "a", "value": "1"},
            {"type": "http", "method": "GET", "url": "https://h.example/x",
             "extract": [{"var": "s", "pointer": "/s"}]},
            {"type": "if", "match": "all",
             "conditions": [{"var": "s", "op": "eq", "value": "open"}],
             "then": [{"type": "wait", "seconds": 1}]},
            {"type": "play", "sound": "ok"},
            {"type": "read_digits", "var": "c", "max_digits": 2, "timeout_s": 3},
            {"type": "hangup"}
        ]);
        let (end, records) = go(steps, &call, &http).await;
        assert_eq!(end, RunEnd::Hangup);
        let kinds: Vec<_> = records.iter().map(|r| r.kind.as_str()).collect();
        assert_eq!(
            kinds,
            ["set", "http", "if", "wait", "play", "read_digits", "hangup"]
        );
        assert_eq!(records[3].path, "2.then.0");
        assert_eq!(records[2].branch.as_deref(), Some("then"));
        assert_eq!(records[2].condition_results, vec![true]);
    }

    #[tokio::test(start_paused = true)]
    async fn end_is_completed() {
        let (end, records) = go(
            json!([{"type": "set", "var": "a", "value": "1"}]),
            &FakeCall::default(),
            &FakeHttp::default(),
        )
        .await;
        assert_eq!(end, RunEnd::Completed);
        assert_eq!(records.len(), 1);
    }

    #[tokio::test(start_paused = true)]
    async fn hangup_step_is_hangup() {
        let (end, _) = go(
            json!([{"type": "hangup"}]),
            &FakeCall::default(),
            &FakeHttp::default(),
        )
        .await;
        assert_eq!(end, RunEnd::Hangup);
    }

    #[tokio::test(start_paused = true)]
    async fn goto_terminates() {
        let (end, records) = go(
            json!([
                {"type": "goto", "destination": {"kind": "extension", "number": "201"}},
                {"type": "set", "var": "a", "value": "1"}
            ]),
            &FakeCall::default(),
            &FakeHttp::default(),
        )
        .await;
        assert!(
            matches!(&end, RunEnd::Goto { destination, path } if destination.number == "201" && path == "0"),
            "{end:?}"
        );
        assert_eq!(records.len(), 1);
    }

    #[tokio::test(start_paused = true)]
    async fn on_error_runs_and_continues_with_error_code() {
        let http = FakeHttp::with(vec![failure(StepErrorCode::Network)]);
        let steps = json!([
            {"type": "http", "method": "GET", "url": "https://h.example/x",
             "on_error": [{"type": "set", "var": "e", "value": "{{error.code}}"}]},
            {"type": "set", "var": "after", "value": "1"}
        ]);
        let (end, records) = go(steps, &FakeCall::default(), &http).await;
        assert_eq!(end, RunEnd::Completed);
        assert_eq!(records[0].result, StepResult::HandledError);
        assert_eq!(records[0].error.as_deref(), Some("network"));
        assert_eq!(var_of(&records[0], "error.code"), "network");
        assert_eq!(records[1].path, "0.on_error.0");
        assert_eq!(var_of(&records[1], "e"), "network");
        assert_eq!(records[2].path, "1");
    }

    #[tokio::test(start_paused = true)]
    async fn error_inside_on_error_fails() {
        let http = FakeHttp::with(vec![
            failure(StepErrorCode::Network),
            failure(StepErrorCode::Tls),
        ]);
        let steps = json!([
            {"type": "http", "method": "GET", "url": "https://h.example/x",
             "on_error": [{"type": "http", "method": "GET", "url": "https://h.example/y",
                           "on_error": [{"type": "hangup"}]}]}
        ]);
        let (end, _) = go(steps, &FakeCall::default(), &http).await;
        assert_eq!(
            end,
            RunEnd::Failed {
                code: StepErrorCode::Tls,
                path: "0.on_error.0".into()
            }
        );
    }

    #[tokio::test(start_paused = true)]
    async fn error_without_branch_fails_with_path() {
        let http = FakeHttp::with(vec![failure(StepErrorCode::Network)]);
        let steps = json!([
            {"type": "set", "var": "a", "value": "1"},
            {"type": "if", "match": "all",
             "conditions": [{"var": "a", "op": "eq", "value": "1"}],
             "then": [get("https://h.example/x")]}
        ]);
        let (end, records) = go(steps, &FakeCall::default(), &http).await;
        assert_eq!(
            end,
            RunEnd::Failed {
                code: StepErrorCode::Network,
                path: "1.then.0".into()
            }
        );
        assert_eq!(records.last().unwrap().result, StepResult::Error);
    }

    #[tokio::test(start_paused = true)]
    async fn step_timeout() {
        let http = FakeHttp::with(vec![Scripted {
            delay: Duration::from_secs(10),
            result: Ok((200, b"{}".to_vec())),
        }]);
        let steps = json!([
            {"type": "http", "method": "GET", "url": "https://h.example/x", "timeout_s": 2}
        ]);
        let before = Instant::now();
        let (end, _) = go(steps, &FakeCall::default(), &http).await;
        assert_eq!(
            end,
            RunEnd::Failed {
                code: StepErrorCode::Timeout,
                path: "0".into()
            }
        );
        assert_eq!(before.elapsed(), Duration::from_secs(2));
    }

    #[tokio::test(start_paused = true)]
    async fn total_timeout_during_play_wait_read_digits() {
        let cases = [
            json!([{"type": "wait", "seconds": 60}]),
            json!([{"type": "play", "sound": "lungo"}]),
            json!([{"type": "read_digits", "var": "c", "max_digits": 4, "timeout_s": 60}]),
        ];
        for steps in cases {
            let call = FakeCall {
                play_for: Duration::from_secs(500),
                digit_delay: Duration::from_secs(500),
                ..Default::default()
            };
            let before = Instant::now();
            let (end, records) = run(
                input(steps, 10),
                &call,
                &FakeHttp::default(),
                &FakeSecrets,
                &FakeScripts::default(),
            )
            .await;
            assert_eq!(end, RunEnd::TimedOut);
            assert_eq!(before.elapsed(), Duration::from_secs(10));
            assert_eq!(records.last().unwrap().result, StepResult::Cancelled);
        }
    }

    #[tokio::test(start_paused = true)]
    async fn caller_hangup_during_http_cancels() {
        let http = FakeHttp::with(vec![Scripted {
            delay: Duration::from_secs(20),
            result: Ok((200, b"{}".to_vec())),
        }]);
        let call = FakeCall {
            hang_after: Some(Duration::from_secs(1)),
            ..Default::default()
        };
        let steps = json!([
            {"type": "http", "method": "GET", "url": "https://h.example/x?k=1", "timeout_s": 30}
        ]);
        let (end, records) = go(steps, &call, &http).await;
        assert_eq!(end, RunEnd::CallerHangup);
        let cancelled = records[0].http.as_ref().unwrap();
        assert_eq!(cancelled.method, "GET");
        assert_eq!(cancelled.url, "https://h.example/x");
        assert!(http.cancelled.load(Ordering::SeqCst));
        assert_eq!(records[0].result, StepResult::Cancelled);
    }

    #[tokio::test(start_paused = true)]
    async fn lazy_answer() {
        let call = FakeCall::default();
        let steps = json!([
            get("https://h.example/x"),
            {"type": "wait", "seconds": 1},
            {"type": "goto", "destination": {"kind": "extension", "number": "201"}}
        ]);
        go(steps, &call, &FakeHttp::default()).await;
        assert!(call.events().is_empty());

        let call = FakeCall::default();
        let steps = json!([
            get("https://h.example/x"),
            {"type": "play", "sound": "a"},
            {"type": "play", "sound": "b"}
        ]);
        go(steps, &call, &FakeHttp::default()).await;
        assert_eq!(call.events(), ["answer", "play:a", "play:b"]);
    }

    async fn digits_case(queue: &str, play_digit: Option<char>, step: Value) -> String {
        let call = FakeCall {
            digits: Mutex::new(queue.chars().collect()),
            play_digit: Mutex::new(play_digit),
            ..Default::default()
        };
        let (end, records) = go(json!([step]), &call, &FakeHttp::default()).await;
        assert_eq!(end, RunEnd::Completed);
        var_of(&records[0], "c")
    }

    #[tokio::test(start_paused = true)]
    async fn read_digits_rules() {
        let with_hash = json!({"type": "read_digits", "var": "c", "max_digits": 6,
            "timeout_s": 5, "terminator": "#"});
        assert_eq!(digits_case("12#9", None, with_hash).await, "12");
        let max3 = json!({"type": "read_digits", "var": "c", "max_digits": 3, "timeout_s": 5});
        assert_eq!(digits_case("1234", None, max3.clone()).await, "123");
        assert_eq!(digits_case("", None, max3).await, "");
        let prompt = json!({"type": "read_digits", "var": "c", "prompt": "chiedi",
            "max_digits": 4, "timeout_s": 5, "terminator": "#"});
        assert_eq!(digits_case("8#", Some('7'), prompt).await, "78");
    }

    #[tokio::test(start_paused = true)]
    async fn status_var_and_extract() {
        let http = FakeHttp::with(vec![reply(201, r#"{"a":{"b":"x"}}"#)]);
        let steps = json!([
            {"type": "http", "method": "GET", "url": "https://h.example/x",
             "status_var": "s", "extract": [{"var": "c", "pointer": "/a/b"}]}
        ]);
        let (end, records) = go(steps, &FakeCall::default(), &http).await;
        assert_eq!(end, RunEnd::Completed);
        assert_eq!(var_of(&records[0], "s"), "201");
        assert_eq!(var_of(&records[0], "c"), "x");
        assert_eq!(records[0].http.as_ref().unwrap().status, Some(201));
    }

    #[tokio::test(start_paused = true)]
    async fn invalid_json_only_with_extract() {
        let plain = json!([get("https://h.example/x")]);
        let http = FakeHttp::with(vec![reply(200, "non json")]);
        let (end, _) = go(plain, &FakeCall::default(), &http).await;
        assert_eq!(end, RunEnd::Completed);
        let steps = json!([
            {"type": "http", "method": "GET", "url": "https://h.example/x",
             "extract": [{"var": "c", "pointer": "/a"}]}
        ]);
        let http = FakeHttp::with(vec![reply(200, "non json")]);
        let (end, _) = go(steps, &FakeCall::default(), &http).await;
        assert!(matches!(
            end,
            RunEnd::Failed {
                code: StepErrorCode::InvalidJson,
                ..
            }
        ));
    }

    #[tokio::test(start_paused = true)]
    async fn any_status_accepts_500() {
        let http = FakeHttp::with(vec![reply(500, "boom")]);
        let (end, _) = go(
            json!([get("https://h.example/x")]),
            &FakeCall::default(),
            &http,
        )
        .await;
        assert!(matches!(
            end,
            RunEnd::Failed {
                code: StepErrorCode::Status,
                ..
            }
        ));
        let http = FakeHttp::with(vec![reply(500, "boom")]);
        let steps = json!([
            {"type": "http", "method": "GET", "url": "https://h.example/x",
             "any_status": true, "status_var": "s"}
        ]);
        let (end, records) = go(steps, &FakeCall::default(), &http).await;
        assert_eq!(end, RunEnd::Completed);
        assert_eq!(var_of(&records[0], "s"), "500");
    }

    #[tokio::test(start_paused = true)]
    async fn redirect_is_status_error() {
        let http = FakeHttp::with(vec![reply(302, "")]);
        let (end, _) = go(
            json!([get("https://h.example/x")]),
            &FakeCall::default(),
            &http,
        )
        .await;
        assert!(matches!(
            end,
            RunEnd::Failed {
                code: StepErrorCode::Status,
                ..
            }
        ));
    }

    #[tokio::test(start_paused = true)]
    async fn secret_unavailable_code() {
        let steps = json!([
            {"type": "http", "method": "GET", "url": "https://h.example/x",
             "auth": {"secret_id": "6760a1b2c3d4e5f6071829ff", "mode": "bearer"}}
        ]);
        let http = FakeHttp::default();
        let (end, _) = go(steps, &FakeCall::default(), &http).await;
        assert!(matches!(
            end,
            RunEnd::Failed {
                code: StepErrorCode::SecretUnavailable,
                ..
            }
        ));
        assert!(http.sent.lock().unwrap().is_empty());
    }

    #[tokio::test(start_paused = true)]
    async fn dot_segment_variable_fails_without_request() {
        let http = FakeHttp::default();
        let steps = json!([
            {"type": "set", "var": "n", "value": ".."},
            {"type": "http", "method": "GET", "url": "https://h.example/doors/{{n}}/open",
             "on_error": [{"type": "set", "var": "e", "value": "{{error.code}}"}]}
        ]);
        let (end, records) = go(steps, &FakeCall::default(), &http).await;
        assert_eq!(end, RunEnd::Completed);
        assert!(http.sent.lock().unwrap().is_empty());
        assert_eq!(records[1].result, StepResult::HandledError);
        assert_eq!(var_of(&records[2], "e"), "blocked");
    }

    #[tokio::test(start_paused = true)]
    async fn request_body_hidden_and_response_masked_with_auth() {
        let http = FakeHttp::with(vec![reply(200, "eco tok-123 fine")]);
        let steps = json!([
            {"type": "http", "method": "POST", "url": "https://h.example/x",
             "auth": {"secret_id": SECRET_ID, "mode": "bearer"},
             "body": {"kind": "text", "content_type": "text/plain", "template": "ciao"}}
        ]);
        let (_, records) = go(steps, &FakeCall::default(), &http).await;
        let record = records[0].http.as_ref().unwrap();
        assert_eq!(record.request_body, None);
        assert_eq!(record.response_body.as_deref(), Some("eco *** fine"));
    }

    #[tokio::test(start_paused = true)]
    async fn extracted_secret_echo_is_masked_in_vars_and_later_requests() {
        let http = FakeHttp::with(vec![reply(200, r#"{"token":"tok-123"}"#), reply(200, "{}")]);
        let steps = json!([
            {"type": "http", "method": "GET", "url": "https://h.example/x",
             "auth": {"secret_id": SECRET_ID, "mode": "bearer"},
             "extract": [{"var": "tok", "pointer": "/token"}]},
            {"type": "set", "var": "nota", "value": "{{tok}}"},
            {"type": "http", "method": "POST", "url": "https://h.example/y",
             "body": {"kind": "text", "content_type": "text/plain", "template": "t={{tok}}"}}
        ]);
        let (end, records) = go(steps, &FakeCall::default(), &http).await;
        assert_eq!(end, RunEnd::Completed);
        assert_eq!(var_of(&records[0], "tok"), "***");
        assert_eq!(var_of(&records[1], "nota"), "***");
        assert_eq!(http.bodies.lock().unwrap()[1], "t=***");
        assert_eq!(
            records[2].http.as_ref().unwrap().request_body.as_deref(),
            Some("t=***")
        );
        assert!(!format!("{records:?}").contains("tok-123"));
    }

    #[tokio::test(start_paused = true)]
    async fn oversized_body_is_too_large() {
        let http = FakeHttp::with(vec![Scripted {
            delay: Duration::ZERO,
            result: Ok((200, vec![b'a'; crate::limits::MAX_RESPONSE_BYTES + 1])),
        }]);
        let (end, records) = go(
            json!([get("https://h.example/x")]),
            &FakeCall::default(),
            &http,
        )
        .await;
        assert!(matches!(
            end,
            RunEnd::Failed {
                code: StepErrorCode::TooLarge,
                ..
            }
        ));
        assert_eq!(records[0].http.as_ref().unwrap().response_body, None);
    }

    const SCRIPT_ID: &str = "6761a1b2c3d4e5f607182931";
    const RUN_ID: &str = "6760a1b2c3d4e5f607182930";

    fn script_record() -> ScriptRecord {
        ScriptRecord {
            id: SCRIPT_ID.into(),
            name: "crm_moroso".into(),
            revision: 3,
            language: yggdrasil_wire::scripts::Language::Javascript,
            sha: "0123456789ab".into(),
            http: vec![],
            exec: vec![],
            logs: vec![ScriptLogRecord {
                level: "info".into(),
                text: "chiamato".into(),
            }],
            error: None,
            db: vec![],
        }
    }

    fn script_ok(vars: &[(&str, &str)], destination: Option<&str>) -> ScriptOutcome {
        ScriptOutcome {
            vars: vars
                .iter()
                .map(|(name, value)| (name.to_string(), value.to_string()))
                .collect(),
            destination: destination.map(str::to_string),
            record: script_record(),
        }
    }

    fn script_err(code: StepErrorCode) -> ScriptFailure {
        let mut record = script_record();
        record.error = Some(ScriptErrorRecord {
            kind: "exception".into(),
            message: Some("x is not defined".into()),
            line: Some(3),
        });
        ScriptFailure { code, record }
    }

    /// Porta degli script finta: restituisce `result` dopo `delay`, annota
    /// le richieste e se il futuro è caduto prima della fine.
    struct FakeScripts {
        result: Result<ScriptOutcome, ScriptFailure>,
        delay: Duration,
        requests: Mutex<Vec<(ScriptRun, Duration)>>,
        dropped: Arc<AtomicBool>,
    }

    impl Default for FakeScripts {
        fn default() -> FakeScripts {
            FakeScripts::with(Ok(script_ok(&[], None)))
        }
    }

    impl FakeScripts {
        fn with(result: Result<ScriptOutcome, ScriptFailure>) -> FakeScripts {
            FakeScripts {
                result,
                delay: Duration::ZERO,
                requests: Mutex::new(Vec::new()),
                dropped: Arc::new(AtomicBool::new(false)),
            }
        }
        fn slow(delay: Duration) -> FakeScripts {
            FakeScripts {
                delay,
                ..FakeScripts::default()
            }
        }
    }

    impl ScriptPort for FakeScripts {
        fn run(
            &self,
            request: ScriptRun,
            timeout: Duration,
        ) -> BoxFuture<'_, Result<ScriptOutcome, ScriptFailure>> {
            self.requests.lock().unwrap().push((request, timeout));
            let flag = self.dropped.clone();
            Box::pin(async move {
                let mut guard = DropFlag { flag, done: false };
                tokio::time::sleep(self.delay).await;
                guard.done = true;
                self.result.clone()
            })
        }
    }

    async fn go_script(
        steps: Value,
        call: &FakeCall,
        scripts: &FakeScripts,
        total_s: u64,
    ) -> (RunEnd, Vec<StepRecord>) {
        run(
            input(steps, total_s),
            call,
            &FakeHttp::default(),
            &FakeSecrets,
            scripts,
        )
        .await
    }

    fn script_step(extra: Value) -> Value {
        let mut step = json!({"type": "script", "script_id": SCRIPT_ID});
        step.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        step
    }

    /// Le variabili restituite fra gli `outputs` si assegnano (le altre no);
    /// la porta riceve tutte le variabili, `outputs`, chiavi e il tempo del
    /// passo; il registro porta la voce `script`.
    #[tokio::test(start_paused = true)]
    async fn script_success_sets_vars() {
        let scripts = FakeScripts::with(Ok(script_ok(&[("moroso", "si"), ("intruso", "x")], None)));
        let steps = json!([
            {"type": "set", "var": "prima", "value": "1"},
            script_step(json!({"outputs": ["moroso", "nota"], "timeout_s": 7,
                "destinations": [{"key": "amministrazione",
                    "destination": {"kind": "extension", "number": "201"}}]})),
            {"type": "set", "var": "dopo", "value": "{{moroso}}"}
        ]);
        let (end, records) = go_script(steps, &FakeCall::default(), &scripts, 120).await;
        assert_eq!(end, RunEnd::Completed);
        assert_eq!(records[1].kind, "script");
        assert_eq!(records[1].result, StepResult::Ok);
        assert_eq!(var_of(&records[1], "moroso"), "si");
        assert_eq!(var_of(&records[1], "intruso"), "<assente>");
        assert_eq!(records[1].script, Some(script_record()));
        assert_eq!(var_of(&records[2], "dopo"), "si");

        let requests = scripts.requests.lock().unwrap();
        let (request, timeout) = &requests[0];
        assert_eq!(*timeout, Duration::from_secs(7));
        assert_eq!(request.script_id, SCRIPT_ID);
        assert_eq!(request.outputs, ["moroso", "nota"]);
        assert_eq!(request.destinations, ["amministrazione"]);
        assert_eq!(
            request.vars.get("caller.number").map(String::as_str),
            Some("+39333")
        );
        assert_eq!(request.vars.get("prima").map(String::as_str), Some("1"));
        assert!(!request.vars.contains_key("moroso"));
        // L'origine viene dal flusso e dall'id dell'esecuzione (P8).
        assert_eq!(
            request.origin.audit_text(),
            format!("actuator Cancello run {RUN_ID}")
        );
    }

    /// Una destinazione scelta termina come un `goto`, col percorso del
    /// passo; una chiave sconosciuta è un errore `script`.
    #[tokio::test(start_paused = true)]
    async fn script_destination_is_goto_with_path() {
        let steps = json!([
            {"type": "set", "var": "a", "value": "1"},
            {"type": "if", "match": "all",
             "conditions": [{"var": "a", "op": "eq", "value": "1"}],
             "then": [script_step(json!({"destinations": [
                 {"key": "amministrazione",
                  "destination": {"kind": "extension", "number": "201"}}]}))]},
            {"type": "set", "var": "mai", "value": "1"}
        ]);
        let scripts = FakeScripts::with(Ok(script_ok(&[], Some("amministrazione"))));
        let (end, records) = go_script(steps.clone(), &FakeCall::default(), &scripts, 120).await;
        assert!(
            matches!(&end, RunEnd::Goto { destination, path }
                if destination.number == "201" && path == "1.then.0"),
            "{end:?}"
        );
        assert_eq!(records.last().unwrap().kind, "script");
        assert_eq!(records.last().unwrap().result, StepResult::Ok);

        let scripts = FakeScripts::with(Ok(script_ok(&[], Some("sconosciuta"))));
        let (end, _) = go_script(steps, &FakeCall::default(), &scripts, 120).await;
        assert_eq!(
            end,
            RunEnd::Failed {
                code: StepErrorCode::Script,
                path: "1.then.0".into()
            }
        );
    }

    /// `on_error` vede `error.code` per ogni codice di uno script e la
    /// sequenza prosegue.
    #[tokio::test(start_paused = true)]
    async fn script_on_error_gets_code() {
        for code in [
            StepErrorCode::Script,
            StepErrorCode::Memory,
            StepErrorCode::Sandbox,
            StepErrorCode::Timeout,
        ] {
            let scripts = FakeScripts::with(Err(script_err(code)));
            let steps = json!([
                script_step(json!({"outputs": ["moroso"],
                    "on_error": [{"type": "set", "var": "e", "value": "{{error.code}}"}]})),
                {"type": "set", "var": "dopo", "value": "1"}
            ]);
            let (end, records) = go_script(steps, &FakeCall::default(), &scripts, 120).await;
            assert_eq!(end, RunEnd::Completed, "{code:?}");
            assert_eq!(records[0].result, StepResult::HandledError);
            assert_eq!(records[0].error.as_deref(), Some(code.as_str()));
            assert_eq!(var_of(&records[0], "error.code"), code.as_str());
            assert_eq!(records[1].path, "0.on_error.0");
            assert_eq!(var_of(&records[1], "e"), code.as_str());
            assert_eq!(records[2].path, "1");
        }
    }

    #[tokio::test(start_paused = true)]
    async fn script_error_without_on_error_fails() {
        let scripts = FakeScripts::with(Err(script_err(StepErrorCode::Script)));
        let steps = json!([
            script_step(json!({})),
            {"type": "set", "var": "mai", "value": "1"}
        ]);
        let (end, records) = go_script(steps, &FakeCall::default(), &scripts, 120).await;
        assert_eq!(
            end,
            RunEnd::Failed {
                code: StepErrorCode::Script,
                path: "0".into()
            }
        );
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].result, StepResult::Error);
        // un errore dentro un `on_error` chiude la sequenza anche se lo
        // script ha il suo `on_error`
        let steps = json!([
            {"type": "http", "method": "GET", "url": "https://h.example/x",
             "on_error": [script_step(json!({"on_error": [{"type": "hangup"}]}))]}
        ]);
        let http = FakeHttp::with(vec![failure(StepErrorCode::Network)]);
        let scripts = FakeScripts::with(Err(script_err(StepErrorCode::Memory)));
        let (end, _) = run(
            input(steps, 120),
            &FakeCall::default(),
            &http,
            &FakeSecrets,
            &scripts,
        )
        .await;
        assert_eq!(
            end,
            RunEnd::Failed {
                code: StepErrorCode::Memory,
                path: "0.on_error.0".into()
            }
        );
    }

    /// Il tempo del passo lascia cadere il futuro della porta (che uccide il
    /// processo) e fallisce con `timeout`.
    #[tokio::test(start_paused = true)]
    async fn script_step_timeout_drops_future() {
        let scripts = FakeScripts::slow(Duration::from_secs(10));
        let before = Instant::now();
        let (end, records) = go_script(
            json!([script_step(json!({"timeout_s": 2}))]),
            &FakeCall::default(),
            &scripts,
            120,
        )
        .await;
        assert_eq!(
            end,
            RunEnd::Failed {
                code: StepErrorCode::Timeout,
                path: "0".into()
            }
        );
        assert_eq!(before.elapsed(), Duration::from_secs(2));
        assert!(scripts.dropped.load(Ordering::SeqCst));
        assert_eq!(records[0].result, StepResult::Error);
        assert_eq!(records[0].error.as_deref(), Some("timeout"));
    }

    #[tokio::test(start_paused = true)]
    async fn script_total_timeout_drops_future() {
        let scripts = FakeScripts::slow(Duration::from_secs(60));
        let before = Instant::now();
        let (end, records) = go_script(
            json!([script_step(json!({"timeout_s": 30}))]),
            &FakeCall::default(),
            &scripts,
            10,
        )
        .await;
        assert_eq!(end, RunEnd::TimedOut);
        assert_eq!(before.elapsed(), Duration::from_secs(10));
        assert!(scripts.dropped.load(Ordering::SeqCst));
        assert_eq!(records[0].kind, "script");
        assert_eq!(records[0].result, StepResult::Cancelled);
    }

    #[tokio::test(start_paused = true)]
    async fn script_hangup_drops_future() {
        let scripts = FakeScripts::slow(Duration::from_secs(20));
        let call = FakeCall {
            hang_after: Some(Duration::from_secs(1)),
            ..Default::default()
        };
        let (end, records) = go_script(
            json!([script_step(json!({"timeout_s": 30}))]),
            &call,
            &scripts,
            120,
        )
        .await;
        assert_eq!(end, RunEnd::CallerHangup);
        assert!(scripts.dropped.load(Ordering::SeqCst));
        assert_eq!(records[0].result, StepResult::Cancelled);
    }

    /// Il registro della porta si scrive anche quando lo script fallisce,
    /// con e senza `on_error`.
    #[tokio::test(start_paused = true)]
    async fn script_record_written_on_failure() {
        let failure = script_err(StepErrorCode::Script);
        for steps in [
            json!([script_step(json!({}))]),
            json!([script_step(json!({"on_error": []}))]),
        ] {
            let scripts = FakeScripts::with(Err(failure.clone()));
            let (_, records) = go_script(steps, &FakeCall::default(), &scripts, 120).await;
            assert_eq!(records[0].script.as_ref(), Some(&failure.record));
            assert_eq!(records[0].error.as_deref(), Some("script"));
        }
    }

    #[test]
    fn prepare_auth_modes() {
        use crate::http::prepare;
        use crate::template::tests::test_vars;
        let vars = test_vars();
        let secret = SecretValue {
            kind: SecretKind::Basic,
            username: Some("mario".into()),
            value: "pw secret".to_string().into(),
        };
        let build = |auth: Value| {
            let steps: Vec<Step> = serde_json::from_value(json!([
                {"type": "http", "method": "GET", "url": "https://h.example/x?a=1",
                 "auth": auth}
            ]))
            .unwrap();
            let flow = compile(&steps, Mode::Actuator).unwrap();
            let CStep::Http(step) = &flow.steps[0] else {
                panic!("passo http atteso");
            };
            prepare(step, &vars, Some(&secret)).unwrap()
        };
        let header_of = |request: &PreparedRequest, name: &str| {
            request
                .headers
                .iter()
                .find(|(n, _)| n == name)
                .map(|(_, v)| v.clone())
        };
        let bearer = build(json!({"secret_id": SECRET_ID, "mode": "bearer"}));
        assert_eq!(
            header_of(&bearer, "Authorization").as_deref(),
            Some("Bearer pw secret")
        );
        let basic = build(json!({"secret_id": SECRET_ID, "mode": "basic"}));
        assert_eq!(
            header_of(&basic, "Authorization").as_deref(),
            Some("Basic bWFyaW86cHcgc2VjcmV0")
        );
        let header = build(json!({"secret_id": SECRET_ID, "mode": "header",
            "header_name": "X-Api-Key"}));
        assert_eq!(
            header_of(&header, "X-Api-Key").as_deref(),
            Some("pw secret")
        );
        let query = build(json!({"secret_id": SECRET_ID, "mode": "query", "param": "key"}));
        assert_eq!(query.url, "https://h.example/x?a=1&key=pw%20secret");
        for request in [&bearer, &basic, &header, &query] {
            let text = format!("{request:?}");
            assert!(!text.contains("secret") && !text.contains("a=1"), "{text}");
            assert!(text.contains("https://h.example"));
        }
    }
}
