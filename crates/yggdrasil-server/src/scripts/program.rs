//! Controlli sul file del programma di una richiesta `exec` (Fase 5, pezzo
//! 4b, spec §16.3 e §16.4, piano P3-P6, P22): `realpath` nelle cartelle
//! ammesse, file regolare, proprietario root, nessuna scrittura per gruppo
//! o altri, antenati di root, formato (ELF a 64 bit o script con `#!`),
//! interprete, caricatore e `read_paths`; le impronte si calcolano solo
//! all'approvazione.
//!
//! Decisione dell'utente (§16.6): l'impronta del file **non** ferma
//! l'esecuzione; un file sparito o non conforme fa fallire la corsa con
//! `exec_missing`.

use sha2::{Digest, Sha256};
use std::fmt;
use std::fs::{self, File, Metadata};
use std::io::{self, Read};
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use yggdrasil_heimdall::exec_rules::{
    FORBIDDEN_READ_DIRS, LOADER_DIRS, MAX_PATH_BYTES, PROGRAM_DIRS, normal_abs_path, under,
};
use yggdrasil_sandbox::proto::PathRef;
use yggdrasil_wire::scripts::{ApprovedFile, ApprovedProgram, ExecGrant, FileCheck, FileCheckName};

/// Byte letti dall'inizio del file per il formato: intestazione ELF,
/// tabella dei segmenti e `PT_INTERP`, o la riga `#!`. Senza impronte non
/// si legge altro.
pub const HEADER_READ_BYTES: u64 = 64 * 1024;
/// La riga `#!` al più di tanti byte, senza il ritorno a capo (P22).
pub const SHEBANG_MAX_BYTES: usize = 256;

/// I nove controlli, nell'ordine in cui si mostrano.
pub const CHECK_ORDER: [FileCheckName; 9] = [
    FileCheckName::AllowedDir,
    FileCheckName::RegularFile,
    FileCheckName::OwnerRoot,
    FileCheckName::NotWritable,
    FileCheckName::Ancestors,
    FileCheckName::Format,
    FileCheckName::Interpreter,
    FileCheckName::Loader,
    FileCheckName::ReadPaths,
];

const ELF_HEADER_BYTES: usize = 64;
const ELF_PHDR_BYTES: usize = 56;
const ELF_CLASS_64: u8 = 2;
const ELF_DATA_LE: u8 = 1;
const ET_EXEC: u16 = 2;
const ET_DYN: u16 = 3;
const EM_X86_64: u16 = 62;
const PT_INTERP: u32 = 3;
const UNVERIFIABLE: &str = "non verificabile: un controllo precedente è fallito";

/// Perché il contenuto non è un programma ammesso (P22). Il testo è nostro.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FormatError {
    /// Non comincia con la firma ELF.
    NotElf,
    /// ELF non a 64 bit.
    Class,
    /// ELF non little-endian.
    Endian,
    /// ELF né eseguibile né oggetto condiviso.
    Kind,
    /// ELF non x86_64.
    Machine,
    /// Intestazione o tabella dei segmenti tronca.
    Truncated,
    /// `PT_INTERP` non valido (senza NUL, ripetuto, non assoluto).
    Interp,
    /// Riga `#!` oltre 256 byte o non UTF-8.
    ShebangLine,
    /// Interprete della riga `#!` non assoluto o non normalizzato.
    ShebangInterpreter,
    /// Interprete `env`: non ammesso.
    Env,
}

impl fmt::Display for FormatError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::NotElf => "né un programma ELF né uno script con #!",
            Self::Class => "ELF non a 64 bit",
            Self::Endian => "ELF non little-endian",
            Self::Kind => "ELF non eseguibile",
            Self::Machine => "ELF non per x86_64",
            Self::Truncated => "ELF tronco",
            Self::Interp => "interprete dinamico dell'ELF non valido",
            Self::ShebangLine => "riga #! oltre 256 byte o non leggibile",
            Self::ShebangInterpreter => "interprete della riga #! non assoluto o non normalizzato",
            Self::Env => "interprete env non ammesso",
        })
    }
}

/// Cosa serve al lanciatore (P5): percorsi canonici con `dev` e `ino` del
/// controllo. Per un ELF `exec` è il programma; per uno script `exec` è
/// l'interprete ELF della riga `#!` (lo stesso file di `interpreter`, con
/// l'argomento della riga) e `script` è il programma richiesto, che
/// l'interprete legge per percorso. `loader` è il `PT_INTERP` del file in
/// `exec`. `argv0` è il percorso come scritto: della richiesta per un ELF,
/// della riga `#!` per uno script.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaunchPlan {
    pub argv0: String,
    pub exec: PathRef,
    pub interpreter: Option<(PathRef, Option<String>)>,
    pub script: Option<PathRef>,
    pub loader: Option<PathRef>,
    /// Solo i `read_paths` che esistono, canonici (gli assenti si saltano).
    pub read_paths: Vec<PathRef>,
}

/// Esito dei controlli: sempre i nove nomi in [`CHECK_ORDER`]; il piano
/// solo con tutti i controlli verdi; i dati del record (P3) solo con le
/// impronte e tutti i controlli verdi.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Inspection {
    pub checks: Vec<FileCheck>,
    pub plan: Option<LaunchPlan>,
    pub facts: Option<ApprovedProgram>,
}

/// Radici e cartelle dei controlli. Le funzioni pubbliche usano sempre
/// [`SYSTEM_ROOTS`], cioè le costanti di `exec_rules`; i test passano una
/// cartella temporanea e l'utente dei test come proprietario ammesso.
pub(crate) struct Roots<'a> {
    /// Proprietario ammesso oltre a root (0 in produzione: solo root).
    pub(crate) owner_uid: u32,
    pub(crate) program_dirs: &'a [&'a str],
    pub(crate) loader_dirs: &'a [&'a str],
    pub(crate) forbidden_read_dirs: &'a [&'a str],
}

pub(crate) const SYSTEM_ROOTS: Roots<'static> = Roots {
    owner_uid: 0,
    program_dirs: PROGRAM_DIRS,
    loader_dirs: LOADER_DIRS,
    forbidden_read_dirs: FORBIDDEN_READ_DIRS,
};

impl Roots<'_> {
    fn owner_ok(&self, uid: u32) -> bool {
        uid == 0 || uid == self.owner_uid
    }

    /// Né dentro né antenato (né uguale) di una cartella vietata (P6), come
    /// `exec_rules::read_path_allowed` ma con le cartelle dei test.
    fn read_allowed(&self, path: &str) -> bool {
        self.forbidden_read_dirs
            .iter()
            .all(|dir| path != *dir && !under(dir, path) && !under(path, dir))
    }
}

/// Controlli sul file del programma di una richiesta, con le impronte solo
/// se `with_hashes` (approvazione e dettaglio). Il lavoro sui file gira in
/// `spawn_blocking`.
pub async fn inspect_program(request: &ExecGrant, with_hashes: bool) -> Inspection {
    let request = request.clone();
    match tokio::task::spawn_blocking(move || {
        inspect_with_roots(&request, with_hashes, &SYSTEM_ROOTS)
    })
    .await
    {
        Ok(inspection) => inspection,
        Err(error) => {
            tracing::error!("script: controlli sul programma interrotti: {error}");
            Inspection {
                checks: Board::new().finish(),
                plan: None,
                facts: None,
            }
        }
    }
}

/// I controlli di ogni `exec` (P4): gli stessi, senza impronte; il primo
/// controllo fallito diventa `exec_missing` per lo script, con un `warn` nel
/// log che lo nomina.
pub async fn verify_program(request: &ExecGrant) -> Result<LaunchPlan, FileCheckName> {
    let owned = request.clone();
    let result = tokio::task::spawn_blocking(move || verify_with_roots(&owned, &SYSTEM_ROOTS))
        .await
        .unwrap_or_else(|error| {
            tracing::error!("script: controlli sul programma interrotti: {error}");
            Err(FileCheckName::AllowedDir)
        });
    if let Err(check) = &result {
        tracing::warn!(
            path = %request.path,
            check = ?check,
            "script: programma exec non conforme, controllo fallito"
        );
    }
    result
}

pub(crate) fn verify_with_roots(
    request: &ExecGrant,
    roots: &Roots<'_>,
) -> Result<LaunchPlan, FileCheckName> {
    let inspection = inspect_with_roots(request, false, roots);
    match inspection.plan {
        Some(plan) => Ok(plan),
        None => Err(inspection
            .checks
            .iter()
            .find(|check| !check.ok)
            .map(|check| check.name)
            .unwrap_or(FileCheckName::AllowedDir)),
    }
}

/// Il corpo dei controlli, sincrono, con radici e cartelle come parametro.
pub(crate) fn inspect_with_roots(
    request: &ExecGrant,
    with_hashes: bool,
    roots: &Roots<'_>,
) -> Inspection {
    let mut board = Board::new();
    let launch = match Resolved::of(&request.path) {
        None => {
            if roots
                .program_dirs
                .iter()
                .any(|dir| under(dir, &request.path))
            {
                board.pass(FileCheckName::AllowedDir);
            } else {
                board.fail(
                    FileCheckName::AllowedDir,
                    "il programma non sta sotto una cartella ammessa",
                );
            }
            board.fail(
                FileCheckName::RegularFile,
                "il file non esiste o non è raggiungibile",
            );
            None
        }
        Some(program) => {
            for (name, outcome) in structural(&program, roots.program_dirs, roots) {
                match outcome {
                    Ok(()) => board.pass(name),
                    Err(detail) => board.fail(name, detail),
                }
            }
            if program.meta.is_file() {
                program_launch(request, program, roots, &mut board)
            } else {
                None
            }
        }
    };
    let read_paths = check_read_paths(request, roots, &mut board);
    let Some(launch) = launch.filter(|_| board.all_ok()) else {
        return Inspection {
            checks: board.finish(),
            plan: None,
            facts: None,
        };
    };
    let facts = if with_hashes {
        match launch.facts() {
            Ok(facts) => Some(facts),
            Err(error) => {
                tracing::debug!("script: impronta del programma non calcolata: {error}");
                board.fail(
                    FileCheckName::Format,
                    "lettura del file per l'impronta non riuscita",
                );
                return Inspection {
                    checks: board.finish(),
                    plan: None,
                    facts: None,
                };
            }
        }
    } else {
        None
    };
    Inspection {
        checks: board.finish(),
        plan: Some(launch.plan(read_paths)),
        facts,
    }
}

/// Le righe dei controlli, tutte rosse finché un controllo non le decide.
struct Board {
    checks: Vec<FileCheck>,
}

impl Board {
    fn new() -> Self {
        Self {
            checks: CHECK_ORDER
                .iter()
                .map(|name| FileCheck {
                    name: *name,
                    ok: false,
                    detail: Some(UNVERIFIABLE.to_string()),
                })
                .collect(),
        }
    }

    fn set(&mut self, name: FileCheckName, ok: bool, detail: Option<String>) {
        if let Some(check) = self.checks.iter_mut().find(|check| check.name == name) {
            check.ok = ok;
            check.detail = detail;
        }
    }

    fn pass(&mut self, name: FileCheckName) {
        self.set(name, true, None);
    }

    fn fail(&mut self, name: FileCheckName, detail: impl Into<String>) {
        self.set(name, false, Some(detail.into()));
    }

    fn all_ok(&self) -> bool {
        self.checks.iter().all(|check| check.ok)
    }

    fn finish(self) -> Vec<FileCheck> {
        self.checks
    }
}

/// Un file risolto: percorso come scritto, canonico e `lstat` del canonico.
#[derive(Clone)]
struct Resolved {
    written: String,
    canonical: String,
    meta: Metadata,
}

impl Resolved {
    fn of(written: &str) -> Option<Self> {
        let canonical = match fs::canonicalize(written) {
            Ok(path) => path,
            Err(error) => {
                tracing::debug!("script: file exec non risolto: {error}");
                return None;
            }
        };
        let canonical = canonical.to_str()?.to_string();
        let meta = fs::symlink_metadata(&canonical).ok()?;
        Some(Self {
            written: written.to_string(),
            canonical,
            meta,
        })
    }

    fn path_ref(&self) -> PathRef {
        PathRef {
            path: self.canonical.clone(),
            dev: self.meta.dev(),
            ino: self.meta.ino(),
        }
    }

    fn file_name(&self) -> Option<&str> {
        Path::new(&self.canonical).file_name()?.to_str()
    }

    fn approved(&self) -> io::Result<ApprovedFile> {
        Ok(ApprovedFile {
            written_path: self.written.clone(),
            canonical_path: self.canonical.clone(),
            sha256_at_approval: sha256_file(&self.canonical)?,
        })
    }
}

/// I cinque controlli strutturali di un file risolto: cartella ammessa,
/// file regolare, proprietario, modo, antenati.
fn structural(
    file: &Resolved,
    dirs: &[&str],
    roots: &Roots<'_>,
) -> [(FileCheckName, Result<(), String>); 5] {
    let allowed = if dirs.iter().any(|dir| under(dir, &file.canonical)) {
        Ok(())
    } else {
        Err(format!(
            "{} non sta sotto una cartella ammessa",
            file.canonical
        ))
    };
    let regular = if file.meta.is_file() {
        Ok(())
    } else {
        Err("non è un file regolare".to_string())
    };
    let owner = if roots.owner_ok(file.meta.uid()) {
        Ok(())
    } else {
        Err("il proprietario non è root".to_string())
    };
    let writable = if file.meta.mode() & 0o022 == 0 {
        Ok(())
    } else {
        Err("scrivibile dal gruppo o da altri".to_string())
    };
    [
        (FileCheckName::AllowedDir, allowed),
        (FileCheckName::RegularFile, regular),
        (FileCheckName::OwnerRoot, owner),
        (FileCheckName::NotWritable, writable),
        (FileCheckName::Ancestors, ancestors(&file.canonical, roots)),
    ]
}

/// Ogni cartella antenata (fino a `/`) è di root e non scrivibile dal
/// gruppo o da altri.
fn ancestors(canonical: &str, roots: &Roots<'_>) -> Result<(), String> {
    let mut next = Path::new(canonical).parent();
    while let Some(dir) = next {
        let clean = fs::symlink_metadata(dir).is_ok_and(|meta| {
            meta.is_dir() && roots.owner_ok(meta.uid()) && meta.mode() & 0o022 == 0
        });
        if !clean {
            return Err(format!(
                "la cartella {} non è di root o è scrivibile dal gruppo o da altri",
                dir.display()
            ));
        }
        next = dir.parent();
    }
    Ok(())
}

/// Un file accessorio (interprete o caricatore) sotto `dirs`: il primo dei
/// controlli strutturali che fallisce, come testo.
fn accessory_issue(file: &Resolved, dirs: &[&str], roots: &Roots<'_>) -> Option<String> {
    structural(file, dirs, roots)
        .into_iter()
        .find_map(|(_, outcome)| outcome.err())
}

/// Il programma da lanciare, prima dei `read_paths`.
struct Launch {
    argv0: String,
    program: Resolved,
    interpreter: Option<(Resolved, Option<String>)>,
    loader: Option<Resolved>,
}

impl Launch {
    fn plan(&self, read_paths: Vec<PathRef>) -> LaunchPlan {
        let (exec, script) = match &self.interpreter {
            Some((interpreter, _)) => (interpreter.path_ref(), Some(self.program.path_ref())),
            None => (self.program.path_ref(), None),
        };
        LaunchPlan {
            argv0: self.argv0.clone(),
            exec,
            interpreter: self
                .interpreter
                .as_ref()
                .map(|(file, arg)| (file.path_ref(), arg.clone())),
            script,
            loader: self.loader.as_ref().map(Resolved::path_ref),
            read_paths,
        }
    }

    fn facts(&self) -> io::Result<ApprovedProgram> {
        let interpreter = match &self.interpreter {
            Some((file, _)) => Some(file.approved()?),
            None => None,
        };
        let loader = match &self.loader {
            Some(file) => Some(file.approved()?),
            None => None,
        };
        Ok(ApprovedProgram {
            canonical_path: self.program.canonical.clone(),
            sha256_at_approval: sha256_file(&self.program.canonical)?,
            size: self.program.meta.len(),
            owner_uid: self.program.meta.uid(),
            mode: self.program.meta.mode() & 0o7777,
            interpreter,
            loader,
        })
    }
}

/// Formato, interprete e caricatore di un file regolare.
fn program_launch(
    request: &ExecGrant,
    program: Resolved,
    roots: &Roots<'_>,
    board: &mut Board,
) -> Option<Launch> {
    let Ok(header) = read_header(&program.canonical) else {
        board.fail(FileCheckName::Format, "il file non si può leggere");
        return None;
    };
    if !header.starts_with(b"#!") {
        let loader = match elf_interp(&header) {
            Ok(loader) => loader,
            Err(error) => {
                board.fail(FileCheckName::Format, error.to_string());
                return None;
            }
        };
        board.pass(FileCheckName::Format);
        board.pass(FileCheckName::Interpreter);
        let loader = check_loader(loader, roots, board)?;
        return Some(Launch {
            argv0: request.path.clone(),
            program,
            interpreter: None,
            loader,
        });
    }
    let (written, arg) = match shebang(&header) {
        Ok(Some(line)) => line,
        Ok(None) => {
            board.fail(FileCheckName::Format, FormatError::ShebangLine.to_string());
            return None;
        }
        Err(error) => {
            board.fail(FileCheckName::Format, error.to_string());
            return None;
        }
    };
    board.pass(FileCheckName::Format);
    let (interpreter, loader) = match check_interpreter(&written, roots) {
        Ok(found) => found,
        Err(detail) => {
            board.fail(FileCheckName::Interpreter, detail);
            return None;
        }
    };
    board.pass(FileCheckName::Interpreter);
    let loader = check_loader(loader, roots, board)?;
    Some(Launch {
        argv0: written,
        program,
        interpreter: Some((interpreter, arg)),
        loader,
    })
}

/// L'interprete della riga `#!`: gli stessi controlli del programma, nome
/// diverso da `env` anche dopo la risoluzione, ELF (non un altro script).
/// Restituisce anche il suo `PT_INTERP`.
fn check_interpreter(
    written: &str,
    roots: &Roots<'_>,
) -> Result<(Resolved, Option<String>), String> {
    let interpreter =
        Resolved::of(written).ok_or_else(|| format!("l'interprete {written} non esiste"))?;
    if interpreter.file_name() == Some("env") {
        return Err(FormatError::Env.to_string());
    }
    if let Some(issue) = accessory_issue(&interpreter, roots.program_dirs, roots) {
        return Err(format!("interprete: {issue}"));
    }
    let header = read_header(&interpreter.canonical)
        .map_err(|_| "l'interprete non si può leggere".to_string())?;
    let loader = elf_interp(&header)
        .map_err(|error| format!("l'interprete non è un ELF ammesso: {error}"))?;
    Ok((interpreter, loader))
}

/// Il caricatore (`PT_INTERP`) sotto le cartelle del caricatore (P3).
/// `None` se il controllo è fallito (scritto nel tabellone).
fn check_loader(
    written: Option<String>,
    roots: &Roots<'_>,
    board: &mut Board,
) -> Option<Option<Resolved>> {
    let Some(written) = written else {
        board.pass(FileCheckName::Loader);
        return Some(None);
    };
    let Some(loader) = Resolved::of(&written) else {
        board.fail(
            FileCheckName::Loader,
            format!("il caricatore {written} non esiste"),
        );
        return None;
    };
    if let Some(issue) = accessory_issue(&loader, roots.loader_dirs, roots) {
        board.fail(FileCheckName::Loader, format!("caricatore: {issue}"));
        return None;
    }
    board.pass(FileCheckName::Loader);
    Some(Some(loader))
}

/// I `read_paths` (P6): ammessi come scritti e dopo la risoluzione; quelli
/// assenti si saltano (P5).
fn check_read_paths(request: &ExecGrant, roots: &Roots<'_>, board: &mut Board) -> Vec<PathRef> {
    let mut refs = Vec::new();
    let mut refused = Vec::new();
    let mut missing = 0usize;
    for (index, path) in request.read_paths.iter().enumerate() {
        if !roots.read_allowed(path) {
            refused.push(index.to_string());
            continue;
        }
        match Resolved::of(path) {
            None => missing += 1,
            Some(file) if roots.read_allowed(&file.canonical) => refs.push(file.path_ref()),
            Some(_) => refused.push(index.to_string()),
        }
    }
    if !refused.is_empty() {
        board.fail(
            FileCheckName::ReadPaths,
            format!(
                "percorsi di lettura non ammessi dopo la risoluzione: {}",
                refused.join(", ")
            ),
        );
    } else if missing > 0 {
        board.set(
            FileCheckName::ReadPaths,
            true,
            Some(format!("{missing} percorsi di lettura assenti: saltati")),
        );
    } else {
        board.pass(FileCheckName::ReadPaths);
    }
    refs
}

fn read_header(path: &str) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    File::open(path)?
        .take(HEADER_READ_BYTES)
        .read_to_end(&mut bytes)?;
    Ok(bytes)
}

fn sha256_file(path: &str) -> io::Result<String> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 64 * 1024];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect())
}

fn field<const N: usize>(bytes: &[u8], at: usize) -> Result<[u8; N], FormatError> {
    at.checked_add(N)
        .and_then(|end| bytes.get(at..end))
        .and_then(|slice| slice.try_into().ok())
        .ok_or(FormatError::Truncated)
}

fn u16_at(bytes: &[u8], at: usize) -> Result<u16, FormatError> {
    field(bytes, at).map(u16::from_le_bytes)
}

fn u32_at(bytes: &[u8], at: usize) -> Result<u32, FormatError> {
    field(bytes, at).map(u32::from_le_bytes)
}

fn usize_at(bytes: &[u8], at: usize) -> Result<usize, FormatError> {
    let value = field(bytes, at).map(u64::from_le_bytes)?;
    usize::try_from(value).map_err(|_| FormatError::Truncated)
}

/// L'interprete dinamico (`PT_INTERP`) di un ELF a 64 bit little-endian per
/// x86_64; `None` per un binario statico (P22). Parser scritto a mano sui
/// primi byte del file.
pub fn elf_interp(bytes: &[u8]) -> Result<Option<String>, FormatError> {
    if !bytes.starts_with(b"\x7fELF") {
        return Err(FormatError::NotElf);
    }
    if bytes.len() < ELF_HEADER_BYTES {
        return Err(FormatError::Truncated);
    }
    if bytes[4] != ELF_CLASS_64 {
        return Err(FormatError::Class);
    }
    if bytes[5] != ELF_DATA_LE {
        return Err(FormatError::Endian);
    }
    if !matches!(u16_at(bytes, 16)?, ET_EXEC | ET_DYN) {
        return Err(FormatError::Kind);
    }
    if u16_at(bytes, 18)? != EM_X86_64 {
        return Err(FormatError::Machine);
    }
    let table = usize_at(bytes, 32)?;
    let entry = usize::from(u16_at(bytes, 54)?);
    let count = usize::from(u16_at(bytes, 56)?);
    if count > 0 && entry < ELF_PHDR_BYTES {
        return Err(FormatError::Truncated);
    }
    let mut found = None;
    for index in 0..count {
        let start = index
            .checked_mul(entry)
            .and_then(|offset| offset.checked_add(table))
            .ok_or(FormatError::Truncated)?;
        if u32_at(bytes, start)? != PT_INTERP {
            continue;
        }
        if found.is_some() {
            return Err(FormatError::Interp);
        }
        let offset = usize_at(bytes, start + 8)?;
        let size = usize_at(bytes, start + 32)?;
        if size > MAX_PATH_BYTES + 1 {
            return Err(FormatError::Interp);
        }
        let raw = offset
            .checked_add(size)
            .and_then(|end| bytes.get(offset..end))
            .ok_or(FormatError::Truncated)?;
        let Some((0, text)) = raw.split_last() else {
            return Err(FormatError::Interp);
        };
        let text = std::str::from_utf8(text).map_err(|_| FormatError::Interp)?;
        if !normal_abs_path(text) {
            return Err(FormatError::Interp);
        }
        found = Some(text.to_string());
    }
    Ok(found)
}

/// La riga `#!` (P22): `None` se il contenuto non comincia con `#!`;
/// altrimenti l'interprete assoluto normalizzato e al più un argomento (il
/// resto della riga senza spazi ai bordi, come fa il kernel). La riga sta
/// in 256 byte; `env` non è ammesso.
pub fn shebang(bytes: &[u8]) -> Result<Option<(String, Option<String>)>, FormatError> {
    let Some(rest) = bytes.strip_prefix(b"#!") else {
        return Ok(None);
    };
    let window = &bytes[..bytes.len().min(SHEBANG_MAX_BYTES + 1)];
    let line = match window.iter().position(|byte| *byte == b'\n') {
        Some(end) => &bytes[2..end],
        None if bytes.len() <= SHEBANG_MAX_BYTES => rest,
        None => return Err(FormatError::ShebangLine),
    };
    let line = std::str::from_utf8(line).map_err(|_| FormatError::ShebangLine)?;
    if line.contains('\0') {
        return Err(FormatError::ShebangLine);
    }
    let blank: &[char] = &[' ', '\t'];
    let line = line.trim_matches(blank);
    let (interpreter, arg) = match line.find(blank) {
        Some(at) => (&line[..at], line[at..].trim_matches(blank)),
        None => (line, ""),
    };
    if !normal_abs_path(interpreter) || interpreter == "/" {
        return Err(FormatError::ShebangInterpreter);
    }
    if Path::new(interpreter)
        .file_name()
        .and_then(|name| name.to_str())
        == Some("env")
    {
        return Err(FormatError::Env);
    }
    let arg = (!arg.is_empty()).then(|| arg.to_string());
    Ok(Some((interpreter.to_string(), arg)))
}

#[cfg(test)]
#[path = "program_tests.rs"]
mod script_program;
