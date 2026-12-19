//! Runtime Python (Fase 5, pezzo 5, §11 e §13 della spec): RustPython 0.6.0
//! nello stesso binario, un interprete per esecuzione.
//!
//! Per ora solo la libreria congelata e gli elenchi dei moduli (Task 1);
//! interprete, ordine dell'isolamento e modi `run`/`check` arrivano con il
//! Task 4. L'elenco degli `import` ammessi è una comodità, non una barriera
//! (§29.3): l'introspezione raggiunge comunque solo codice già nel binario.

use rustpython_vm::frozen::FrozenLib;
// I moduli nativi della §13.2 si prendono da `stdlib_module_defs()` nel Task 4.
use rustpython_stdlib as _;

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
