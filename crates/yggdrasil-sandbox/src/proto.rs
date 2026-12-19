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
    /// Lanciatore dei programmi (pezzo 4b, `muspell exec`).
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
    Python,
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
    /// Solo nel modo `exec`, e in quel modo con `code` vuoto (P11).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exec: Option<ExecSpec>,
}

/// Un file del programma con il `dev` e l'`ino` del controllo del server:
/// il lanciatore lo apre `O_PATH|O_NOFOLLOW` e li confronta (P5).
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PathRef {
    pub path: String,
    pub dev: u64,
    pub ino: u64,
}

impl fmt::Debug for PathRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PathRef")
            .field("dev", &self.dev)
            .field("ino", &self.ino)
            .finish_non_exhaustive()
    }
}

/// Interprete della riga `#!` del programma, con l'eventuale argomento.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InterpreterRef {
    pub file: PathRef,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub arg: Option<String>,
}

impl fmt::Debug for InterpreterRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("InterpreterRef")
            .field("file", &self.file)
            .field("arg", &self.arg.is_some())
            .finish()
    }
}

/// Programma da lanciare nel modo `exec` (P11).
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExecSpec {
    /// `argv[0]` come scritto (P5).
    pub argv0: String,
    pub exec: PathRef,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub interpreter: Option<InterpreterRef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub script: Option<PathRef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub loader: Option<PathRef>,
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
    pub stdin: String,
    pub read_paths: Vec<PathRef>,
}

impl fmt::Debug for ExecSpec {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ExecSpec")
            .field("interpreter", &self.interpreter.is_some())
            .field("script", &self.script.is_some())
            .field("loader", &self.loader.is_some())
            .field("args", &self.args.len())
            .field("env", &self.env.len())
            .field("stdin_bytes", &self.stdin.len())
            .field("read_paths", &self.read_paths.len())
            .finish_non_exhaustive()
    }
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
            .field("exec", &self.exec)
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
    /// `stdout` o `stderr` tagliati al limite (P16).
    #[serde(default)]
    pub truncated: bool,
}

impl fmt::Debug for ExecResponse {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ExecResponse")
            .field("exit", &self.exit)
            .field("signal", &self.signal)
            .field("stdout_bytes", &self.stdout.len())
            .field("stderr_bytes", &self.stderr.len())
            .field("timed_out", &self.timed_out)
            .field("truncated", &self.truncated)
            .finish()
    }
}

/// Dal server a `muspell`.
///
/// Nelle risposte esattamente uno fra `ok` ed `err` è presente; chi legge
/// tratta gli altri casi come errore di protocollo.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "snake_case", deny_unknown_fields)]
// `init` è un solo messaggio per processo: la differenza di dimensione con le
// risposte non costa nulla, mentre `Box` cambierebbe ogni chi costruisce `Init`.
#[allow(clippy::large_enum_variant)]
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
    /// Il file del programma non è più quello controllato dal server (P5).
    ExecMissing,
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
            exec: None,
        }
    }

    fn exec_spec() -> ExecSpec {
        ExecSpec {
            argv0: "/usr/local/bin/apri-varco".to_owned(),
            exec: PathRef {
                path: "/usr/local/bin/apri-varco".to_owned(),
                dev: 2049,
                ino: 131_077,
            },
            interpreter: Some(InterpreterRef {
                file: PathRef {
                    path: "/usr/bin/dash".to_owned(),
                    dev: 2049,
                    ino: 99,
                },
                arg: Some("-e".to_owned()),
            }),
            script: None,
            loader: Some(PathRef {
                path: "/usr/lib/ld-linux-x86-64.so.2".to_owned(),
                dev: 2049,
                ino: 7,
            }),
            args: vec!["--ARGOMENTO-X".to_owned(), "042".to_owned()],
            env: vec![("TZ".to_owned(), "VALORE-AMBIENTE-X".to_owned())],
            stdin: "STDIN-SEGRETO-X".to_owned(),
            read_paths: vec![PathRef {
                path: "/etc/apri-varco.conf".to_owned(),
                dev: 2049,
                ino: 55,
            }],
        }
    }

    fn exec_init() -> Init {
        Init {
            mode: Mode::Exec,
            code: String::new(),
            exec: Some(exec_spec()),
            ..init()
        }
    }

    fn server_messages() -> Vec<ServerMsg> {
        let mut python = init();
        python.language = Language::Python;
        python.code = "def main(v):\n    return {}".to_owned();
        vec![
            ServerMsg::Init(init()),
            ServerMsg::Init(python),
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
                    truncated: false,
                }),
                err: None,
            },
            ServerMsg::ExecReply {
                id: 5,
                ok: Some(ExecResponse {
                    exit: None,
                    signal: Some(9),
                    stdout: "x".to_owned(),
                    stderr: "e".to_owned(),
                    timed_out: true,
                    truncated: true,
                }),
                err: None,
            },
            ServerMsg::Init(exec_init()),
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
            ChildMsg::Error {
                kind: ErrorKind::ExecMissing,
                message: "file cambiato".to_owned(),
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
    fn language_wire_names() {
        assert_eq!(
            serde_json::to_value(Language::Javascript).unwrap(),
            "javascript"
        );
        assert_eq!(serde_json::to_value(Language::Python).unwrap(), "python");
        assert_eq!(
            serde_json::from_str::<Language>("\"python\"").unwrap(),
            Language::Python
        );
        assert!(serde_json::from_str::<Language>("\"bash\"").is_err());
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
                "init",
                "http_reply",
                "http_reply",
                "exec_reply",
                "exec_reply",
                "init",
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
                "error", "checked"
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

    #[test]
    fn exec_spec_debug_hides_args_stdin_env() {
        let text = format!("{:?}", ServerMsg::Init(exec_init()));
        for secret in [
            "--ARGOMENTO-X",
            "042",
            "VALORE-AMBIENTE-X",
            "STDIN-SEGRETO-X",
            "apri-varco",
        ] {
            assert!(!text.contains(secret), "{secret} in {text}");
        }
        let spec = format!("{:?}", exec_spec());
        for secret in ["--ARGOMENTO-X", "VALORE-AMBIENTE-X", "STDIN-SEGRETO-X"] {
            assert!(!spec.contains(secret), "{secret} in {spec}");
        }
        assert!(spec.contains("args"), "{spec}");
        let reply = format!("{:?}", server_messages()[4]);
        assert!(reply.contains("truncated"), "{reply}");
    }

    #[test]
    fn execresponse_truncated_defaults_false() {
        let old = r#"{"exit":0,"signal":null,"stdout":"","stderr":"","timed_out":false}"#;
        let parsed: ExecResponse = serde_json::from_str(old).unwrap();
        assert!(!parsed.truncated);
        let json = serde_json::to_value(&parsed).unwrap();
        assert_eq!(json["truncated"], false);
        // `exec` assente in `init` si legge `None` e non si scrive.
        let init_json = serde_json::to_value(ServerMsg::Init(init())).unwrap();
        assert!(init_json.get("exec").is_none());
        let back: ServerMsg = serde_json::from_value(init_json).unwrap();
        assert_eq!(back, ServerMsg::Init(init()));
        // Campi sconosciuti in `ExecSpec` e `PathRef` rifiutati.
        let mut value = serde_json::to_value(ServerMsg::Init(exec_init())).unwrap();
        value["exec"]["intruso"] = serde_json::Value::from(1);
        assert!(serde_json::from_value::<ServerMsg>(value).is_err());
        let mut value = serde_json::to_value(ServerMsg::Init(exec_init())).unwrap();
        value["exec"]["exec"]["intruso"] = serde_json::Value::from(1);
        assert!(serde_json::from_value::<ServerMsg>(value).is_err());
        assert_eq!(
            serde_json::to_value(ErrorKind::ExecMissing).unwrap(),
            "exec_missing"
        );
    }
}
