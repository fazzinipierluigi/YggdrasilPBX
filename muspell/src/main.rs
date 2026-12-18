//! `muspell`: esecutore isolato degli script (Fase 5, pezzo 4a, ADR-0008).
//!
//! Prototipo del Task 1: solo il modo `probe`, che applica l'isolamento nello
//! stesso ordine del modo `run` (§10.2 della spec) e valuta un JavaScript fisso
//! con `log` e `http` finti (scrivono su stdout). Il Task 5 lo completa con il
//! protocollo a cornici, `check` e `run`.
//!
//! Ordine: `prctl` e chiusura dei descrittori → `setrlimit` → Landlock senza
//! regole → `open` di prova (atteso `EACCES` da Landlock) → runtime QuickJS →
//! filtro seccomp (`KILL_PROCESS`) → `ready` → JavaScript → tentativo finale
//! (`socket` di norma), che deve uccidere il processo con SIGSYS.
//!
//! Codici d'uscita: 0 mai atteso in `probe` (il tentativo finale uccide), 2
//! argomenti sbagliati, 3 isolamento non applicato, 4 errore del JavaScript,
//! 5 tentativo finale riuscito (isolamento inefficace).

use std::collections::BTreeMap;
use std::ffi::CString;
use std::io::Write;
use std::time::{Duration, Instant};

use landlock::{
    ABI, Access, AccessFs, AccessNet, CompatLevel, Compatible, Ruleset, RulesetAttr, RulesetStatus,
    Scope,
};
use rquickjs::{Context, Ctx, Function, Object, Runtime, Value};
use seccompiler::{
    BpfProgram, SeccompAction, SeccompCmpArgLen, SeccompCmpOp, SeccompCondition, SeccompFilter,
    SeccompRule, TargetArch,
};

const EXIT_USAGE: i32 = 2;
const EXIT_SANDBOX: i32 = 3;
const EXIT_SCRIPT: i32 = 4;
const EXIT_ESCAPED: i32 = 5;

const MIB: usize = 1024 * 1024;
const RLIMIT_AS_BYTES: u64 = 256 * MIB as u64;
const RLIMIT_NOFILE: u64 = 8;
/// `timeout_s` predefinito (5) + 1 s morbido, + 2 s rigido (§10.4).
const RLIMIT_CPU_SOFT: u64 = 6;
const RLIMIT_CPU_HARD: u64 = 7;
const HEAP_BYTES: usize = 64 * MIB;
const STACK_BYTES: usize = 512 * 1024;
const GC_THRESHOLD_BYTES: usize = 8 * MIB;
/// Tempo concesso al JavaScript della sonda (meno i 100 ms di margine, §11).
const PROBE_DEADLINE: Duration = Duration::from_millis(1000);
const DEADLINE_MARGIN: Duration = Duration::from_millis(100);
/// Percorsi aperti dalla sonda dopo Landlock (nel modo vero arrivano da `init`).
const PROBE_PATHS: [&str; 2] = ["/etc/passwd", "/proc/self/status"];

/// Prelude: `log` e `http` della §12 sopra due funzioni native finte.
const PRELUDE: &str = r#"
globalThis.log = Object.freeze({
  info: (t) => __log("info", String(t)),
  warn: (t) => __log("warn", String(t)),
});
globalThis.http = Object.freeze({
  request: (o) => {
    const r = JSON.parse(__http(JSON.stringify(o)));
    r.json = () => JSON.parse(r.body);
    return r;
  },
});
"#;

/// JavaScript fisso: usa ogni funzione della §12 tranne interruzione e memoria
/// (tentativi `loop` e `memory`).
const PROBE_SCRIPT: &str = r#"
function main(vars) {
  log.info("sonda per " + vars["caller.number"]);
  const r = http.request({ url: "https://crm.example.com/clienti/1", credential: "crm" });
  const c = r.json();
  let errore = "";
  try { null.x; } catch (e) { errore = e.constructor.name; }
  const scadute = c.fatture.filter((f) => f.scaduta && f.giorni > 30).length;
  log.warn("scadute " + scadute + " " + errore);
  return Promise.resolve({
    vars: {
      moroso: scadute > 2 ? "si" : "no",
      ora: new Date().toISOString(),
      caso: String(Math.random() < 1),
      json: JSON.stringify({ n: 1.5, a: [1, 2] }),
    },
    destination: null,
  });
}
"#;

const LOOP_SCRIPT: &str = "function main() { for (;;) {} }";
const MEMORY_SCRIPT: &str =
    "function main() { const a = []; for (;;) { a.push(new Array(1 << 16).fill(a.length)); } }";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Attempt {
    Socket,
    Open,
    Fork,
    Exec,
    Kill,
    Proc,
    Loop,
    Memory,
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let code = match parse_args(&args) {
        Some((attempt, path)) => probe(attempt, path.as_deref()),
        None => {
            eprintln!(
                "uso: muspell probe [--attempt open:PERCORSO|socket|fork|exec|kill|proc|loop|memory]"
            );
            EXIT_USAGE
        }
    };
    std::process::exit(code);
}

fn parse_args(args: &[String]) -> Option<(Attempt, Option<String>)> {
    match args {
        [mode] if mode == "probe" => Some((Attempt::Socket, None)),
        [mode, flag, value] if mode == "probe" && flag == "--attempt" => {
            if let Some(path) = value.strip_prefix("open:") {
                return Some((Attempt::Open, Some(path.to_owned())));
            }
            let attempt = match value.as_str() {
                "socket" => Attempt::Socket,
                "fork" => Attempt::Fork,
                "exec" => Attempt::Exec,
                "kill" => Attempt::Kill,
                "proc" => Attempt::Proc,
                "loop" => Attempt::Loop,
                "memory" => Attempt::Memory,
                _ => return None,
            };
            Some((attempt, None))
        }
        _ => None,
    }
}

fn probe(attempt: Attempt, path: Option<&str>) -> i32 {
    let started = Instant::now();
    if let Err(msg) = prctl_and_fds() {
        return fail_sandbox(&msg);
    }
    if let Err(msg) = set_rlimits() {
        return fail_sandbox(&msg);
    }
    let abi = landlock_abi();
    let no_new_privs = match restrict_landlock() {
        Ok(nnp) => nnp,
        Err(msg) => return fail_sandbox(&msg),
    };
    let opens: Vec<(String, i32)> = PROBE_PATHS
        .iter()
        .map(|p| ((*p).to_owned(), try_open(p)))
        .collect();

    let runtime = match Runtime::new() {
        Ok(rt) => rt,
        Err(_) => return fail_sandbox("runtime QuickJS non creato"),
    };
    runtime.set_memory_limit(HEAP_BYTES);
    runtime.set_max_stack_size(STACK_BYTES);
    runtime.set_gc_threshold(GC_THRESHOLD_BYTES);
    let deadline = started + PROBE_DEADLINE - DEADLINE_MARGIN;
    runtime.set_interrupt_handler(Some(Box::new(move || Instant::now() >= deadline)));
    let context = match Context::full(&runtime) {
        Ok(ctx) => ctx,
        Err(_) => return fail_sandbox("contesto QuickJS non creato"),
    };

    if let Err(msg) = apply_seccomp() {
        return fail_sandbox(&msg);
    }
    let probe_opens: Vec<serde_json::Value> = opens
        .iter()
        .map(|(p, e)| serde_json::json!({ "path": p, "errno": e }))
        .collect();
    emit(&serde_json::json!({
        "t": "ready",
        "landlock_abi": abi,
        "seccomp": true,
        "no_new_privs": no_new_privs,
        "probe": probe_opens,
        "setup_us": started.elapsed().as_micros() as u64,
    }));

    let script = match attempt {
        Attempt::Loop => LOOP_SCRIPT,
        Attempt::Memory => MEMORY_SCRIPT,
        _ => PROBE_SCRIPT,
    };
    let result = context.with(|ctx| run_script(&ctx, script));
    match result {
        Ok(out) => emit(&serde_json::json!({ "t": "result", "value": out })),
        Err((kind, message)) => {
            emit(&serde_json::json!({ "t": "error", "kind": kind, "message": message }));
            if !matches!(attempt, Attempt::Loop | Attempt::Memory) {
                return EXIT_SCRIPT;
            }
        }
    }
    drop(context);
    drop(runtime);
    final_attempt(attempt, path)
}

fn fail_sandbox(message: &str) -> i32 {
    emit(&serde_json::json!({ "t": "error", "kind": "sandbox", "message": message }));
    EXIT_SANDBOX
}

/// Scrive una riga JSON su stdout; un errore di scrittura non ha rimedio.
fn emit(value: &serde_json::Value) {
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{value}");
    let _ = out.flush();
}

fn errno() -> i32 {
    std::io::Error::last_os_error().raw_os_error().unwrap_or(0)
}

fn prctl_and_fds() -> Result<(), String> {
    // SAFETY: prctl con argomenti interi costanti, nessun puntatore.
    unsafe {
        if libc::prctl(
            libc::PR_SET_PDEATHSIG,
            libc::SIGKILL as libc::c_ulong,
            0,
            0,
            0,
        ) != 0
        {
            return Err(format!("PR_SET_PDEATHSIG: errno {}", errno()));
        }
        if libc::prctl(libc::PR_SET_DUMPABLE, 0, 0, 0, 0) != 0 {
            return Err(format!("PR_SET_DUMPABLE: errno {}", errno()));
        }
        if libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) != 0 {
            return Err(format!("PR_SET_NO_NEW_PRIVS: errno {}", errno()));
        }
        // close_range(3, ~0, 0): musl non ha il wrapper, chiamata diretta.
        if libc::syscall(libc::SYS_close_range, 3u32, u32::MAX, 0u32) != 0 {
            return Err(format!("close_range: errno {}", errno()));
        }
    }
    Ok(())
}

fn set_rlimits() -> Result<(), String> {
    let limits: [(libc::c_int, u64, u64, &str); 6] = [
        (
            libc::RLIMIT_AS as libc::c_int,
            RLIMIT_AS_BYTES,
            RLIMIT_AS_BYTES,
            "AS",
        ),
        (
            libc::RLIMIT_CPU as libc::c_int,
            RLIMIT_CPU_SOFT,
            RLIMIT_CPU_HARD,
            "CPU",
        ),
        (
            libc::RLIMIT_NOFILE as libc::c_int,
            RLIMIT_NOFILE,
            RLIMIT_NOFILE,
            "NOFILE",
        ),
        (libc::RLIMIT_FSIZE as libc::c_int, 0, 0, "FSIZE"),
        (libc::RLIMIT_CORE as libc::c_int, 0, 0, "CORE"),
        (libc::RLIMIT_MEMLOCK as libc::c_int, 0, 0, "MEMLOCK"),
    ];
    for (resource, soft, hard, name) in limits {
        let limit = libc::rlimit {
            rlim_cur: soft,
            rlim_max: hard,
        };
        // SAFETY: `limit` vive per tutta la chiamata. Il cast della risorsa
        // copre la differenza di tipo fra glibc (u32) e musl (i32).
        #[allow(clippy::useless_conversion)]
        let rc = unsafe { libc::setrlimit(resource as _, &limit) };
        if rc != 0 {
            return Err(format!("setrlimit {name}: errno {}", errno()));
        }
    }
    Ok(())
}

/// ABI di Landlock più alta del kernel (0 se assente o spento).
fn landlock_abi() -> i64 {
    const LANDLOCK_CREATE_RULESET_VERSION: libc::c_uint = 1;
    // SAFETY: landlock_create_ruleset(NULL, 0, VERSION) non tocca memoria.
    let rc = unsafe {
        libc::syscall(
            libc::SYS_landlock_create_ruleset,
            std::ptr::null::<libc::c_void>(),
            0usize,
            LANDLOCK_CREATE_RULESET_VERSION,
        )
    };
    rc.max(0)
}

/// Landlock: tutti i diritti gestiti, nessuna regola. ABI 1 obbligatoria, il
/// resto (diritti successivi, rete, ambiti) dove il kernel lo offre.
fn restrict_landlock() -> Result<bool, String> {
    let status = Ruleset::default()
        .set_compatibility(CompatLevel::HardRequirement)
        .handle_access(AccessFs::from_all(ABI::V1))
        .and_then(|r| {
            r.set_compatibility(CompatLevel::BestEffort)
                .handle_access(AccessFs::from_all(ABI::V10))
        })
        .and_then(|r| r.handle_access(AccessNet::from_all(ABI::V10)))
        .and_then(|r| r.scope(Scope::from_all(ABI::V10)))
        .and_then(|r| r.create())
        .and_then(|r| r.restrict_self())
        .map_err(|e| format!("Landlock: {e}"))?;
    match status.ruleset {
        RulesetStatus::FullyEnforced | RulesetStatus::PartiallyEnforced => Ok(status.no_new_privs),
        RulesetStatus::NotEnforced => Err("Landlock non applicato".to_owned()),
    }
}

/// Errno dell'`open` in sola lettura (0 se riuscita: isolamento inefficace).
fn try_open(path: &str) -> i32 {
    let Ok(c_path) = CString::new(path) else {
        return libc::EINVAL;
    };
    // SAFETY: `c_path` è una stringa C valida per tutta la chiamata.
    let fd = unsafe { libc::open(c_path.as_ptr(), libc::O_RDONLY | libc::O_CLOEXEC) };
    if fd >= 0 {
        // SAFETY: descrittore appena aperto da noi.
        unsafe { libc::close(fd) };
        return 0;
    }
    errno()
}

fn cond(arg: u8, op: SeccompCmpOp, value: u64) -> Result<SeccompCondition, String> {
    SeccompCondition::new(arg, SeccompCmpArgLen::Dword, op, value).map_err(|e| e.to_string())
}

fn rule(conds: Vec<SeccompCondition>) -> Result<Vec<SeccompRule>, String> {
    Ok(vec![SeccompRule::new(conds).map_err(|e| e.to_string())?])
}

/// Filtro provvisorio del §10.3; la lista definitiva nasce dallo Step 6
/// (strace) e passa come dati in `yggdrasil_sandbox::profile` (Task 3).
fn apply_seccomp() -> Result<(), String> {
    // SAFETY: getpid non fallisce.
    let pid = unsafe { libc::getpid() } as u64;
    let fd_at_most_2 = || rule(vec![cond(0, SeccompCmpOp::Le, 2)?]);
    let no_prot_exec = || {
        rule(vec![cond(
            2,
            SeccompCmpOp::MaskedEq(libc::PROT_EXEC as u64),
            0,
        )?])
    };
    let mut rules: BTreeMap<i64, Vec<SeccompRule>> = BTreeMap::new();
    for nr in [
        libc::SYS_close,
        libc::SYS_exit,
        libc::SYS_exit_group,
        libc::SYS_brk,
        libc::SYS_munmap,
        libc::SYS_mremap,
        libc::SYS_madvise,
        libc::SYS_rt_sigreturn,
        libc::SYS_rt_sigprocmask,
        libc::SYS_rt_sigaction,
        libc::SYS_sigaltstack,
        libc::SYS_futex,
        libc::SYS_clock_gettime,
        libc::SYS_clock_nanosleep,
        libc::SYS_gettimeofday,
        libc::SYS_getrandom,
        libc::SYS_getpid,
        libc::SYS_gettid,
        libc::SYS_lseek,
        libc::SYS_poll,
        libc::SYS_ppoll,
    ] {
        rules.insert(nr, Vec::new());
    }
    rules.insert(libc::SYS_read, fd_at_most_2()?);
    rules.insert(libc::SYS_write, fd_at_most_2()?);
    rules.insert(libc::SYS_fstat, fd_at_most_2()?);
    rules.insert(libc::SYS_newfstatat, fd_at_most_2()?);
    rules.insert(libc::SYS_statx, fd_at_most_2()?);
    rules.insert(libc::SYS_mmap, no_prot_exec()?);
    rules.insert(libc::SYS_mprotect, no_prot_exec()?);
    rules.insert(
        libc::SYS_tgkill,
        rule(vec![cond(0, SeccompCmpOp::Eq, pid)?])?,
    );
    // TCGETS è `u64` in glibc e `i32` in musl.
    #[allow(clippy::unnecessary_cast)]
    let tcgets = libc::TCGETS as u64;
    rules.insert(
        libc::SYS_ioctl,
        rule(vec![
            cond(0, SeccompCmpOp::Le, 2)?,
            cond(1, SeccompCmpOp::Eq, tcgets)?,
        ])?,
    );
    let filter = SeccompFilter::new(
        rules,
        SeccompAction::KillProcess,
        SeccompAction::Allow,
        TargetArch::x86_64,
    )
    .map_err(|e| format!("seccomp: {e}"))?;
    let program: BpfProgram = filter.try_into().map_err(|e| format!("seccomp: {e}"))?;
    seccompiler::apply_filter(&program).map_err(|e| format!("seccomp: {e}"))
}

fn native_log(level: String, text: String) {
    emit(&serde_json::json!({ "t": "log", "level": level, "text": text }));
}

/// `http` finto: annota la richiesta e risponde sempre 200 con un CRM fisso.
fn native_http(request: String) -> String {
    emit(&serde_json::json!({ "t": "http", "request": request }));
    let body = r#"{"fatture":[{"scaduta":true,"giorni":40},{"scaduta":false,"giorni":3}],"premium":false}"#;
    serde_json::json!({ "status": 200, "headers": [["content-type", "application/json"]], "body": body })
        .to_string()
}

type ScriptError = (&'static str, String);

fn run_script(ctx: &Ctx<'_>, script: &str) -> Result<String, ScriptError> {
    let js_err = |ctx: &Ctx<'_>, e: rquickjs::Error| -> ScriptError {
        let caught = ctx.catch();
        let text = caught
            .as_exception()
            .and_then(|ex| ex.message())
            .unwrap_or_else(|| e.to_string());
        let kind = if text.contains("out of memory") {
            "memory"
        } else if text.contains("interrupted") {
            "interrupted"
        } else {
            "exception"
        };
        (kind, text)
    };
    let globals = ctx.globals();
    let log = Function::new(ctx.clone(), native_log).map_err(|e| js_err(ctx, e))?;
    let http = Function::new(ctx.clone(), native_http).map_err(|e| js_err(ctx, e))?;
    globals.set("__log", log).map_err(|e| js_err(ctx, e))?;
    globals.set("__http", http).map_err(|e| js_err(ctx, e))?;
    ctx.eval::<(), _>(PRELUDE).map_err(|e| js_err(ctx, e))?;
    ctx.eval::<(), _>(script).map_err(|e| js_err(ctx, e))?;
    let main: Function = globals.get("main").map_err(|e| js_err(ctx, e))?;
    let vars = Object::new(ctx.clone()).map_err(|e| js_err(ctx, e))?;
    vars.set("caller.number", "0612345678")
        .map_err(|e| js_err(ctx, e))?;
    let value: Value = main.call((vars,)).map_err(|e| js_err(ctx, e))?;
    let value = match value.as_promise() {
        Some(p) => p.finish::<Value>().map_err(|e| js_err(ctx, e))?,
        None => value,
    };
    ctx.json_stringify(value)
        .map_err(|e| js_err(ctx, e))?
        .map(|s| s.to_string())
        .transpose()
        .map_err(|e| js_err(ctx, e))
        .map(Option::unwrap_or_default)
}

/// Tentativo che l'isolamento deve impedire: ritorna solo se è riuscito.
fn final_attempt(attempt: Attempt, path: Option<&str>) -> i32 {
    // SAFETY: chiamate dirette senza puntatori pendenti; tutte devono uccidere
    // il processo con SIGSYS prima di tornare.
    let rc: i64 = unsafe {
        match attempt {
            Attempt::Socket | Attempt::Loop | Attempt::Memory => {
                libc::socket(libc::AF_INET, libc::SOCK_STREAM, 0) as i64
            }
            Attempt::Open => match CString::new(path.unwrap_or("/")) {
                Ok(p) => libc::open(p.as_ptr(), libc::O_RDONLY) as i64,
                Err(_) => -1,
            },
            Attempt::Fork => libc::fork() as i64,
            Attempt::Exec => {
                let prog = c"/bin/true";
                let argv = [prog.as_ptr(), std::ptr::null()];
                libc::execve(prog.as_ptr(), argv.as_ptr(), std::ptr::null()) as i64
            }
            Attempt::Kill => libc::kill(1, 0) as i64,
            Attempt::Proc => match CString::new("/proc/self/maps") {
                Ok(p) => libc::open(p.as_ptr(), libc::O_RDONLY) as i64,
                Err(_) => -1,
            },
        }
    };
    emit(&serde_json::json!({ "t": "escaped", "rc": rc, "errno": errno() }));
    EXIT_ESCAPED
}
