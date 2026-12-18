//! Regole delle richieste `exec` (Fase 5, pezzo 4b, spec §16.1, piano P4-P8):
//! cartelle ammesse, cartelle vietate ai `read_paths`, cartelle del
//! caricatore e forma canonica della richiesta, di cui si calcola
//! `request_sha256`. Pure, senza database né file system.
//!
//! In questo pezzo (Task 1) ci sono solo tipi e costanti; la validazione
//! arriva nel Task 2.

use serde::Serialize;
use yggdrasil_wire::scripts::ArgRule;

/// Cartelle dei programmi: il percorso dev'essere un discendente stretto di
/// una di esse, confrontando per componenti (`/usr/binx` non è sotto
/// `/usr/bin`).
pub const PROGRAM_DIRS: &[&str] = &[
    "/usr/bin",
    "/usr/sbin",
    "/usr/local/bin",
    "/usr/local/sbin",
    "/bin",
    "/sbin",
    "/opt",
];

/// Cartelle vietate ai `read_paths`, né dentro né antenati (P6).
pub const FORBIDDEN_READ_DIRS: &[&str] = &[
    "/var/lib/yggdrasil",
    "/etc/yggdrasil",
    "/var/log/yggdrasil",
    "/run",
    "/proc",
    "/sys",
    "/dev",
    "/home",
    "/root",
    "/tmp",
    "/var/tmp",
];

/// Cartelle del caricatore (`PT_INTERP`): `ld-linux` e `ld-musl` stanno
/// sempre sotto una di queste, mai fra i programmi (P3).
pub const LOADER_DIRS: &[&str] = &["/lib", "/lib64", "/usr/lib", "/usr/lib64"];

/// La parte della richiesta che l'approvazione vincola: `reason` e `name`
/// non entrano. La serializzazione di serde senza spazi, con i campi in
/// quest'ordine, è il testo di cui `request_sha256` è l'impronta (P8).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CanonicalRequest {
    pub path: String,
    pub args: Vec<ArgRule>,
    pub read_paths: Vec<String>,
}
