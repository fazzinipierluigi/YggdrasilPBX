//! Test unitari dei controlli sul file: formato (ELF, `#!`) e casi negativi
//! con file temporanei, passando radici e cartelle di prova alla funzione
//! interna. I file temporanei stanno sotto `target/tmp` del checkout (mai
//! sotto `/tmp`, che è scrivibile da tutti e farebbe fallire gli antenati).

use super::*;
use std::fs;
use std::io::Write;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use yggdrasil_heimdall::exec_rules::{FORBIDDEN_READ_DIRS, LOADER_DIRS, PROGRAM_DIRS};
use yggdrasil_wire::scripts::{ExecGrant, FileCheckName};

const ELF_HEADER: usize = 64;
const PHDR: usize = 56;

/// Un ELF minimo a 64 bit, little-endian, x86_64, con un solo segmento:
/// `PT_INTERP` verso `interp` se c'è, altrimenti `PT_LOAD` (statico).
fn elf(interp: Option<&[u8]>) -> Vec<u8> {
    let mut b = vec![0u8; ELF_HEADER + PHDR];
    b[..4].copy_from_slice(b"\x7fELF");
    b[4] = 2;
    b[5] = 1;
    b[6] = 1;
    b[16..18].copy_from_slice(&2u16.to_le_bytes());
    b[18..20].copy_from_slice(&62u16.to_le_bytes());
    b[32..40].copy_from_slice(&(ELF_HEADER as u64).to_le_bytes());
    b[54..56].copy_from_slice(&(PHDR as u16).to_le_bytes());
    b[56..58].copy_from_slice(&1u16.to_le_bytes());
    let ph = ELF_HEADER;
    match interp {
        Some(text) => {
            b[ph..ph + 4].copy_from_slice(&3u32.to_le_bytes());
            let offset = b.len() as u64;
            b[ph + 8..ph + 16].copy_from_slice(&offset.to_le_bytes());
            b[ph + 32..ph + 40].copy_from_slice(&(text.len() as u64).to_le_bytes());
            b.extend_from_slice(text);
        }
        None => b[ph..ph + 4].copy_from_slice(&1u32.to_le_bytes()),
    }
    b
}

#[test]
fn elf_parsing() {
    assert_eq!(elf_interp(&elf(None)), Ok(None));
    let dynamic = elf(Some(b"/lib64/ld-linux-x86-64.so.2\0"));
    assert_eq!(
        elf_interp(&dynamic),
        Ok(Some("/lib64/ld-linux-x86-64.so.2".to_string()))
    );
    let mut bits32 = dynamic.clone();
    bits32[4] = 1;
    assert!(elf_interp(&bits32).is_err());
    let mut big_endian = dynamic.clone();
    big_endian[5] = 2;
    assert!(elf_interp(&big_endian).is_err());
    let mut arm = dynamic.clone();
    arm[18..20].copy_from_slice(&183u16.to_le_bytes());
    assert!(elf_interp(&arm).is_err());
    assert!(elf_interp(&dynamic[..40]).is_err());
    assert!(elf_interp(&dynamic[..ELF_HEADER + 20]).is_err());
    assert!(elf_interp(&elf(Some(b"/lib64/ld-linux-x86-64.so.2"))).is_err());
    assert!(elf_interp(&elf(Some(b"ld.so\0"))).is_err());
    assert!(elf_interp(&elf(Some(b"/lib/../tmp/x\0"))).is_err());
    assert!(elf_interp(b"#!/bin/sh\n").is_err());
}

#[test]
fn shebang_parsing() {
    assert_eq!(shebang(b"\x7fELF"), Ok(None));
    assert_eq!(
        shebang(b"#!/bin/sh\necho\n"),
        Ok(Some(("/bin/sh".to_string(), None)))
    );
    assert_eq!(
        shebang(b"#! /usr/bin/python3  -E -s \n"),
        Ok(Some((
            "/usr/bin/python3".to_string(),
            Some("-E -s".to_string())
        )))
    );
    assert_eq!(
        shebang(b"#!/bin/sh"),
        Ok(Some(("/bin/sh".to_string(), None)))
    );
    assert!(shebang(b"#!sh\n").is_err());
    assert!(shebang(b"#!\n").is_err());
    assert!(shebang(b"#!/bin/../tmp/sh\n").is_err());
    let mut long = b"#!/bin/sh ".to_vec();
    long.extend(std::iter::repeat_n(b'x', 300));
    long.push(b'\n');
    assert!(shebang(&long).is_err());
}

#[test]
fn env_shebang_rejected() {
    assert!(shebang(b"#!/usr/bin/env python3\n").is_err());
    assert!(shebang(b"#! /bin/env sh\n").is_err());
    assert!(shebang(b"#!/usr/bin/env\n").is_err());
}

struct Sandbox {
    dir: tempfile::TempDir,
}

impl Sandbox {
    fn new() -> Self {
        let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/tmp");
        fs::create_dir_all(&base).expect("target/tmp");
        let base = fs::canonicalize(base).expect("target/tmp canonico");
        let dir = tempfile::tempdir_in(base).expect("cartella temporanea");
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o755)).expect("modo");
        Self { dir }
    }

    fn path(&self) -> &Path {
        self.dir.path()
    }

    fn text(&self) -> String {
        self.path().display().to_string()
    }

    fn file(&self, name: &str, body: &[u8], mode: u32) -> PathBuf {
        let path = self.path().join(name);
        let mut file = fs::File::create(&path).expect("file");
        file.write_all(body).expect("scrittura");
        fs::set_permissions(&path, fs::Permissions::from_mode(mode)).expect("modo");
        path
    }

    /// Cartelle dei programmi di sistema più la cartella temporanea.
    fn program_dirs(&self) -> Vec<String> {
        let mut dirs: Vec<String> = PROGRAM_DIRS.iter().map(|d| d.to_string()).collect();
        dirs.push(self.text());
        dirs
    }
}

fn my_uid() -> u32 {
    rustix::process::getuid().as_raw()
}

fn grant(path: &Path) -> ExecGrant {
    ExecGrant {
        name: "prova".to_string(),
        path: path.display().to_string(),
        args: Vec::new(),
        read_paths: Vec::new(),
        reason: "prova".to_string(),
    }
}

fn check(inspection: &Inspection, name: FileCheckName) -> bool {
    inspection
        .checks
        .iter()
        .find(|c| c.name == name)
        .map(|c| c.ok)
        .expect("controllo presente")
}

fn failed(inspection: &Inspection) -> Vec<FileCheckName> {
    inspection
        .checks
        .iter()
        .filter(|c| !c.ok)
        .map(|c| c.name)
        .collect()
}

fn system(dirs: &[String], owner_uid: u32) -> Inspection {
    let dirs: Vec<&str> = dirs.iter().map(String::as_str).collect();
    inspect_with_roots(
        &grant(Path::new("/nonexistent")),
        false,
        &Roots {
            owner_uid,
            program_dirs: &dirs,
            loader_dirs: LOADER_DIRS,
            forbidden_read_dirs: FORBIDDEN_READ_DIRS,
        },
    )
}

fn inspect(request: &ExecGrant, dirs: &[String], owner_uid: u32, forbidden: &[&str]) -> Inspection {
    let dirs: Vec<&str> = dirs.iter().map(String::as_str).collect();
    inspect_with_roots(
        request,
        false,
        &Roots {
            owner_uid,
            program_dirs: &dirs,
            loader_dirs: LOADER_DIRS,
            forbidden_read_dirs: forbidden,
        },
    )
}

#[test]
fn test_roots_accept_a_clean_temporary_script() {
    // Controllo del banco di prova: con il proprietario dei test come
    // «root» e la cartella temporanea fra quelle ammesse tutto è verde,
    // così i casi negativi qui sotto falliscono per il motivo che dicono.
    let sandbox = Sandbox::new();
    let program = sandbox.file("prog", b"#!/bin/sh\necho ok\n", 0o755);
    let inspection = inspect(
        &grant(&program),
        &sandbox.program_dirs(),
        my_uid(),
        FORBIDDEN_READ_DIRS,
    );
    assert_eq!(failed(&inspection), Vec::<FileCheckName>::new());
    let plan = inspection.plan.expect("piano");
    assert_eq!(plan.argv0, "/bin/sh");
    assert_eq!(
        plan.script.map(|s| s.path),
        Some(program.display().to_string())
    );
    // La sola cartella di prova vuota non ammette nulla.
    assert!(!check(&system(&[], 0), FileCheckName::AllowedDir));
}

#[test]
fn not_root_owned_fails() {
    let sandbox = Sandbox::new();
    let program = sandbox.file("prog", b"#!/bin/sh\necho ok\n", 0o755);
    let inspection = inspect(
        &grant(&program),
        &sandbox.program_dirs(),
        0,
        FORBIDDEN_READ_DIRS,
    );
    assert!(check(&inspection, FileCheckName::AllowedDir));
    assert!(check(&inspection, FileCheckName::RegularFile));
    assert!(!check(&inspection, FileCheckName::OwnerRoot));
    assert!(inspection.plan.is_none());
}

#[test]
fn file_writable_by_group_fails() {
    let sandbox = Sandbox::new();
    let program = sandbox.file("prog", b"#!/bin/sh\necho ok\n", 0o775);
    let inspection = inspect(
        &grant(&program),
        &sandbox.program_dirs(),
        my_uid(),
        FORBIDDEN_READ_DIRS,
    );
    assert_eq!(failed(&inspection), vec![FileCheckName::NotWritable]);
}

#[test]
fn symlink_out_of_allowed_dirs_fails() {
    let sandbox = Sandbox::new();
    let link = sandbox.path().join("fuori");
    symlink("/tmp", &link).expect("collegamento");
    let inspection = inspect(
        &grant(&link),
        &sandbox.program_dirs(),
        my_uid(),
        FORBIDDEN_READ_DIRS,
    );
    assert!(!check(&inspection, FileCheckName::AllowedDir));
    assert!(inspection.plan.is_none());
    // Lo stesso con un file vero fuori dalle cartelle ammesse.
    let other = Sandbox::new();
    let target = other.file("prog", b"#!/bin/sh\n", 0o755);
    let link = sandbox.path().join("fuori2");
    symlink(&target, &link).expect("collegamento");
    let inspection = inspect(
        &grant(&link),
        &sandbox.program_dirs(),
        my_uid(),
        FORBIDDEN_READ_DIRS,
    );
    assert_eq!(failed(&inspection), vec![FileCheckName::AllowedDir]);
}

/// Un programma in `sandbox/sub/prog` con `sub` nel modo dato.
fn program_under_dir_with_mode(sandbox: &Sandbox, mode: u32) -> PathBuf {
    let sub = sandbox.path().join("sub");
    fs::create_dir(&sub).expect("cartella");
    fs::set_permissions(&sub, fs::Permissions::from_mode(mode)).expect("modo");
    let program = sub.join("prog");
    fs::write(&program, b"#!/bin/sh\necho ok\n").expect("file");
    fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).expect("modo");
    program
}

#[test]
fn group_writable_ancestor_ok() {
    // Antenati scrivibili dal gruppo ammessi (§16.3; `/usr/local` 2775
    // root:staff su Debian): solo la scrittura per altri è rifiutata.
    let sandbox = Sandbox::new();
    let program = program_under_dir_with_mode(&sandbox, 0o775);
    let inspection = inspect(
        &grant(&program),
        &sandbox.program_dirs(),
        my_uid(),
        FORBIDDEN_READ_DIRS,
    );
    assert_eq!(failed(&inspection), Vec::<FileCheckName>::new());
}

#[test]
fn others_writable_ancestor_fails() {
    let sandbox = Sandbox::new();
    let program = program_under_dir_with_mode(&sandbox, 0o757);
    let inspection = inspect(
        &grant(&program),
        &sandbox.program_dirs(),
        my_uid(),
        FORBIDDEN_READ_DIRS,
    );
    assert_eq!(failed(&inspection), vec![FileCheckName::Ancestors]);
}

#[test]
fn non_root_symlink_in_path_rejected() {
    // Il collegamento è dell'utente dei test, il bersaglio è di root in una
    // cartella ammessa: la risoluzione si ferma al collegamento, rosso in
    // `allowed_dir`; il resto resta «non verificabile».
    let sandbox = Sandbox::new();
    let link = sandbox.path().join("eco");
    symlink("/usr/bin/echo", &link).expect("collegamento");
    let inspection = inspect(
        &grant(&link),
        &sandbox.program_dirs(),
        0,
        FORBIDDEN_READ_DIRS,
    );
    assert_foreign_link(&inspection);
    let dirs = sandbox.program_dirs();
    let dirs: Vec<&str> = dirs.iter().map(String::as_str).collect();
    let roots = Roots {
        owner_uid: 0,
        program_dirs: &dirs,
        loader_dirs: LOADER_DIRS,
        forbidden_read_dirs: FORBIDDEN_READ_DIRS,
    };
    assert_eq!(
        verify_with_roots(&grant(&link), &roots),
        Err(FileCheckName::AllowedDir)
    );
    // Lo stesso collegamento in una cartella intermedia del percorso.
    let dir_link = sandbox.path().join("bin");
    symlink("/usr/bin", &dir_link).expect("collegamento");
    let inspection = inspect(
        &grant(&dir_link.join("echo")),
        &sandbox.program_dirs(),
        0,
        FORBIDDEN_READ_DIRS,
    );
    assert_foreign_link(&inspection);
}

/// `allowed_dir` rosso per un collegamento non di root, niente piano.
fn assert_foreign_link(inspection: &Inspection) {
    let first = inspection
        .checks
        .iter()
        .find(|c| !c.ok)
        .expect("un controllo rosso");
    assert_eq!(first.name, FileCheckName::AllowedDir);
    assert!(
        first
            .detail
            .as_deref()
            .is_some_and(|d| d.contains("collegamento")),
        "{first:?}"
    );
    assert!(inspection.plan.is_none());
}

#[test]
fn unresolvable_path_is_not_green() {
    let sandbox = Sandbox::new();
    let dangling = sandbox.path().join("pendente");
    symlink("/tmp/yggdrasil-file-che-non-esiste", &dangling).expect("collegamento");
    let missing = sandbox.path().join("manca");
    for path in [dangling, missing] {
        let inspection = inspect(
            &grant(&path),
            &sandbox.program_dirs(),
            my_uid(),
            FORBIDDEN_READ_DIRS,
        );
        assert!(!check(&inspection, FileCheckName::AllowedDir), "{path:?}");
        assert!(!check(&inspection, FileCheckName::RegularFile), "{path:?}");
        assert!(inspection.plan.is_none());
    }
}

#[test]
fn script_interpreter_must_be_elf() {
    let sandbox = Sandbox::new();
    let inner = sandbox.file("inner", b"#!/bin/sh\necho ok\n", 0o755);
    let outer = sandbox.file(
        "outer",
        format!("#!{}\n", inner.display()).as_bytes(),
        0o755,
    );
    let inspection = inspect(
        &grant(&outer),
        &sandbox.program_dirs(),
        my_uid(),
        FORBIDDEN_READ_DIRS,
    );
    assert_interpreter_fails(&inspection);
    // Un interprete chiamato `env` dopo la risoluzione è rifiutato anche
    // se la riga `#!` non lo nomina.
    let env_link = sandbox.path().join("shell");
    symlink("/usr/bin/env", &env_link).expect("collegamento");
    let via_env = sandbox.file(
        "via-env",
        format!("#!{}\n", env_link.display()).as_bytes(),
        0o755,
    );
    let inspection = inspect(
        &grant(&via_env),
        &sandbox.program_dirs(),
        my_uid(),
        FORBIDDEN_READ_DIRS,
    );
    assert_interpreter_fails(&inspection);
}

/// Il primo controllo rosso è l'interprete; il caricatore che ne dipende
/// resta rosso («non verificabile»), nient'altro.
fn assert_interpreter_fails(inspection: &Inspection) {
    assert_eq!(
        failed(inspection),
        vec![FileCheckName::Interpreter, FileCheckName::Loader]
    );
    assert!(inspection.plan.is_none());
}

#[test]
fn not_a_program_fails_format() {
    let sandbox = Sandbox::new();
    let program = sandbox.file("dati", b"solo testo\n", 0o755);
    let inspection = inspect(
        &grant(&program),
        &sandbox.program_dirs(),
        my_uid(),
        FORBIDDEN_READ_DIRS,
    );
    assert!(!check(&inspection, FileCheckName::Format));
    assert!(inspection.plan.is_none());
}

#[test]
fn read_path_symlink_to_forbidden_fails() {
    let sandbox = Sandbox::new();
    let forbidden = sandbox.path().join("vietata");
    fs::create_dir(&forbidden).expect("cartella");
    let allowed = sandbox.path().join("dati");
    fs::create_dir(&allowed).expect("cartella");
    let link = sandbox.path().join("collegamento");
    symlink(&forbidden, &link).expect("collegamento");
    let forbidden_text = forbidden.display().to_string();
    // Solo la cartella vietata simulata: la cartella temporanea sta sotto
    // `/home`, che fra quelle vere è vietata.
    let forbidden_dirs = [forbidden_text.as_str()];
    let mut request = grant(Path::new("/usr/bin/echo"));
    request.read_paths = vec![allowed.display().to_string()];
    let inspection = inspect(&request, &sandbox.program_dirs(), 0, &forbidden_dirs);
    assert_eq!(failed(&inspection), Vec::<FileCheckName>::new());
    let plan = inspection.plan.expect("piano");
    assert_eq!(plan.read_paths.len(), 1);
    assert_eq!(plan.read_paths[0].path, allowed.display().to_string());
    // Un percorso che non esiste si salta, non è un errore (P5).
    request.read_paths = vec![sandbox.path().join("manca").display().to_string()];
    let inspection = inspect(&request, &sandbox.program_dirs(), 0, &forbidden_dirs);
    assert_eq!(inspection.plan.expect("piano").read_paths, Vec::new());
    request.read_paths = vec![allowed.display().to_string(), link.display().to_string()];
    let inspection = inspect(&request, &sandbox.program_dirs(), 0, &forbidden_dirs);
    assert_eq!(failed(&inspection), vec![FileCheckName::ReadPaths]);
    assert!(inspection.plan.is_none());
}

#[test]
fn forbidden_read_path_skipped_at_execution() {
    let sandbox = Sandbox::new();
    let forbidden = sandbox.path().join("vietata");
    fs::create_dir(&forbidden).expect("cartella");
    let allowed = sandbox.path().join("dati");
    fs::create_dir(&allowed).expect("cartella");
    let link = sandbox.path().join("collegamento");
    symlink(&forbidden, &link).expect("collegamento");
    let forbidden_text = forbidden.display().to_string();
    let forbidden_dirs = [forbidden_text.as_str()];
    let dirs = sandbox.program_dirs();
    let dirs: Vec<&str> = dirs.iter().map(String::as_str).collect();
    let roots = Roots {
        owner_uid: my_uid(),
        program_dirs: &dirs,
        loader_dirs: LOADER_DIRS,
        forbidden_read_dirs: &forbidden_dirs,
    };
    let mut request = grant(Path::new("/usr/bin/echo"));
    request.read_paths = vec![link.display().to_string(), allowed.display().to_string()];
    // In approvazione resta rosso.
    let inspection = inspect_with_roots(&request, true, &roots);
    assert_eq!(failed(&inspection), vec![FileCheckName::ReadPaths]);
    // In esecuzione si salta: nessun `exec_missing`.
    let plan = verify_with_roots(&request, &roots).expect("piano");
    let paths: Vec<String> = plan.read_paths.into_iter().map(|r| r.path).collect();
    assert_eq!(paths, vec![allowed.display().to_string()]);
}

#[test]
fn verify_skips_hashes() {
    let sandbox = Sandbox::new();
    let program = sandbox.file("grande", b"#!/bin/sh\necho ok\n", 0o755);
    // 64 MiB sparsi: leggerli tutti per l'impronta richiede ben più di 50 ms.
    fs::OpenOptions::new()
        .write(true)
        .open(&program)
        .and_then(|f| f.set_len(64 << 20))
        .expect("dimensione");
    let dirs = sandbox.program_dirs();
    let dirs: Vec<&str> = dirs.iter().map(String::as_str).collect();
    let roots = Roots {
        owner_uid: my_uid(),
        program_dirs: &dirs,
        loader_dirs: LOADER_DIRS,
        forbidden_read_dirs: FORBIDDEN_READ_DIRS,
    };
    let started = Instant::now();
    let plan = verify_with_roots(&grant(&program), &roots);
    let took = started.elapsed();
    assert!(plan.is_ok(), "{plan:?}");
    assert!(took < Duration::from_millis(50), "{took:?}");
    // Con le impronte il file si legge tutto.
    let inspection = inspect_with_roots(&grant(&program), true, &roots);
    let facts = inspection.facts.expect("dati dell'approvazione");
    assert_eq!(facts.size, 64 << 20);
}
