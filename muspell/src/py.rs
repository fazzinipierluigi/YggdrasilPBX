//! Runtime Python (Fase 5, pezzo 5, §10.2, §11, §12 e §13 della spec):
//! RustPython 0.6.0 nello stesso binario, un interprete per esecuzione.
//!
//! Ordine (Invarianti del piano), dopo `prepare_process`, `init`, tetto
//! dell'allocatore, `setrlimit` e Landlock fatti da `main.rs`:
//!
//! 1. [`new_interpreter`]: impostazioni isolate (§11.2), i soli moduli nativi
//!    di [`NATIVE_MODULES`], la libreria congelata di `pylib/`. La costruzione
//!    fa `getcwd` e `stat` di file guida: Landlock nega le aperture, il filtro
//!    seccomp non è ancora attivo (§29.2).
//! 2. Import anticipati dei moduli di [`ALLOWED_MODULES`] e del prelude
//!    (`time` prova `/etc/localtime`, riceve `EACCES` e resta in UTC).
//! 3. `_lockdown` del prelude (P4): `sys.path`, `path_hooks`,
//!    `path_importer_cache`, `meta_path` chiusi, builtin e funzioni tolti
//!    (§11.4), `__import__` sostituito (§13.3).
//! 4. Filtro seccomp `run` e `ready` ([`crate::lock_down_and_ready`]).
//! 5. Solo ora la compilazione del codice dello script, con il nome `script`;
//!    `check` si ferma qui.
//! 6. `install` del prelude (P5) con le native di [`crate::py_api`] mette
//!    `log`, `http`, `exec`, `HttpError`, `ExecError` nei globali dello
//!    script; poi il livello superiore e `main(vars)`.
//!
//! L'elenco degli `import` ammessi è una comodità, non una barriera (§29.3):
//! l'introspezione raggiunge comunque solo codice già nel binario.
//!
//! Nessuna interruzione dentro l'interprete (§11.6): allo scadere del passo
//! il server uccide il processo; `RLIMIT_CPU` resta l'ultima difesa.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use rustpython_vm::builtins::{
    PyBaseExceptionRef, PyCode, PyCoroutine, PyDict, PyDictRef, PyFloat, PyInt, PyList,
    PyMappingProxy, PyStr, PyTuple,
};
use rustpython_vm::compiler::Mode as CompileMode;
use rustpython_vm::frozen::FrozenLib;
use rustpython_vm::function::{ArgMapping, FuncArgs, KwArgs};
use rustpython_vm::scope::Scope;
use rustpython_vm::{
    AsObject, Interpreter, PyObjectRef, PyPayload, PyRef, PyResult, Settings, VirtualMachine,
};
use yggdrasil_sandbox::proto::{ChildMsg, ErrorKind, Init, Mode};

use crate::api::Api;
use crate::{EXIT_OK, EXIT_PROTOCOL, error, fail_sandbox, io, lock_down_and_ready, py_api};

/// Moduli che uno script può importare (§13.1), in quest'ordine.
pub const ALLOWED_MODULES: &[&str] = &[
    "json",
    "re",
    "datetime",
    "time",
    "math",
    "base64",
    "binascii",
    "hashlib",
    "string",
    "struct",
    "collections",
    "functools",
    "itertools",
    "operator",
];

/// Moduli nativi registrati da `rustpython-stdlib` (§13.2), filtrati per nome.
pub const NATIVE_MODULES: &[&str] = &[
    "_json",
    "math",
    "binascii",
    "_datetime",
    "_hashlib",
    "_md5",
    "_sha1",
    "_sha256",
    "_sha512",
    "_sha3",
    "_blake2",
    "_struct",
];

/// Caratteri al più del messaggio di un'eccezione (come JavaScript).
pub const MAX_MESSAGE_CHARS: usize = 512;
/// Byte al più di un valore restituito in `vars`.
pub const MAX_VALUE_BYTES: usize = 4096;
/// Nome di file del codice dello script nelle tracce.
const SCRIPT_FILE: &str = "script";
/// Valore di `TZ` del modo Python: UTC senza file di fuso.
const UTC_TZ: &str = "UTC0";
/// Modulo congelato con `_lockdown` e `install`.
const PRELUDE: &str = "_muspell_prelude";

/// `py_freeze!` non dice a cargo quali file legge: questi due inclusi rifanno
/// la compilazione quando cambia il prelude o, dopo `update.sh`, il `MANIFEST`.
const _TRACKED: [&[u8]; 2] = [
    include_bytes!("../pylib/MANIFEST"),
    include_bytes!("../pylib/_muspell_prelude.py"),
];

/// Sorgenti di `muspell/pylib/` compilati in bytecode alla compilazione di
/// `muspell` (il percorso di `py_freeze!` è relativo a questo file).
pub fn frozen() -> &'static FrozenLib {
    rustpython_vm::py_freeze!(dir = "../pylib")
}

/// Interprete con le impostazioni della §11.2, costruito dopo Landlock e prima
/// del filtro.
pub fn new_interpreter(_init: &Init) -> Result<Interpreter, i32> {
    let mut settings = Settings::default();
    settings.isolated = true;
    settings.ignore_environment = true;
    settings.import_site = false;
    settings.user_site_directory = false;
    settings.write_bytecode = false;
    settings.install_signal_handlers = false;
    settings.safe_path = true;
    settings.quiet = true;
    settings.argv = Vec::new();
    settings.path_list = Vec::new();
    let builder = Interpreter::builder(settings);
    let natives: Vec<_> = rustpython_stdlib::stdlib_module_defs(&builder.ctx)
        .into_iter()
        .filter(|def| NATIVE_MODULES.contains(&def.name.as_str()))
        .collect();
    if natives.len() != NATIVE_MODULES.len() {
        return Err(fail_sandbox("moduli nativi di Python incompleti"));
    }
    Ok(builder
        .add_native_modules(&natives)
        .add_frozen_modules(frozen())
        .build())
}

/// Modi `run` e `check` dopo Landlock: interprete, import, chiusura, filtro,
/// `ready`, codice.
pub fn run(init: Init, abi: u8, started: Instant) -> i32 {
    // Fine del tempo del passo per `http` (§11.6): `Api` non manda la
    // cornice a tempo esaurito e taglia `timeout_ms` al tempo rimasto.
    let deadline = started + Duration::from_millis(init.deadline_ms);
    // Fuso esplicito in forma POSIX: la libc legge il fuso una volta, prima del
    // filtro, e poi lo tiene (senza `TZ` glibc rilegge `/etc/localtime` a ogni
    // `mktime`/`strftime`, cioè `stat` sotto il filtro → SIGSYS). Stessa ora
    // UTC con glibc e musl, come `Date` di JavaScript (§11.6).
    // SAFETY: un solo thread in tutto il processo; nessuno legge l'ambiente in
    // parallelo.
    unsafe { std::env::set_var("TZ", UTC_TZ) };
    let interpreter = match new_interpreter(&init) {
        Ok(interpreter) => interpreter,
        Err(code) => return code,
    };
    let code = interpreter.enter(|vm| session(vm, &init, abi, deadline));
    // Nessuna distruzione dell'interprete: il processo esce subito, e nessun
    // `__del__` dello script gira dopo il messaggio finale.
    std::mem::forget(interpreter);
    code
}

/// Oggetti presi prima del codice dello script (che potrebbe sostituirli).
struct Prepared {
    /// `json.dumps` per i contenitori restituiti in `vars`.
    dumps: PyObjectRef,
    /// `_muspell_prelude.install(natives, g)`.
    install: PyObjectRef,
}

fn session(vm: &VirtualMachine, init: &Init, abi: u8, deadline: Instant) -> i32 {
    let prepared = match prepare(vm) {
        Ok(prepared) => prepared,
        Err(exc) => {
            // Nessuna riga dello script è stata letta: il testo è nostro e
            // della libreria, per il log di `debug` del server.
            eprintln!("python: {}", describe(vm, &exc));
            return fail_sandbox("ambiente Python non preparato");
        }
    };
    if let Err(code) = lock_down_and_ready(abi, None) {
        return code;
    }
    let (outcome, keep) = match compile(vm, &init.code) {
        Err(msg) => (*msg, None),
        Ok(_) if init.mode == Mode::Check => (ChildMsg::Checked(Default::default()), None),
        Ok(code) => execute(vm, &prepared, init, deadline, code),
    };
    // I globali dello script restano vivi fino all'uscita (nessun `__del__`
    // dopo il messaggio finale).
    std::mem::forget((prepared, keep));
    match io::send(&outcome) {
        Ok(()) => EXIT_OK,
        Err(_) => EXIT_PROTOCOL,
    }
}

/// Punti 2 e 3 dell'ordine: import anticipati, prelude, `_lockdown`.
fn prepare(vm: &VirtualMachine) -> PyResult<Prepared> {
    for name in ALLOWED_MODULES {
        vm.import(*name, 0)?;
    }
    let dumps = vm.import("json", 0)?.get_attr("dumps", vm)?;
    let prelude = vm.import(PRELUDE, 0)?;
    let allowed: Vec<PyObjectRef> = ALLOWED_MODULES
        .iter()
        .map(|name| vm.ctx.new_str(*name).into())
        .collect();
    let install = prelude.get_attr("install", vm)?;
    prelude
        .get_attr("_lockdown", vm)?
        .call((vm.ctx.new_tuple(allowed),), vm)?;
    Ok(Prepared { dumps, install })
}

/// Compila il codice dello script senza eseguirlo; un errore è `syntax` con
/// riga e colonna (da 1).
fn compile(vm: &VirtualMachine, code: &str) -> Step<PyRef<PyCode>> {
    vm.compile(code, CompileMode::Exec, SCRIPT_FILE)
        .map_err(|e| {
            let exc = e.into_pyexception(vm, Some(code));
            if !exc.fast_isinstance(vm.ctx.exceptions.syntax_error) {
                return Box::new(failure(vm, &exc));
            }
            let message = match exc
                .as_object()
                .get_attr("msg", vm)
                .ok()
                .and_then(|m| text_of(&m))
            {
                Some(msg) if !msg.is_empty() => format!("{}: {msg}", exc.class().name()),
                _ => exc.class().name().to_string(),
            };
            Box::new(ChildMsg::Error {
                kind: ErrorKind::Syntax,
                message: truncate(&message),
                line: int_attr(vm, &exc, "lineno"),
                column: int_attr(vm, &exc, "offset"),
            })
        })
}

/// Livello superiore dello script, poi `main(vars)` e il ritorno convertito.
/// Restituisce anche i globali dello script, da tenere vivi.
fn execute(
    vm: &VirtualMachine,
    prepared: &Prepared,
    init: &Init,
    deadline: Instant,
    code: PyRef<PyCode>,
) -> (ChildMsg, Option<PyDictRef>) {
    let globals = vm.ctx.new_dict();
    let outcome =
        call_main(vm, prepared, init, deadline, code, &globals).unwrap_or_else(|msg| *msg);
    (outcome, Some(globals))
}

fn call_main(
    vm: &VirtualMachine,
    prepared: &Prepared,
    init: &Init,
    deadline: Instant,
    code: PyRef<PyCode>,
    globals: &PyDictRef,
) -> Step<ChildMsg> {
    let fail = |exc: PyBaseExceptionRef| Box::new(failure(vm, &exc));
    globals
        .set_item("__builtins__", vm.builtins.clone().into(), vm)
        .map_err(fail)?;
    globals
        .set_item("__name__", vm.ctx.new_str("__main__").into(), vm)
        .map_err(fail)?;
    let natives = py_api::natives(vm, Api::new(init, deadline));
    prepared
        .install
        .call((natives, globals.clone()), vm)
        .map_err(fail)?;
    let vars = frozen_vars(vm, &init.vars).map_err(fail)?;
    let scope = Scope::new(
        Some(ArgMapping::from_dict_exact(globals.clone())),
        globals.clone(),
    );
    vm.run_code_obj(code, scope).map_err(fail)?;
    let main = match globals.get_item_opt("main", vm).map_err(fail)? {
        Some(main) if main.is_callable() => main,
        Some(_) => return Err(reject("`main` deve essere una funzione")),
        None => return Err(reject("`main` non definita")),
    };
    let mut value = main.call((vars,), vm).map_err(fail)?;
    if value.downcast_ref::<PyCoroutine>().is_some() {
        value = run_coroutine(vm, value)?;
    }
    convert_result(vm, prepared, value, init)
}

/// `vars` come `MappingProxyType` di un `dict` piatto, costruito da Rust.
fn frozen_vars(vm: &VirtualMachine, vars: &BTreeMap<String, String>) -> PyResult {
    let dict = vm.ctx.new_dict();
    for (name, value) in vars {
        dict.set_item(name.as_str(), vm.ctx.new_str(value.as_str()).into(), vm)?;
    }
    Ok(PyMappingProxy::from(dict).into_ref(&vm.ctx).into())
}

/// `main` asincrona (P7): un solo passo; sospesa → `invalid_result`.
fn run_coroutine(vm: &VirtualMachine, coroutine: PyObjectRef) -> Step<PyObjectRef> {
    match vm.call_method(&coroutine, "send", (vm.ctx.none(),)) {
        Ok(_) => {
            // Il `finally` dello script può fallire: l'esito resta questo.
            let _ = vm.call_method(&coroutine, "close", ());
            Err(reject("`main` asincrona sospesa"))
        }
        Err(exc) if exc.fast_isinstance(vm.ctx.exceptions.stop_iteration) => exc
            .as_object()
            .get_attr("value", vm)
            .map_err(|exc| Box::new(failure(vm, &exc))),
        Err(exc) => Err(Box::new(failure(vm, &exc))),
    }
}

/// Ritorno di `main` (§12.1): `None`, oppure un `dict` con soli `vars` e
/// `destination`; valori convertiti in testo come nei Valori (Ruling 9).
fn convert_result(
    vm: &VirtualMachine,
    prepared: &Prepared,
    value: PyObjectRef,
    init: &Init,
) -> Step<ChildMsg> {
    let mut vars = BTreeMap::new();
    if vm.is_none(&value) {
        return Ok(ChildMsg::Result {
            vars,
            destination: None,
        });
    }
    let Some(object) = value.downcast_ref::<PyDict>() else {
        return Err(reject("`main` deve restituire un `dict` o `None`"));
    };
    let mut given_vars = None;
    let mut given_destination = None;
    for (key, item) in object.items_vec() {
        match exact_str(&key) {
            Some("vars") => given_vars = Some(item),
            Some("destination") => given_destination = Some(item),
            Some(other) => {
                return Err(reject(&format!(
                    "chiave «{other}» non ammessa nel valore restituito: solo `vars` e `destination`"
                )));
            }
            None => {
                return Err(reject(
                    "chiave non ammessa nel valore restituito: solo `vars` e `destination`",
                ));
            }
        }
    }
    if let Some(given) = given_vars.filter(|v| !vm.is_none(v)) {
        let Some(given) = given.downcast_ref::<PyDict>() else {
            return Err(reject("`vars` deve essere un `dict`"));
        };
        for (name, raw) in given.items_vec() {
            let Some(name) = exact_str(&name) else {
                return Err(reject("i nomi in `vars` devono essere testi"));
            };
            if !init.outputs.iter().any(|o| o == name) {
                return Err(reject(&format!(
                    "variabile «{name}» non fra gli outputs del passo"
                )));
            }
            let text = to_text(vm, prepared, &raw)?
                .ok_or_else(|| reject(&format!("valore di «{name}» non convertibile in testo")))?;
            if text.len() > MAX_VALUE_BYTES {
                return Err(reject(&format!("valore di «{name}» oltre 4 KiB")));
            }
            vars.insert(name.to_owned(), text);
        }
    }
    let destination = match given_destination.filter(|d| !vm.is_none(d)) {
        None => None,
        Some(key) => {
            let Some(key) = exact_str(&key) else {
                return Err(reject("`destination` deve essere un testo o `None`"));
            };
            if !init.destinations.iter().any(|d| d == key) {
                return Err(reject(&format!(
                    "destinazione «{key}» non dichiarata nel passo"
                )));
            }
            Some(key.to_owned())
        }
    };
    Ok(ChildMsg::Result { vars, destination })
}

/// Testo di un `str` (anche sottoclasse), `None` per altri tipi o surrogati.
fn exact_str(object: &PyObjectRef) -> Option<&str> {
    object.downcast_ref::<PyStr>().and_then(|s| s.to_str())
}

/// Testo di un valore di `vars` (Ruling 9); `Ok(None)` se non convertibile.
fn to_text(vm: &VirtualMachine, prepared: &Prepared, value: &PyObjectRef) -> Step<Option<String>> {
    if vm.is_none(value) {
        return Ok(Some(String::new()));
    }
    if let Some(s) = value.downcast_ref::<PyStr>() {
        return Ok(s.to_str().map(str::to_owned));
    }
    if value.class().is(vm.ctx.types.bool_type) {
        let truth = value.is(&vm.ctx.true_value);
        return Ok(Some(if truth { "true" } else { "false" }.to_owned()));
    }
    if let Some(int) = value.downcast_ref::<PyInt>() {
        return Ok(Some(int.as_bigint().to_string()));
    }
    if let Some(float) = value.downcast_ref::<PyFloat>() {
        let number = float.to_f64();
        if !number.is_finite() {
            return Ok(None);
        }
        // `repr` di un `float` esatto nuovo: quello del linguaggio, non di
        // una sottoclasse dello script.
        return match vm.ctx.new_float(number).as_object().repr(vm) {
            Ok(text) => Ok(text.to_str().map(str::to_owned)),
            Err(exc) => Err(Box::new(failure(vm, &exc))),
        };
    }
    let container = value.downcast_ref::<PyDict>().is_some()
        || value.downcast_ref::<PyList>().is_some()
        || value.downcast_ref::<PyTuple>().is_some();
    if !container {
        return Ok(None);
    }
    let separators: Vec<PyObjectRef> = vec![vm.ctx.new_str(",").into(), vm.ctx.new_str(":").into()];
    let kwargs: KwArgs = [
        ("separators", vm.ctx.new_tuple(separators).into()),
        ("ensure_ascii", vm.ctx.new_bool(false).into()),
        ("allow_nan", vm.ctx.new_bool(false).into()),
    ]
    .into_iter()
    .collect();
    match prepared
        .dumps
        .call(FuncArgs::new(vec![value.clone()], kwargs), vm)
    {
        Ok(text) => Ok(text
            .downcast_ref::<PyStr>()
            .and_then(|s| s.to_str())
            .map(str::to_owned)),
        Err(exc) if exc.fast_isinstance(vm.ctx.exceptions.memory_error) => {
            Err(Box::new(failure(vm, &exc)))
        }
        Err(_) => Ok(None),
    }
}

/// Esito intermedio: il messaggio finale è già deciso.
type Step<T> = Result<T, Box<ChildMsg>>;

fn reject(message: &str) -> Box<ChildMsg> {
    Box::new(invalid(message))
}

fn invalid(message: &str) -> ChildMsg {
    error(ErrorKind::InvalidResult, &truncate(message))
}

fn truncate(text: &str) -> String {
    text.chars().take(MAX_MESSAGE_CHARS).collect()
}

/// Testo di un oggetto `str`.
fn text_of(object: &PyObjectRef) -> Option<String> {
    object
        .downcast_ref::<PyStr>()
        .map(|s| s.to_string_lossy().into_owned())
}

/// Attributo intero positivo di un'eccezione (riga, colonna).
fn int_attr(vm: &VirtualMachine, exc: &PyBaseExceptionRef, name: &'static str) -> Option<u32> {
    let value = exc.as_object().get_attr(name, vm).ok()?;
    let number = u32::try_from(value.downcast_ref::<PyInt>()?.as_bigint()).ok()?;
    (number >= 1).then_some(number)
}

/// «Tipo: testo» (o solo «Tipo»), P6.
fn describe(vm: &VirtualMachine, exc: &PyBaseExceptionRef) -> String {
    let name = exc.class().name().to_string();
    match exc.as_object().str(vm) {
        Ok(text) if !text.as_wtf8().is_empty() => format!("{name}: {}", text.to_string_lossy()),
        _ => name,
    }
}

/// Messaggio finale per un'eccezione non catturata (P6): `MemoryError` →
/// `memory`; altrimenti `exception` con «Tipo: testo» e la riga dell'ultimo
/// frame del file `script`.
fn failure(vm: &VirtualMachine, exc: &PyBaseExceptionRef) -> ChildMsg {
    if exc.fast_isinstance(vm.ctx.exceptions.memory_error) {
        return error(ErrorKind::Memory, "memoria dello script esaurita");
    }
    ChildMsg::Error {
        kind: ErrorKind::Exception,
        message: truncate(&describe(vm, exc)),
        line: script_line(exc),
        column: None,
    }
}

/// Riga dell'ultimo frame del traceback con `co_filename == "script"`.
fn script_line(exc: &PyBaseExceptionRef) -> Option<u32> {
    let mut line = None;
    let mut next = exc.__traceback__();
    while let Some(tb) = next {
        if tb.frame.f_code().source_path().as_str() == SCRIPT_FILE {
            line = u32::try_from(tb.lineno.get()).ok();
        }
        next = tb.next.lock().clone();
    }
    line
}
