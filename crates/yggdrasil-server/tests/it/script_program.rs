//! Controlli sul file del programma di una richiesta `exec` (Fase 5, pezzo
//! 4b, piano P3-P6, P22) sui programmi di sistema, che sono di root in
//! cartelle di root. I casi negativi con file temporanei stanno nei test
//! unitari di `scripts::program` (modulo `script_program`), che passano
//! radici e cartelle di prova alla funzione interna.

use yggdrasil_heimdall::exec_rules::{LOADER_DIRS, under};
use yggdrasil_server::scripts::program::{inspect_program, verify_program};
use yggdrasil_wire::scripts::{ExecGrant, FileCheckName};

const ALL_CHECKS: [FileCheckName; 9] = [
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

fn grant(path: &str) -> ExecGrant {
    ExecGrant {
        name: "prova".to_string(),
        path: path.to_string(),
        args: Vec::new(),
        read_paths: Vec::new(),
        reason: "prova".to_string(),
    }
}

fn is_sha256(text: &str) -> bool {
    text.len() == 64 && text.bytes().all(|b| b.is_ascii_hexdigit())
}

fn under_loader_dirs(path: &str) -> bool {
    LOADER_DIRS.iter().any(|dir| under(dir, path))
}

#[tokio::test]
async fn system_echo_passes_all_checks() {
    let inspection = inspect_program(&grant("/usr/bin/echo"), true).await;
    let names: Vec<_> = inspection.checks.iter().map(|c| c.name).collect();
    assert_eq!(names, ALL_CHECKS);
    for check in &inspection.checks {
        assert!(check.ok, "{check:?}");
    }
    let plan = inspection.plan.expect("piano");
    assert_eq!(plan.argv0, "/usr/bin/echo");
    assert!(plan.interpreter.is_none());
    assert!(plan.script.is_none());
    let loader = plan.loader.expect("caricatore");
    assert!(under_loader_dirs(&loader.path), "{}", loader.path);
    let facts = inspection.facts.expect("dati dell'approvazione");
    assert!(is_sha256(&facts.sha256_at_approval));
    assert_eq!(facts.owner_uid, 0);
    assert!(facts.size > 0);
    assert_eq!(facts.mode & 0o022, 0);
    assert!(facts.interpreter.is_none());
    let loader = facts.loader.expect("caricatore nel record");
    assert!(is_sha256(&loader.sha256_at_approval));
    assert!(under_loader_dirs(&loader.canonical_path));
}

#[tokio::test]
async fn shell_script_resolves_interpreter() {
    let inspection = inspect_program(&grant("/usr/bin/ldd"), true).await;
    for check in &inspection.checks {
        assert!(check.ok, "{check:?}");
    }
    let plan = inspection.plan.expect("piano");
    assert_eq!(plan.argv0, "/bin/bash");
    let (interpreter, arg) = plan.interpreter.expect("interprete");
    assert!(arg.is_none());
    assert_eq!(plan.exec, interpreter);
    let script = plan.script.expect("script");
    assert!(script.path.ends_with("/ldd"), "{}", script.path);
    let loader = plan.loader.expect("caricatore dell'interprete");
    assert!(under_loader_dirs(&loader.path));
    let facts = inspection.facts.expect("dati dell'approvazione");
    let recorded = facts.interpreter.expect("interprete nel record");
    assert_eq!(recorded.written_path, "/bin/bash");
    assert!(is_sha256(&recorded.sha256_at_approval));
    assert!(facts.loader.is_some());
}

#[tokio::test]
async fn missing_file_fails_regular_file() {
    let request = grant("/usr/bin/yggdrasil-programma-che-non-esiste");
    assert_eq!(
        verify_program(&request).await,
        Err(FileCheckName::RegularFile)
    );
    let inspection = inspect_program(&request, true).await;
    assert_eq!(inspection.checks.len(), ALL_CHECKS.len());
    // Un file che non si risolve non ha una cartella ammessa verde.
    assert!(
        inspection
            .checks
            .iter()
            .all(|check| !check.ok || check.name == FileCheckName::ReadPaths)
    );
    assert!(inspection.plan.is_none());
    assert!(inspection.facts.is_none());
}

#[tokio::test]
async fn verify_without_hashes_gives_the_same_plan() {
    let request = grant("/usr/bin/echo");
    let plan = verify_program(&request).await.expect("piano");
    let inspected = inspect_program(&request, false).await;
    assert!(inspected.facts.is_none());
    assert_eq!(Some(plan), inspected.plan);
}
