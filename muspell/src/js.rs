//! Runtime JavaScript (§11) e modi `run` e `check`.
//!
//! - Memoria, pila e soglia del GC dai limiti di `init` (64 MiB, 512 KiB) e
//!   [`GC_THRESHOLD`]; superata la memoria QuickJS lancia «out of memory» →
//!   `error` `memory`.
//! - Interruzione a `deadline_ms − 100 ms` dalla lettura di `init` →
//!   `interrupted` (non catturabile dallo script).
//! - Codice valutato come **script** (non modulo) con il nome di file
//!   `script`: `import`/`export` sono errori di sintassi; prima si compila
//!   (`JS_EVAL_FLAG_COMPILE_ONLY`: gli errori qui sono `syntax`), poi si esegue.
//!   `check` si ferma dopo la compilazione: nessuna riga del codice gira.
//! - Dopo `main(vars)` si eseguono i lavori in coda finché ce ne sono: una
//!   `Promise` restituita da `main` si attende così (non c'è ciclo di eventi).
//! - Ritorno validato come nel §12.1.

use std::cell::Cell;
use std::collections::BTreeMap;
use std::ffi::CStr;
use std::rc::Rc;
use std::time::{Duration, Instant};

use rquickjs::promise::PromiseState;
use rquickjs::{Coerced, Context, Ctx, Error as JsError, FromJs, Object, Runtime, Value, qjs};
use yggdrasil_sandbox::proto::{ChildMsg, ErrorKind, Init, Mode};

use crate::{EXIT_OK, EXIT_PROTOCOL, api, error, fail_sandbox, io, lib_api, lock_down_and_ready};

const MIB: usize = 1024 * 1024;
/// Soglia del GC di QuickJS.
pub const GC_THRESHOLD: usize = 8 * MIB;
/// Margine dell'interruzione prima della scadenza del passo.
pub const DEADLINE_MARGIN: Duration = Duration::from_millis(100);
/// Caratteri al più del messaggio di un'eccezione.
pub const MAX_MESSAGE_CHARS: usize = 512;
/// Byte al più di un valore restituito in `vars`.
pub const MAX_VALUE_BYTES: usize = 4096;
/// Nome di file del codice dello script nelle tracce di QuickJS.
const SCRIPT_FILE: &CStr = c"script";

/// Runtime con i limiti di `init`, creato prima del filtro seccomp.
pub fn new_runtime(init: &Init) -> Result<Runtime, i32> {
    let runtime = Runtime::new().map_err(|_| fail_sandbox("runtime JavaScript non creato"))?;
    runtime.set_memory_limit((init.limits.heap_mb as usize).saturating_mul(MIB));
    runtime.set_max_stack_size((init.limits.stack_kb as usize).saturating_mul(1024));
    runtime.set_gc_threshold(GC_THRESHOLD);
    Ok(runtime)
}

/// Modi `run` e `check` dopo Landlock: runtime, filtro, `ready`, codice.
pub fn run(init: Init, abi: u8, started: Instant) -> i32 {
    let runtime = match new_runtime(&init) {
        Ok(rt) => rt,
        Err(code) => return code,
    };
    let deadline = started + Duration::from_millis(init.deadline_ms);
    let soft_deadline =
        started + Duration::from_millis(init.deadline_ms).saturating_sub(DEADLINE_MARGIN);
    let interrupted = Rc::new(Cell::new(false));
    let flag = Rc::clone(&interrupted);
    runtime.set_interrupt_handler(Some(Box::new(move || {
        let late = Instant::now() >= soft_deadline;
        if late {
            flag.set(true);
        }
        late
    })));
    let context = match Context::full(&runtime) {
        Ok(ctx) => ctx,
        Err(_) => return fail_sandbox("contesto JavaScript non creato"),
    };
    if let Err(code) = lock_down_and_ready(abi, None) {
        return code;
    }
    let outcome = match init.mode {
        Mode::Check => context.with(|ctx| match compile(&ctx, &init.code) {
            Ok(_) => ChildMsg::Checked(Default::default()),
            Err(e) => failure(&ctx, e, &interrupted, ErrorKind::Syntax),
        }),
        _ => execute(&context, &init, deadline, soft_deadline, &interrupted),
    };
    match io::send(&outcome) {
        Ok(()) => EXIT_OK,
        Err(_) => EXIT_PROTOCOL,
    }
}

/// Esito intermedio: il messaggio finale è già deciso.
type Step<T> = Result<T, Box<ChildMsg>>;

fn execute(
    context: &Context,
    init: &Init,
    deadline: Instant,
    soft_deadline: Instant,
    interrupted: &Cell<bool>,
) -> ChildMsg {
    context.with(|ctx| match call_main(&ctx, init, deadline, interrupted) {
        Ok(value) => finish(&ctx, value, init, soft_deadline, interrupted),
        Err(msg) => *msg,
    })
}

/// Libreria, `vars`, compilazione, codice di primo livello e `main(vars)`.
fn call_main<'js>(
    ctx: &Ctx<'js>,
    init: &Init,
    deadline: Instant,
    interrupted: &Cell<bool>,
) -> Step<Value<'js>> {
    let exception = |e: JsError| Box::new(failure(ctx, e, interrupted, ErrorKind::Exception));
    lib_api::install(ctx, api::Api::new(init, deadline)).map_err(exception)?;
    let vars = frozen_vars(ctx, &init.vars).map_err(exception)?;
    let compiled = compile(ctx, &init.code)
        .map_err(|e| Box::new(failure(ctx, e, interrupted, ErrorKind::Syntax)))?;
    eval_function(ctx, compiled).map_err(exception)?;
    let main: Value = ctx.globals().get("main").map_err(exception)?;
    let Some(main) = main.into_function() else {
        return Err(Box::new(invalid("`main` non definita")));
    };
    main.call((vars,)).map_err(exception)
}

/// Lavori in coda, promessa di `main`, validazione del ritorno.
fn finish<'js>(
    ctx: &Ctx<'js>,
    value: Value<'js>,
    init: &Init,
    soft_deadline: Instant,
    interrupted: &Cell<bool>,
) -> ChildMsg {
    drain_jobs(ctx, soft_deadline, interrupted);
    if interrupted.get() {
        return interrupted_msg();
    }
    let value = match value.as_promise() {
        None => value,
        Some(promise) => match promise.state() {
            PromiseState::Pending => return invalid("promessa di `main` mai risolta"),
            PromiseState::Resolved | PromiseState::Rejected => match promise.result::<Value>() {
                Some(Ok(value)) => value,
                Some(Err(e)) => return failure(ctx, e, interrupted, ErrorKind::Exception),
                None => return invalid("promessa di `main` mai risolta"),
            },
        },
    };
    match validate(ctx, value, init) {
        Ok(msg) => msg,
        Err(Invalid::Message(msg)) => *msg,
        Err(Invalid::Js(e)) => failure(ctx, e, interrupted, ErrorKind::Exception),
    }
}

/// Esegue i lavori in coda (promesse) fino a esaurimento o alla scadenza. Un
/// lavoro fallito (promessa rifiutata che nessuno attende) non ferma gli
/// altri; l'esito di `main` si legge poi dalla sua promessa.
fn drain_jobs(ctx: &Ctx<'_>, soft_deadline: Instant, interrupted: &Cell<bool>) {
    // SAFETY: il runtime è quello del contesto e resta vivo per tutta la
    // funzione; un solo thread.
    let runtime = unsafe { qjs::JS_GetRuntime(ctx.as_raw().as_ptr()) };
    loop {
        if Instant::now() >= soft_deadline {
            interrupted.set(true);
            return;
        }
        let mut job_ctx: *mut qjs::JSContext = std::ptr::null_mut();
        // SAFETY: `job_ctx` vive per tutta la chiamata; il contesto dei lavori
        // è l'unico del runtime, cioè `ctx`.
        let rc = unsafe { qjs::JS_ExecutePendingJob(runtime, &mut job_ctx) };
        if rc == 0 {
            return;
        }
        if rc < 0 {
            // Toglie l'eccezione pendente del lavoro fallito.
            drop(ctx.catch());
            if interrupted.get() {
                return;
            }
        }
    }
}

/// `vars` come oggetto congelato, creato prima del codice dello script (che
/// potrebbe sostituire `Object.freeze`).
fn frozen_vars<'js>(
    ctx: &Ctx<'js>,
    vars: &BTreeMap<String, String>,
) -> rquickjs::Result<Object<'js>> {
    let object = Object::new(ctx.clone())?;
    for (name, value) in vars {
        object.set(name.as_str(), value.as_str())?;
    }
    let object_ctor: Object = ctx.globals().get("Object")?;
    let freeze: rquickjs::Function = object_ctor.get("freeze")?;
    freeze.call::<_, Object>((object,))
}

/// Valuta `source` con `JS_Eval` e il nome di file dato; un'eccezione resta
/// pendente nel contesto (`Ctx::catch`).
pub fn eval_raw<'js>(
    ctx: &Ctx<'js>,
    source: &str,
    file: &CStr,
    flags: u32,
) -> rquickjs::Result<Value<'js>> {
    // JS_Eval vuole il testo terminato da NUL (NUL interni ammessi).
    let mut bytes = Vec::with_capacity(source.len() + 1);
    bytes.extend_from_slice(source.as_bytes());
    bytes.push(0);
    // SAFETY: `bytes` e `file` vivono per tutta la chiamata; il valore
    // restituito è nostro (riferimento posseduto) e passa a `Value`.
    unsafe {
        let value = qjs::JS_Eval(
            ctx.as_raw().as_ptr(),
            bytes.as_ptr().cast(),
            source.len() as _,
            file.as_ptr(),
            (qjs::JS_EVAL_TYPE_GLOBAL | flags) as _,
        );
        if qjs::JS_IsException(value) {
            return Err(JsError::Exception);
        }
        Ok(Value::from_raw(ctx.clone(), value))
    }
}

/// Compila il codice dello script senza eseguirlo.
fn compile<'js>(ctx: &Ctx<'js>, code: &str) -> rquickjs::Result<Value<'js>> {
    eval_raw(ctx, code, SCRIPT_FILE, qjs::JS_EVAL_FLAG_COMPILE_ONLY)
}

/// Esegue il codice di primo livello compilato da [`compile`].
fn eval_function<'js>(ctx: &Ctx<'js>, compiled: Value<'js>) -> rquickjs::Result<()> {
    // SAFETY: JS_EvalFunction consuma un riferimento: lo diamo duplicato,
    // `compiled` libera il suo alla caduta. Il risultato è nostro.
    unsafe {
        let raw = qjs::JS_DupValue(ctx.as_raw().as_ptr(), compiled.as_raw());
        let result = qjs::JS_EvalFunction(ctx.as_raw().as_ptr(), raw);
        if qjs::JS_IsException(result) {
            return Err(JsError::Exception);
        }
        drop(Value::from_raw(ctx.clone(), result));
    }
    Ok(())
}

fn interrupted_msg() -> ChildMsg {
    error(ErrorKind::Interrupted, "tempo dello script scaduto")
}

fn invalid(message: &str) -> ChildMsg {
    error(ErrorKind::InvalidResult, &truncate(message))
}

fn truncate(text: &str) -> String {
    text.chars().take(MAX_MESSAGE_CHARS).collect()
}

/// Messaggio finale per un errore di QuickJS: interruzione, memoria, oppure
/// `kind` (eccezione o sintassi) con testo, riga e colonna.
fn failure(ctx: &Ctx<'_>, e: JsError, interrupted: &Cell<bool>, kind: ErrorKind) -> ChildMsg {
    if interrupted.get() {
        return interrupted_msg();
    }
    if !matches!(e, JsError::Exception) {
        // Errore di conversione di rquickjs, non un'eccezione dello script.
        return error(
            ErrorKind::Exception,
            "errore interno del runtime JavaScript",
        );
    }
    let caught = ctx.catch();
    let Some(object) = caught.as_object() else {
        // Senza memoria QuickJS può non riuscire a creare l'`InternalError`:
        // l'eccezione resta `null` (o vuota). Vicino al limite è `memory`,
        // non un'eccezione dello script (un `throw null` lontano dal limite
        // resta `exception`).
        if heap_exhausted(ctx) {
            return error(ErrorKind::Memory, "memoria dello script esaurita");
        }
        let text = Coerced::<String>::from_js(ctx, caught)
            .map(|c| c.0)
            .unwrap_or_else(|_| "eccezione senza testo".to_owned());
        return error(kind, &truncate(&text));
    };
    let name: Option<String> = object.get("name").ok();
    let message: Option<String> = object.get("message").ok();
    if caught.is_error()
        && name.as_deref() == Some("InternalError")
        && message.as_deref() == Some("out of memory")
    {
        return error(ErrorKind::Memory, "memoria dello script esaurita");
    }
    let text = match (name, message) {
        (Some(n), Some(m)) if !n.is_empty() => format!("{n}: {m}"),
        (_, Some(m)) => m,
        (Some(n), None) => n,
        (None, None) => "eccezione senza testo".to_owned(),
    };
    let stack: Option<String> = object.get("stack").ok();
    let (line, column) = stack.as_deref().and_then(script_position).unzip();
    ChildMsg::Error {
        kind,
        message: truncate(&text),
        line,
        column,
    }
}

/// Margine sotto il limite di memoria entro cui un'eccezione senza oggetto
/// si legge come memoria esaurita.
const OOM_SLACK: i64 = MIB as i64;

/// Memoria di QuickJS al limite (`set_memory_limit`) a meno di [`OOM_SLACK`].
fn heap_exhausted(ctx: &Ctx<'_>) -> bool {
    // SAFETY: runtime del contesto vivo; `usage` è scritta per intero dalla
    // chiamata, che legge solo strutture interne del runtime.
    let usage = unsafe {
        let mut usage: qjs::JSMemoryUsage = std::mem::zeroed();
        qjs::JS_ComputeMemoryUsage(qjs::JS_GetRuntime(ctx.as_raw().as_ptr()), &mut usage);
        usage
    };
    usage.malloc_limit > 0 && usage.malloc_size.saturating_add(OOM_SLACK) >= usage.malloc_limit
}

/// Prima posizione `script:<riga>:<colonna>` di una traccia di QuickJS
/// (`    at script:2:8` per la sintassi, `    at main (script:3:5)` a tempo
/// di esecuzione). Le righe del prelude hanno il nome `muspell`.
fn script_position(stack: &str) -> Option<(u32, u32)> {
    stack.lines().find_map(|line| {
        let start = line
            .find("(script:")
            .map(|i| i + 1)
            .or_else(|| line.find("at script:").map(|i| i + 3))?;
        let mut parts = line[start + "script:".len()..].split(':');
        let row = parts.next()?.parse().ok()?;
        let col: String = parts
            .next()?
            .chars()
            .take_while(char::is_ascii_digit)
            .collect();
        Some((row, col.parse().ok()?))
    })
}

enum Invalid {
    Message(Box<ChildMsg>),
    Js(JsError),
}

impl From<JsError> for Invalid {
    fn from(e: JsError) -> Self {
        Invalid::Js(e)
    }
}

fn reject(message: &str) -> Invalid {
    Invalid::Message(Box::new(invalid(message)))
}

/// Ritorno di `main` (§12.1): `undefined`/`null`, oppure un oggetto con soli
/// `vars` e `destination`.
fn validate<'js>(ctx: &Ctx<'js>, value: Value<'js>, init: &Init) -> Result<ChildMsg, Invalid> {
    let empty = ChildMsg::Result {
        vars: BTreeMap::new(),
        destination: None,
    };
    if value.is_undefined() || value.is_null() {
        return Ok(empty);
    }
    if value.is_array() || value.is_function() {
        return Err(reject(
            "`main` deve restituire un oggetto, `undefined` o `null`",
        ));
    }
    let Some(object) = value.as_object() else {
        return Err(reject(
            "`main` deve restituire un oggetto, `undefined` o `null`",
        ));
    };
    for key in object.keys::<String>() {
        let key = key?;
        if key != "vars" && key != "destination" {
            return Err(reject(&format!(
                "chiave «{key}» non ammessa nel valore restituito: solo `vars` e `destination`"
            )));
        }
    }
    let mut vars = BTreeMap::new();
    let given: Value = object.get("vars")?;
    if !(given.is_undefined() || given.is_null()) {
        let Some(given) = given
            .as_object()
            .filter(|_| !given.is_array() && !given.is_function())
        else {
            return Err(reject("`vars` deve essere un oggetto"));
        };
        for name in given.keys::<String>() {
            let name = name?;
            if !init.outputs.contains(&name) {
                return Err(reject(&format!(
                    "variabile «{name}» non fra gli outputs del passo"
                )));
            }
            let raw: Value = given.get(name.as_str())?;
            let text = to_text(ctx, raw)?
                .ok_or_else(|| reject(&format!("valore di «{name}» non convertibile in testo")))?;
            if text.len() > MAX_VALUE_BYTES {
                return Err(reject(&format!("valore di «{name}» oltre 4 KiB")));
            }
            vars.insert(name, text);
        }
    }
    let destination: Value = object.get("destination")?;
    let destination = if destination.is_undefined() || destination.is_null() {
        None
    } else {
        let Some(key) = destination.as_string().map(|s| s.to_string()).transpose()? else {
            return Err(reject("`destination` deve essere un testo o `null`"));
        };
        if !init.destinations.contains(&key) {
            return Err(reject(&format!(
                "destinazione «{key}» non dichiarata nel passo"
            )));
        }
        Some(key)
    };
    Ok(ChildMsg::Result { vars, destination })
}

/// Testo di un valore di `vars`: testi così come sono; numeri, booleani e
/// BigInt con la conversione di JavaScript; `null` → `""`; oggetti e array con
/// `JSON.stringify`. `None` per `undefined`, funzioni e simboli.
fn to_text<'js>(ctx: &Ctx<'js>, value: Value<'js>) -> rquickjs::Result<Option<String>> {
    if value.is_null() {
        return Ok(Some(String::new()));
    }
    if let Some(s) = value.as_string() {
        return s.to_string().map(Some);
    }
    if value.is_number() || value.is_bool() || value.is_big_int() {
        return Coerced::<String>::from_js(ctx, value).map(|c| Some(c.0));
    }
    if value.is_undefined() || value.is_function() || value.is_symbol() {
        return Ok(None);
    }
    if value.is_object() {
        return ctx
            .json_stringify(value)?
            .map(|s| s.to_string())
            .transpose();
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Runtime da 8 MiB riempito fino al limite (le stringhe restano vive in
    /// `globalThis.a`), poi `throw null`: è il caso in cui QuickJS non riesce
    /// nemmeno a creare l'`InternalError` e l'eccezione non è un oggetto.
    #[test]
    fn null_exception_at_memory_limit_is_memory() {
        let runtime = Runtime::new().unwrap();
        runtime.set_memory_limit(8 * MIB);
        let context = Context::full(&runtime).unwrap();
        let flag = Cell::new(false);
        context.with(|ctx| {
            let thrown = ctx.throw(Value::new_null(ctx.clone()));
            let msg = failure(&ctx, thrown, &flag, ErrorKind::Exception);
            assert!(
                matches!(
                    msg,
                    ChildMsg::Error {
                        kind: ErrorKind::Exception,
                        ..
                    }
                ),
                "lontano dal limite `throw null` resta un'eccezione"
            );
            // L'esito non conta (al limite può fallire anche il `catch`):
            // conta solo che le stringhe restino vive.
            if ctx
                .eval::<(), _>("globalThis.a = []; for (;;) a.push('x'.repeat(65536 + a.length));")
                .is_err()
            {
                drop(ctx.catch());
            }
            let thrown = ctx.throw(Value::new_null(ctx.clone()));
            let msg = failure(&ctx, thrown, &flag, ErrorKind::Exception);
            assert!(
                matches!(
                    msg,
                    ChildMsg::Error {
                        kind: ErrorKind::Memory,
                        ..
                    }
                ),
                "al limite: memory"
            );
        });
    }

    #[test]
    fn positions_from_quickjs_stacks() {
        assert_eq!(script_position("    at script:2:8\n"), Some((2, 8)));
        assert_eq!(
            script_position("    at request (muspell:40:7)\n    at main (script:3:5)\n"),
            Some((3, 5))
        );
        assert_eq!(script_position("    at <eval> (<input>:1:1)\n"), None);
        assert_eq!(script_position(""), None);
    }
}
