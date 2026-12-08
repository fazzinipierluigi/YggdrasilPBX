//! Cartella delle esportazioni della rubrica dalla TUI: cartelle `0700`
//! create dal servizio, niente collegamenti, pulizia dopo 7 giorni e con il
//! tenant che non c'è più.

use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::time::{Duration, SystemTime};
use yggdrasil_server::contacts::exports::{
    EXPORT_RETENTION, PruneReport, prepare_export_dir, prune,
};

fn mode(path: &Path) -> u32 {
    std::fs::symlink_metadata(path)
        .unwrap()
        .permissions()
        .mode()
        & 0o777
}

fn aged(path: &Path, age: Duration) {
    let file = std::fs::OpenOptions::new().write(true).open(path).unwrap();
    file.set_modified(SystemTime::now() - age).unwrap();
}

#[test]
fn the_folders_are_created_0700_by_the_service() {
    let root = tempfile::tempdir().unwrap();
    let base = root.path().join("exports");
    let dir = prepare_export_dir(&base, "acme").unwrap();
    assert_eq!(dir, base.join("acme"));
    assert_eq!(mode(&base), 0o700);
    assert_eq!(mode(&dir), 0o700);
    // Una seconda volta va bene e non cambia nulla.
    assert_eq!(prepare_export_dir(&base, "acme").unwrap(), dir);
    assert_eq!(mode(&dir), 0o700);
    // Accanto, un altro tenant.
    let beta = prepare_export_dir(&base, "beta").unwrap();
    assert_eq!(mode(&beta), 0o700);
}

#[test]
fn a_link_in_place_of_a_folder_is_refused() {
    let root = tempfile::tempdir().unwrap();
    let elsewhere = root.path().join("altrove");
    std::fs::create_dir(&elsewhere).unwrap();

    // Collegamento al posto della cartella delle esportazioni.
    let base = root.path().join("exports");
    std::os::unix::fs::symlink(&elsewhere, &base).unwrap();
    assert!(prepare_export_dir(&base, "acme").is_err());
    assert_eq!(std::fs::read_dir(&elsewhere).unwrap().count(), 0);

    // Collegamento al posto della cartella del tenant.
    let base = root.path().join("exports2");
    std::fs::create_dir(&base).unwrap();
    std::os::unix::fs::symlink(&elsewhere, base.join("acme")).unwrap();
    assert!(prepare_export_dir(&base, "acme").is_err());

    // Un file al posto della cartella del tenant.
    std::fs::write(base.join("beta"), b"x").unwrap();
    assert!(prepare_export_dir(&base, "beta").is_err());

    // Cartella madre assente: nessuna creazione ricorsiva.
    assert!(prepare_export_dir(&root.path().join("manca/exports"), "acme").is_err());
}

#[test]
fn old_files_go_after_seven_days_new_ones_stay() {
    let root = tempfile::tempdir().unwrap();
    let base = root.path().join("exports");
    let acme = prepare_export_dir(&base, "acme").unwrap();
    let (old, fresh, almost) = (
        acme.join("rubrica-vecchio.csv"),
        acme.join("rubrica-nuovo.csv"),
        acme.join("rubrica-sei-giorni.csv"),
    );
    for path in [&old, &fresh, &almost] {
        std::fs::write(path, b"Nome\n").unwrap();
    }
    aged(&old, EXPORT_RETENTION + Duration::from_secs(3600));
    aged(&almost, Duration::from_secs(6 * 24 * 3600));
    // Un collegamento vecchio non si segue: il bersaglio resta.
    let target = root.path().join("bersaglio.csv");
    std::fs::write(&target, b"x").unwrap();
    aged(&target, EXPORT_RETENTION * 2);
    std::os::unix::fs::symlink(&target, acme.join("link.csv")).unwrap();

    let live = vec!["acme".to_string()];
    let report = prune(&base, &live, SystemTime::now(), EXPORT_RETENTION).unwrap();
    assert_eq!(
        report,
        PruneReport {
            files: 1,
            tenants: 0
        }
    );
    assert!(!old.exists());
    assert!(fresh.exists());
    assert!(almost.exists());
    assert!(target.exists());
    assert_eq!(mode(&acme), 0o700);
}

#[test]
fn the_folder_of_a_deleted_tenant_goes() {
    let root = tempfile::tempdir().unwrap();
    let base = root.path().join("exports");
    let acme = prepare_export_dir(&base, "acme").unwrap();
    let gone = prepare_export_dir(&base, "andato").unwrap();
    std::fs::write(acme.join("rubrica.csv"), b"Nome\n").unwrap();
    std::fs::write(gone.join("rubrica.csv"), b"Nome\n").unwrap();
    // Un collegamento sotto la base non è una cartella di tenant: resta, e
    // il suo bersaglio non si tocca.
    let elsewhere = root.path().join("altrove");
    std::fs::create_dir(&elsewhere).unwrap();
    std::fs::write(elsewhere.join("dato.csv"), b"x").unwrap();
    std::os::unix::fs::symlink(&elsewhere, base.join("link")).unwrap();

    let live = vec!["acme".to_string(), "beta".to_string()];
    let report = prune(&base, &live, SystemTime::now(), EXPORT_RETENTION).unwrap();
    assert_eq!(
        report,
        PruneReport {
            files: 0,
            tenants: 1
        }
    );
    assert!(!gone.exists());
    assert!(acme.join("rubrica.csv").exists());
    assert!(elsewhere.join("dato.csv").exists());
}

#[test]
fn a_missing_base_is_not_an_error() {
    let root = tempfile::tempdir().unwrap();
    let report = prune(
        &root.path().join("exports"),
        &[],
        SystemTime::now(),
        EXPORT_RETENTION,
    )
    .unwrap();
    assert_eq!(report, PruneReport::default());
}
