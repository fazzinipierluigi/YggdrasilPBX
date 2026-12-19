//! `muspell`: esecutore isolato degli script (Fase 5, pezzo 4a, ADR-0008).
//!
//! Modi (unico argomento; `--attempt` solo come secondo argomento di
//! `probe`, Ruling P7):
//!
//! - `muspell run`: esegue lo script di `init` e chiama `main(vars)` (§12);
//! - `muspell check`: compila lo script senza eseguirlo (§13.4);
//! - `muspell probe [--attempt <open:PERCORSO|proc|socket|fork|exec|kill|mprotect|ptrace>]`:
//!   sonda dell'isolamento (§10.5, §28.1);
//! - `muspell exec`: lanciatore isolato di un programma approvato (pezzo 4b,
//!   §16.5, P5, P11): ordine e regole in [`launch`].
//!
//! Ordine dell'isolamento (§10.2), uguale per `run`, `check` e `probe`: `prctl` e chiusura
//! dei descrittori → lettura di `init` → (Python: tetto dell'allocatore) →
//! `setrlimit` → Landlock `restrict_self` → runtime QuickJS o interprete
//! Python con i moduli ammessi e la chiusura degli import ([`py`]) → filtro
//! seccomp → `ready` → solo dopo compilazione o esecuzione del codice. Landlock, seccomp, `rlimit` e `prctl`
//! vengono da `yggdrasil_sandbox::apply`: un solo profilo per tutto il
//! progetto. Se uno dei passi fallisce lo script non gira (§31.1): nessuna
//! opzione lo forza.
//!
//! Il processo non apre mai un file né un socket: parla con il server solo con
//! le cornici su stdin e stdout (§9.2); stderr porta al più i messaggi di
//! panico. Nel modo `exec`, dopo `ready`, stdout e stderr sono quelli del
//! programma lanciato.
//!
//! Codici d'uscita: 0 dopo il messaggio finale (`result`, `error`,
//! `checked`), 2 argomenti sbagliati, 3 isolamento non applicato (dopo un
//! `error` di tipo `sandbox`), 4 errore del protocollo con il server, 5
//! tentativo della sonda riuscito (isolamento inefficace). La sonda di norma
//! non esce: la uccide il filtro con SIGSYS. Nel modo `exec`: 3 anche dopo un
//! `error` di tipo `exec_missing`, 127 se `execveat` fallisce dopo `ready`
//! ([`launch::EXIT_EXEC_FAILED`]); se riesce, l'uscita è quella del programma.

mod alloc;
mod api;
mod io;
mod js;
mod launch;
mod lib_api;
mod probe;
mod py;
mod py_api;

use std::ffi::OsString;
use std::time::Instant;

use yggdrasil_sandbox::apply;
use yggdrasil_sandbox::proto::{
    ChildMsg, ErrorKind, Init, Language, Mode, PROTOCOL_VERSION, ProbeOpen, ServerMsg,
};

/// Allocatore del processo: senza tetto finché il modo Python non lo fissa
/// (§11.5, [`alloc::set_cap`]).
#[global_allocator]
static ALLOC: alloc::CappedAlloc = alloc::CappedAlloc::new();

pub const EXIT_OK: i32 = 0;
pub const EXIT_USAGE: i32 = 2;
pub const EXIT_SANDBOX: i32 = 3;
pub const EXIT_PROTOCOL: i32 = 4;
pub const EXIT_ESCAPED: i32 = 5;

const USAGE: &str = "uso: muspell run | muspell check | muspell exec | muspell probe [--attempt open:PERCORSO|proc|socket|fork|exec|kill|mprotect|ptrace]";

/// Modo chiesto sulla riga di comando.
enum Cli {
    Run,
    Check,
    Probe(Option<probe::Attempt>),
    /// Lanciatore dei programmi del pezzo 4b.
    Exec,
}

fn main() {
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    let code = match parse_args(&args) {
        Some(Cli::Exec) => launch::run(),
        Some(Cli::Run) => isolated(Mode::Run, None),
        Some(Cli::Check) => isolated(Mode::Check, None),
        Some(Cli::Probe(attempt)) => isolated(Mode::Probe, attempt),
        None => {
            eprintln!("{USAGE}");
            EXIT_USAGE
        }
    };
    std::process::exit(code);
}

/// Solo il modo; per `probe` al più `--attempt <valore>` subito dopo.
fn parse_args(args: &[OsString]) -> Option<Cli> {
    let (mode, rest) = args.split_first()?;
    match (mode.to_str()?, rest) {
        ("run", []) => Some(Cli::Run),
        ("check", []) => Some(Cli::Check),
        ("exec", []) => Some(Cli::Exec),
        ("probe", []) => Some(Cli::Probe(None)),
        ("probe", [flag, value]) if flag == "--attempt" => {
            probe::Attempt::parse(value.to_str()?).map(|a| Cli::Probe(Some(a)))
        }
        _ => None,
    }
}

/// Isolamento comune a `run`, `check` e `probe`, poi il lavoro del modo.
fn isolated(mode: Mode, attempt: Option<probe::Attempt>) -> i32 {
    if let Err(e) = apply::prepare_process() {
        return fail_sandbox(&e.to_string());
    }
    let init = match read_init(mode) {
        Ok(init) => init,
        Err(code) => return code,
    };
    let python = init.language == Language::Python && mode != Mode::Probe;
    if python {
        // Tetto dell'allocatore (§11.5): `heap_mb` MiB oltre i byte già vivi
        // (buffer di `init`, stato del processo), così lo script ha davvero
        // `heap_mb` MiB, interprete compreso. JavaScript non lo tocca.
        let heap = (init.limits.heap_mb as usize).saturating_mul(1024 * 1024);
        alloc::set_cap(alloc::live().saturating_add(heap));
    }
    let started = Instant::now();
    if let Err(e) = apply::set_run_rlimits(timeout_s(init.deadline_ms)) {
        return fail_sandbox(&e.to_string());
    }
    let abi = match apply::landlock_deny_all() {
        Ok(abi) => abi,
        Err(e) => return fail_sandbox(&e.to_string()),
    };
    match mode {
        Mode::Probe => probe::run(&init, abi, attempt),
        _ if python => py::run(init, abi, started),
        _ => js::run(init, abi, started),
    }
}

/// Primo messaggio del server: `init` della versione e del modo attesi; `exec`
/// presente solo nel modo `exec`, e in quel modo con `code` vuoto (P11).
fn read_init(mode: Mode) -> Result<Init, i32> {
    match io::recv() {
        Ok(ServerMsg::Init(init))
            if init.v == PROTOCOL_VERSION
                && init.mode == mode
                && init.exec.is_some() == (mode == Mode::Exec)
                && (mode != Mode::Exec || init.code.is_empty()) =>
        {
            Ok(init)
        }
        Ok(_) => {
            let _ = io::send(&error(ErrorKind::Sandbox, "messaggio iniziale non valido"));
            Err(EXIT_PROTOCOL)
        }
        Err(_) => Err(EXIT_PROTOCOL),
    }
}

/// Secondi del passo per `RLIMIT_CPU`: il tempo rimasto arrotondato in su.
fn timeout_s(deadline_ms: u64) -> u32 {
    u32::try_from(deadline_ms.div_ceil(1000))
        .unwrap_or(u32::MAX)
        .max(1)
}

/// Filtro seccomp e `ready`: da qui ogni chiamata fuori lista uccide.
pub fn lock_down_and_ready(abi: u8, probe: Option<Vec<ProbeOpen>>) -> Result<(), i32> {
    // `prctl` non è nella lista del filtro: lo stato si legge prima.
    let no_new_privs = apply::no_new_privs();
    // SAFETY: getpid non fallisce e non tocca memoria.
    let pid = unsafe { libc::getpid() };
    if let Err(e) = apply::seccomp_run(pid) {
        return Err(fail_sandbox(&e.to_string()));
    }
    io::send(&ChildMsg::Ready {
        landlock_abi: abi,
        seccomp: true,
        no_new_privs,
        probe,
    })
    .map_err(|_| EXIT_PROTOCOL)
}

/// `error` di tipo `sandbox` (il server lo scrive solo a `debug`) e uscita 3.
pub fn fail_sandbox(message: &str) -> i32 {
    let _ = io::send(&error(ErrorKind::Sandbox, message));
    EXIT_SANDBOX
}

pub fn error(kind: ErrorKind, message: &str) -> ChildMsg {
    ChildMsg::Error {
        kind,
        message: message.to_owned(),
        line: None,
        column: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<OsString> {
        list.iter().map(OsString::from).collect()
    }

    #[test]
    fn only_the_mode_is_accepted() {
        assert!(matches!(parse_args(&args(&["run"])), Some(Cli::Run)));
        assert!(matches!(parse_args(&args(&["check"])), Some(Cli::Check)));
        assert!(matches!(parse_args(&args(&["exec"])), Some(Cli::Exec)));
        assert!(matches!(
            parse_args(&args(&["probe"])),
            Some(Cli::Probe(None))
        ));
        assert!(matches!(
            parse_args(&args(&["probe", "--attempt", "open:/etc/passwd"])),
            Some(Cli::Probe(Some(probe::Attempt::Open(_))))
        ));
        for bad in [
            &[][..],
            &["run", "x"],
            &["exec", "x"],
            &["probe", "--attempt"],
            &["probe", "--attempt", "loop"],
            &["probe", "--attempt", "open:"],
            &["check", "--attempt", "socket"],
        ] {
            assert!(parse_args(&args(bad)).is_none(), "{bad:?}");
        }
    }

    #[test]
    fn cpu_seconds_round_up() {
        assert_eq!(timeout_s(0), 1);
        assert_eq!(timeout_s(4900), 5);
        assert_eq!(timeout_s(5000), 5);
        assert_eq!(timeout_s(5001), 6);
    }
}
