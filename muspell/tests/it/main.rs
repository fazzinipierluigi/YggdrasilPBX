//! Unico binario dei test d'integrazione di `muspell`: ogni file è un
//! modulo. I test usano il binario vero (`CARGO_BIN_EXE_muspell`) e
//! falliscono, non si saltano, su un kernel senza Landlock o seccomp.
//!
//! Qui sotto l'imbracatura comune: il test fa da server (cornici su stdin e
//! stdout del figlio, sempre in pipe: con `RLIMIT_FSIZE` 0 uno stdout su file
//! regolare ucciderebbe il figlio con SIGXFSZ).

mod db;
mod escape;
mod exec;
mod js;
mod python;

use std::collections::BTreeMap;
use std::io::Write;
use std::os::unix::process::ExitStatusExt;
use std::process::{ChildStdin, ChildStdout, Command, Stdio};
use std::time::{Duration, Instant};

use yggdrasil_sandbox::frame;
use yggdrasil_sandbox::proto::{
    ChildLimits, ChildMsg, Init, Language, Mode, PROTOCOL_VERSION, ServerMsg,
};

/// Esito del processo.
#[derive(Debug)]
pub struct Exit {
    pub code: Option<i32>,
    pub signal: Option<i32>,
    pub stderr: String,
}

/// `muspell` avviato come lo avvia il server (§9.1).
pub struct Child {
    process: std::process::Child,
    stdin: Option<ChildStdin>,
    stdout: ChildStdout,
}

pub fn spawn(args: &[&str]) -> Child {
    let mut process = Command::new(env!("CARGO_BIN_EXE_muspell"))
        .args(args)
        .env_clear()
        .env("LANG", "C.UTF-8")
        .current_dir("/")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("avvio di muspell");
    let stdin = process.stdin.take();
    let stdout = process.stdout.take().expect("stdout in pipe");
    Child {
        process,
        stdin,
        stdout,
    }
}

impl Child {
    pub fn send(&mut self, msg: &ServerMsg) {
        let bytes = frame::encode(msg).expect("cornice");
        let stdin = self.stdin.as_mut().expect("stdin aperto");
        stdin.write_all(&bytes).expect("scrittura");
        stdin.flush().expect("flush");
    }

    /// Prossimo messaggio, `None` a fine flusso.
    pub fn recv(&mut self) -> Option<ChildMsg> {
        let json = frame::read_sync(&mut self.stdout).ok()?;
        Some(frame::decode(&json).expect("messaggio del figlio conforme"))
    }

    /// Byte grezzi di stdout fino alla chiusura (modo `exec` dopo `ready`).
    pub fn read_raw(&mut self) -> Vec<u8> {
        let mut out = Vec::new();
        std::io::Read::read_to_end(&mut self.stdout, &mut out).expect("lettura di stdout");
        out
    }

    /// Tutti i messaggi fino alla fine del flusso.
    pub fn recv_all(&mut self) -> Vec<ChildMsg> {
        std::iter::from_fn(|| self.recv()).collect()
    }

    /// Chiude stdin e attende l'uscita (al più 10 s, poi uccide).
    pub fn finish(mut self) -> Exit {
        drop(self.stdin.take());
        let limit = Instant::now() + Duration::from_secs(10);
        let status = loop {
            if let Some(status) = self.process.try_wait().expect("try_wait") {
                break status;
            }
            if Instant::now() > limit {
                let _ = self.process.kill();
                panic!("muspell non è uscito entro 10 s");
            }
            std::thread::sleep(Duration::from_millis(5));
        };
        let mut stderr = String::new();
        if let Some(mut err) = self.process.stderr.take() {
            let _ = std::io::Read::read_to_string(&mut err, &mut stderr);
        }
        Exit {
            code: status.code(),
            signal: status.signal(),
            stderr,
        }
    }
}

/// `init` del modo dato con valori di prova.
pub fn init(mode: Mode, code: &str) -> Init {
    Init {
        v: PROTOCOL_VERSION,
        mode,
        language: Language::Javascript,
        code: code.to_owned(),
        vars: BTreeMap::from([("caller.number".to_owned(), "0612345678".to_owned())]),
        deadline_ms: 4900,
        limits: ChildLimits {
            heap_mb: 64,
            stack_kb: 512,
            max_http: 10,
            max_exec: 4,
            max_log_lines: 50,
            max_db: 20,
        },
        outputs: Vec::new(),
        destinations: Vec::new(),
        http_grants: Vec::new(),
        exec_grants: Vec::new(),
        db_grants: Vec::new(),
        exec: None,
    }
}

/// Avvia il modo di `init`, manda `init` e raccoglie tutto fino all'uscita.
pub fn run_init(init: Init) -> (Vec<ChildMsg>, Exit) {
    let mut child = spawn(&[init.mode.as_arg()]);
    child.send(&ServerMsg::Init(init));
    let msgs = child.recv_all();
    (msgs, child.finish())
}

/// `ready` corretto (ABI ≥ 1, seccomp, `no_new_privs`).
pub fn assert_ready(msg: Option<&ChildMsg>) {
    match msg {
        Some(ChildMsg::Ready {
            landlock_abi,
            seccomp,
            no_new_privs,
            ..
        }) => {
            assert!(*landlock_abi >= 1, "ABI {landlock_abi}");
            assert!(*seccomp && *no_new_privs);
        }
        other => panic!(
            "atteso ready, arrivato {}",
            show(other.map(std::slice::from_ref).unwrap_or_default())
        ),
    }
}

/// Testo completo dei messaggi (il `Debug` del protocollo nasconde i dati).
pub fn show(msgs: &[ChildMsg]) -> String {
    serde_json::to_string(msgs).unwrap_or_default()
}
