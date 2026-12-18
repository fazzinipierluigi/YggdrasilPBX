//! Messaggi fra il server e `muspell` (§9.3 della spec, Ruling P3).
//!
//! Ogni messaggio è un oggetto JSON con il campo `t` (tipo, in snake_case) e
//! nessun campo sconosciuto (`deny_unknown_fields`): un campo in più è un errore
//! di protocollo. Il primo messaggio del server è sempre `init`, con `v` uguale
//! a [`PROTOCOL_VERSION`].
//!
//! `Debug` è scritto a mano per ogni messaggio che porta dati dello script o
//! della rete (codice, variabili, corpi, intestazioni, URL, testo dei log e
//! degli errori): nei log finiscono solo tipo, identificativi e dimensioni.

use std::collections::BTreeMap;
use std::fmt;

use serde::{Deserialize, Serialize};

/// Versione del protocollo, nel campo `v` di `init`.
pub const PROTOCOL_VERSION: u32 = 1;

/// Modo di `muspell` (primo e unico argomento del processo).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    Run,
    Check,
    Probe,
    /// Lanciatore dei programmi (pezzo 4b): in 4a `muspell` lo rifiuta.
    Exec,
}

impl Mode {
    /// Argomento della riga di comando.
    pub fn as_arg(self) -> &'static str {
        match self {
            Mode::Run => "run",
            Mode::Check => "check",
            Mode::Probe => "probe",
            Mode::Exec => "exec",
        }
    }
}

/// Linguaggio dello script.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Language {
    Javascript,
}

/// Limiti passati al figlio in `init`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChildLimits {
    pub heap_mb: u32,
    pub stack_kb: u32,
    pub max_http: u32,
    pub max_exec: u32,
    pub max_log_lines: u32,
}

/// Primo messaggio del server.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Init {
    pub v: u32,
    pub mode: Mode,
    pub language: Language,
    /// Codice dello script; nel modo `probe` i percorsi da aprire, uno per
    /// riga (Ruling P7).
    pub code: String,
    pub vars: BTreeMap<String, String>,
    /// Millisecondi rimasti al passo.
    pub deadline_ms: u64,
    pub limits: ChildLimits,
    pub outputs: Vec<String>,
    pub destinations: Vec<String>,
    /// Nomi dei permessi di credenziale, mai i valori.
    pub http_grants: Vec<String>,
    pub exec_grants: Vec<String>,
}

impl fmt::Debug for Init {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Init")
            .field("v", &self.v)
            .field("mode", &self.mode)
            .field("language", &self.language)
            .field("code_bytes", &self.code.len())
            .field("vars", &self.vars.len())
            .field("deadline_ms", &self.deadline_ms)
            .field("limits", &self.limits)
            .field("outputs", &self.outputs.len())
            .field("destinations", &self.destinations.len())
            .field("http_grants", &self.http_grants.len())
            .field("exec_grants", &self.exec_grants.len())
            .finish()
    }
}

/// Errore restituito dal server a una richiesta `http` o `exec`
/// (`not_granted`, `limit`, `timeout`, …).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReplyError {
    pub code: String,
}

/// Risposta HTTP riuscita.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HttpResponse {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: String,
}

impl fmt::Debug for HttpResponse {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HttpResponse")
            .field("status", &self.status)
            .field("headers", &self.headers.len())
            .field("body_bytes", &self.body.len())
            .finish()
    }
}

/// Esito di un programma (pezzo 4b).
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExecResponse {
    pub exit: Option<i32>,
    pub signal: Option<i32>,
    pub stdout: String,
    pub stderr: String,
    pub timed_out: bool,
}

impl fmt::Debug for ExecResponse {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ExecResponse")
            .field("exit", &self.exit)
            .field("signal", &self.signal)
            .field("stdout_bytes", &self.stdout.len())
            .field("stderr_bytes", &self.stderr.len())
            .field("timed_out", &self.timed_out)
            .finish()
    }
}

/// Dal server a `muspell`.
///
/// Nelle risposte esattamente uno fra `ok` ed `err` è presente; chi legge
/// tratta gli altri casi come errore di protocollo.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "snake_case", deny_unknown_fields)]
pub enum ServerMsg {
    Init(Init),
    HttpReply {
        id: u32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ok: Option<HttpResponse>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        err: Option<ReplyError>,
    },
    ExecReply {
        id: u32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ok: Option<ExecResponse>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        err: Option<ReplyError>,
    },
}

/// Esito di un'`open` di prova del modo `probe` (Ruling P7).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProbeOpen {
    pub path: String,
    /// `errno` dell'`open` (0 se è riuscita: isolamento inefficace).
    pub errno: i32,
}

/// Livello di una riga di log dello script.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LogLevel {
    Info,
    Warn,
}

/// Tipo di un errore finale dello script.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorKind {
    Exception,
    Memory,
    Interrupted,
    InvalidResult,
    Syntax,
    /// Isolamento non applicato (§10.2, punto 4): il server traduce `sandbox`.
    Sandbox,
}

/// Da `muspell` al server.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "snake_case", deny_unknown_fields)]
pub enum ChildMsg {
    Ready {
        landlock_abi: u8,
        seccomp: bool,
        no_new_privs: bool,
        /// Solo nel modo `probe`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        probe: Option<Vec<ProbeOpen>>,
    },
    Http {
        id: u32,
        method: String,
        url: String,
        headers: Vec<(String, String)>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        body: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        credential: Option<String>,
        timeout_ms: u64,
    },
    Exec {
        id: u32,
        grant: String,
        args: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        stdin: Option<String>,
    },
    Log {
        level: LogLevel,
        text: String,
    },
    Result {
        vars: BTreeMap<String, String>,
        destination: Option<String>,
    },
    Error {
        kind: ErrorKind,
        message: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        line: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        column: Option<u32>,
    },
    /// Modo `check` senza errori.
    Checked(Checked),
}

/// Corpo vuoto di `checked`. Una variante unitaria di un enum con
/// `tag = "t"` accetterebbe campi sconosciuti: la struttura vuota li rifiuta.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Checked {}

impl fmt::Debug for ChildMsg {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ChildMsg::Ready {
                landlock_abi,
                seccomp,
                no_new_privs,
                probe,
            } => f
                .debug_struct("Ready")
                .field("landlock_abi", landlock_abi)
                .field("seccomp", seccomp)
                .field("no_new_privs", no_new_privs)
                .field("probe", probe)
                .finish(),
            ChildMsg::Http {
                id,
                method,
                headers,
                body,
                credential,
                timeout_ms,
                ..
            } => f
                .debug_struct("Http")
                .field("id", id)
                .field("method", method)
                .field("headers", &headers.len())
                .field("body_bytes", &body.as_ref().map(String::len))
                .field("credential", &credential.is_some())
                .field("timeout_ms", timeout_ms)
                .finish(),
            ChildMsg::Exec {
                id, grant, args, ..
            } => f
                .debug_struct("Exec")
                .field("id", id)
                .field("grant", grant)
                .field("args", &args.len())
                .finish(),
            ChildMsg::Log { level, text } => f
                .debug_struct("Log")
                .field("level", level)
                .field("text_bytes", &text.len())
                .finish(),
            ChildMsg::Result { vars, destination } => f
                .debug_struct("Result")
                .field("vars", &vars.len())
                .field("destination", &destination.is_some())
                .finish(),
            ChildMsg::Error {
                kind, line, column, ..
            } => f
                .debug_struct("Error")
                .field("kind", kind)
                .field("line", line)
                .field("column", column)
                .finish(),
            ChildMsg::Checked(_) => f.write_str("Checked"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn init() -> Init {
        Init {
            v: PROTOCOL_VERSION,
            mode: Mode::Run,
            language: Language::Javascript,
            code: "function main(v) { return { vars: { segreto: 'CODICE-X' } }; }".to_owned(),
            vars: BTreeMap::from([("caller.number".to_owned(), "0612345678".to_owned())]),
            deadline_ms: 4900,
            limits: ChildLimits {
                heap_mb: 64,
                stack_kb: 512,
                max_http: 10,
                max_exec: 4,
                max_log_lines: 50,
            },
            outputs: vec!["moroso".to_owned()],
            destinations: vec!["umano".to_owned()],
            http_grants: vec!["crm".to_owned()],
            exec_grants: Vec::new(),
        }
    }

    fn server_messages() -> Vec<ServerMsg> {
        vec![
            ServerMsg::Init(init()),
            ServerMsg::HttpReply {
                id: 1,
                ok: Some(HttpResponse {
                    status: 200,
                    headers: vec![("content-type".to_owned(), "application/json".to_owned())],
                    body: "{}".to_owned(),
                }),
                err: None,
            },
            ServerMsg::HttpReply {
                id: 2,
                ok: None,
                err: Some(ReplyError {
                    code: "not_granted".to_owned(),
                }),
            },
            ServerMsg::ExecReply {
                id: 3,
                ok: Some(ExecResponse {
                    exit: Some(0),
                    signal: None,
                    stdout: "ok\n".to_owned(),
                    stderr: String::new(),
                    timed_out: false,
                }),
                err: None,
            },
            ServerMsg::ExecReply {
                id: 4,
                ok: None,
                err: Some(ReplyError {
                    code: "not_granted".to_owned(),
                }),
            },
        ]
    }

    fn child_messages() -> Vec<ChildMsg> {
        vec![
            ChildMsg::Ready {
                landlock_abi: 6,
                seccomp: true,
                no_new_privs: true,
                probe: None,
            },
            ChildMsg::Ready {
                landlock_abi: 2,
                seccomp: true,
                no_new_privs: true,
                probe: Some(vec![ProbeOpen {
                    path: "/etc/passwd".to_owned(),
                    errno: 13,
                }]),
            },
            ChildMsg::Http {
                id: 1,
                method: "GET".to_owned(),
                url: "https://crm.example.com/clienti?n=1".to_owned(),
                headers: vec![("accept".to_owned(), "application/json".to_owned())],
                body: None,
                credential: Some("crm".to_owned()),
                timeout_ms: 2000,
            },
            ChildMsg::Exec {
                id: 2,
                grant: "stampa".to_owned(),
                args: vec!["-n".to_owned()],
                stdin: Some("testo".to_owned()),
            },
            ChildMsg::Log {
                level: LogLevel::Warn,
                text: "attenzione".to_owned(),
            },
            ChildMsg::Result {
                vars: BTreeMap::from([("moroso".to_owned(), "si".to_owned())]),
                destination: Some("umano".to_owned()),
            },
            ChildMsg::Result {
                vars: BTreeMap::new(),
                destination: None,
            },
            ChildMsg::Error {
                kind: ErrorKind::Syntax,
                message: "unexpected token".to_owned(),
                line: Some(3),
                column: Some(7),
            },
            ChildMsg::Error {
                kind: ErrorKind::Interrupted,
                message: "interrotto".to_owned(),
                line: None,
                column: None,
            },
            ChildMsg::Checked(Checked {}),
        ]
    }

    fn with_extra_field(json: &str) -> String {
        let mut value: serde_json::Value = serde_json::from_str(json).unwrap();
        value
            .as_object_mut()
            .unwrap()
            .insert("intruso".to_owned(), serde_json::Value::Bool(true));
        value.to_string()
    }

    #[test]
    fn every_message_roundtrips_and_denies_unknown_fields() {
        for msg in server_messages() {
            let json = serde_json::to_string(&msg).unwrap();
            let back: ServerMsg = serde_json::from_str(&json).unwrap();
            assert_eq!(back, msg, "{json}");
            assert!(
                serde_json::from_str::<ServerMsg>(&with_extra_field(&json)).is_err(),
                "campo sconosciuto accettato: {json}"
            );
        }
        for msg in child_messages() {
            let json = serde_json::to_string(&msg).unwrap();
            let back: ChildMsg = serde_json::from_str(&json).unwrap();
            assert_eq!(back, msg, "{json}");
            assert!(
                serde_json::from_str::<ChildMsg>(&with_extra_field(&json)).is_err(),
                "campo sconosciuto accettato: {json}"
            );
        }
        // Campo sconosciuto annidato (limiti di `init`).
        let mut value = serde_json::to_value(ServerMsg::Init(init())).unwrap();
        value["limits"]["intruso"] = serde_json::Value::from(1);
        assert!(serde_json::from_value::<ServerMsg>(value).is_err());
        // Tipo sconosciuto.
        assert!(serde_json::from_str::<ChildMsg>(r#"{"t":"spawn"}"#).is_err());
    }

    #[test]
    fn wire_names_are_the_documented_ones() {
        let init_json = serde_json::to_value(ServerMsg::Init(init())).unwrap();
        assert_eq!(init_json["t"], "init");
        assert_eq!(init_json["v"], 1);
        assert_eq!(init_json["mode"], "run");
        assert_eq!(init_json["language"], "javascript");
        let tags: Vec<String> = server_messages()
            .iter()
            .map(|m| {
                serde_json::to_value(m).unwrap()["t"]
                    .as_str()
                    .unwrap()
                    .to_owned()
            })
            .collect();
        assert_eq!(
            tags,
            [
                "init",
                "http_reply",
                "http_reply",
                "exec_reply",
                "exec_reply"
            ]
        );
        let tags: Vec<String> = child_messages()
            .iter()
            .map(|m| {
                serde_json::to_value(m).unwrap()["t"]
                    .as_str()
                    .unwrap()
                    .to_owned()
            })
            .collect();
        assert_eq!(
            tags,
            [
                "ready", "ready", "http", "exec", "log", "result", "result", "error", "error",
                "checked"
            ]
        );
        let err = serde_json::to_value(ChildMsg::Error {
            kind: ErrorKind::InvalidResult,
            message: String::new(),
            line: None,
            column: None,
        })
        .unwrap();
        assert_eq!(err["kind"], "invalid_result");
        // `destination` nullo resta presente come `null` (§9.3).
        let result = serde_json::to_value(ChildMsg::Result {
            vars: BTreeMap::new(),
            destination: None,
        })
        .unwrap();
        assert!(result["destination"].is_null());
        assert_eq!(
            [Mode::Run, Mode::Check, Mode::Probe, Mode::Exec].map(Mode::as_arg),
            ["run", "check", "probe", "exec"]
        );
    }

    #[test]
    fn init_debug_hides_code_and_vars() {
        let text = format!("{:?}", ServerMsg::Init(init()));
        for secret in ["CODICE-X", "function main", "0612345678", "caller.number"] {
            assert!(!text.contains(secret), "{secret} in {text}");
        }
        assert!(text.contains("deadline_ms"), "{text}");
        let text = format!("{:?}", server_messages()[1]);
        assert!(!text.contains("application/json"), "{text}");
        for msg in child_messages() {
            let text = format!("{msg:?}");
            for secret in [
                "crm.example.com",
                "n=1",
                "application/json",
                "testo",
                "attenzione",
                "\"si\"",
                "moroso",
                "unexpected token",
                "interrotto",
                "-n",
            ] {
                assert!(!text.contains(secret), "{secret} in {text}");
            }
        }
    }
}
