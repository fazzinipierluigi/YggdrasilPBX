use std::os::unix::fs::PermissionsExt;
use yggdrasil_tools::{generate_key_pair, public_key_base64, sign_tarball, verify_tarball};

/// Un `.tar.gz` minimo con un solo file.
fn write_sample_tarball(path: &std::path::Path) {
    let file = std::fs::File::create(path).unwrap();
    let encoder = flate2::write::GzEncoder::new(file, flate2::Compression::default());
    let mut builder = tar::Builder::new(encoder);
    let content = b"contenuto di prova";
    let mut header = tar::Header::new_gnu();
    header.set_size(content.len() as u64);
    header.set_cksum();
    builder
        .append_data(&mut header, "marker.txt", &content[..])
        .unwrap();
    builder.into_inner().unwrap().finish().unwrap();
}

#[test]
fn signed_tarball_verifies_with_the_matching_public_key() {
    let dir = tempfile::tempdir().unwrap();
    let private = dir.path().join("chiave.priv");
    let public = dir.path().join("chiave.pub");
    let tarball = dir.path().join("artefatto.tar.gz");
    generate_key_pair(&private, &public).unwrap();
    write_sample_tarball(&tarball);

    sign_tarball(&private, &tarball).unwrap();

    verify_tarball(&public, &tarball).unwrap();
}

#[test]
fn signed_tarball_is_rejected_with_another_public_key() {
    let dir = tempfile::tempdir().unwrap();
    let private = dir.path().join("chiave.priv");
    let public = dir.path().join("chiave.pub");
    let other_private = dir.path().join("altra.priv");
    let other_public = dir.path().join("altra.pub");
    let tarball = dir.path().join("artefatto.tar.gz");
    generate_key_pair(&private, &public).unwrap();
    generate_key_pair(&other_private, &other_public).unwrap();
    write_sample_tarball(&tarball);
    sign_tarball(&private, &tarball).unwrap();

    assert!(verify_tarball(&other_public, &tarball).is_err());
}

#[test]
fn unsigned_tarball_is_rejected() {
    let dir = tempfile::tempdir().unwrap();
    let private = dir.path().join("chiave.priv");
    let public = dir.path().join("chiave.pub");
    let tarball = dir.path().join("artefatto.tar.gz");
    generate_key_pair(&private, &public).unwrap();
    write_sample_tarball(&tarball);

    assert!(verify_tarball(&public, &tarball).is_err());
}

#[test]
fn signed_tarball_still_extracts() {
    let dir = tempfile::tempdir().unwrap();
    let private = dir.path().join("chiave.priv");
    let public = dir.path().join("chiave.pub");
    let tarball = dir.path().join("artefatto.tar.gz");
    generate_key_pair(&private, &public).unwrap();
    write_sample_tarball(&tarball);
    sign_tarball(&private, &tarball).unwrap();

    let out = dir.path().join("estratto");
    std::fs::create_dir(&out).unwrap();
    let gz = flate2::read::GzDecoder::new(std::fs::File::open(&tarball).unwrap());
    tar::Archive::new(gz).unpack(&out).unwrap();

    assert_eq!(
        std::fs::read_to_string(out.join("marker.txt")).unwrap(),
        "contenuto di prova"
    );
}

#[test]
fn key_pair_files_have_expected_shape_and_permissions() {
    use base64::Engine;
    let dir = tempfile::tempdir().unwrap();
    let private = dir.path().join("chiave.priv");
    let public = dir.path().join("chiave.pub");

    let printed = generate_key_pair(&private, &public).unwrap();

    assert_eq!(std::fs::read(&private).unwrap().len(), 32);
    let public_bytes = std::fs::read(&public).unwrap();
    assert_eq!(public_bytes.len(), 32);
    // Stesso formato che `platform_config.public_keys` decodifica: base64
    // standard di 32 byte.
    let decoded = base64::engine::general_purpose::STANDARD
        .decode(&printed)
        .unwrap();
    assert_eq!(decoded, public_bytes);
    let mode = std::fs::metadata(&private).unwrap().permissions().mode();
    assert_eq!(
        mode & 0o077,
        0,
        "la chiave privata deve essere leggibile solo dal proprietario, mode={mode:o}"
    );
}

#[test]
fn key_generation_refuses_to_overwrite_existing_files() {
    let dir = tempfile::tempdir().unwrap();
    let private = dir.path().join("chiave.priv");
    let public = dir.path().join("chiave.pub");
    generate_key_pair(&private, &public).unwrap();
    let original = std::fs::read(&private).unwrap();

    assert!(generate_key_pair(&private, &public).is_err());

    assert_eq!(std::fs::read(&private).unwrap(), original);
}

#[test]
fn failed_key_generation_leaves_no_orphan_private_key() {
    let dir = tempfile::tempdir().unwrap();
    let private = dir.path().join("chiave.priv");
    let public = dir.path().join("inesistente").join("chiave.pub");

    assert!(generate_key_pair(&private, &public).is_err());

    assert!(!private.exists(), "la privata orfana deve essere rimossa");
}

#[test]
fn key_generation_with_same_path_for_both_keys_leaves_no_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("chiave");

    assert!(generate_key_pair(&path, &path).is_err());

    assert!(!path.exists());
}

#[test]
fn signing_keeps_the_permissions_of_the_original_tarball() {
    let dir = tempfile::tempdir().unwrap();
    let private = dir.path().join("chiave.priv");
    let public = dir.path().join("chiave.pub");
    let tarball = dir.path().join("artefatto.tar.gz");
    generate_key_pair(&private, &public).unwrap();
    write_sample_tarball(&tarball);
    std::fs::set_permissions(&tarball, std::fs::Permissions::from_mode(0o640)).unwrap();

    sign_tarball(&private, &tarball).unwrap();

    let mode = std::fs::metadata(&tarball).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o640);
}

#[test]
fn failed_signing_leaves_original_and_no_temporary_file() {
    let dir = tempfile::tempdir().unwrap();
    let private = dir.path().join("chiave.priv");
    let public = dir.path().join("chiave.pub");
    let tarball = dir.path().join("artefatto.tar.gz");
    generate_key_pair(&private, &public).unwrap();
    // zipsign non valida il contenuto: per far fallire la copia l'ingresso
    // è una directory (aperta con successo, ma non leggibile).
    std::fs::create_dir(&tarball).unwrap();

    assert!(sign_tarball(&private, &tarball).is_err());

    assert!(tarball.is_dir());
    let leftovers: Vec<_> = std::fs::read_dir(dir.path())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| n.ends_with(".signing.tmp"))
        .collect();
    assert!(leftovers.is_empty(), "residui: {leftovers:?}");
}

#[test]
fn signing_with_wrong_length_private_key_fails_and_keeps_original() {
    let dir = tempfile::tempdir().unwrap();
    let private = dir.path().join("chiave.priv");
    let tarball = dir.path().join("artefatto.tar.gz");
    std::fs::write(&private, b"corta").unwrap();
    write_sample_tarball(&tarball);
    let original = std::fs::read(&tarball).unwrap();

    assert!(sign_tarball(&private, &tarball).is_err());

    assert_eq!(std::fs::read(&tarball).unwrap(), original);
    assert!(!dir.path().join("artefatto.tar.gz.signing.tmp").exists());
}

#[test]
fn derived_public_key_matches_the_generated_one() {
    let dir = tempfile::tempdir().unwrap();
    let private = dir.path().join("chiave.priv");
    let public = dir.path().join("chiave.pub");
    let printed = generate_key_pair(&private, &public).unwrap();

    assert_eq!(public_key_base64(&private).unwrap(), printed);
}

#[test]
fn deriving_the_public_key_does_not_touch_the_private_file() {
    let dir = tempfile::tempdir().unwrap();
    let private = dir.path().join("chiave.priv");
    let public = dir.path().join("chiave.pub");
    generate_key_pair(&private, &public).unwrap();
    let before = std::fs::read(&private).unwrap();

    public_key_base64(&private).unwrap();

    assert_eq!(std::fs::read(&private).unwrap(), before);
    assert_eq!(
        std::fs::read_dir(dir.path()).unwrap().count(),
        2,
        "nessun file nuovo deve comparire accanto alle chiavi"
    );
}

#[test]
fn deriving_from_a_wrong_length_private_key_fails() {
    let dir = tempfile::tempdir().unwrap();
    let private = dir.path().join("corta.priv");
    std::fs::write(&private, [0u8; 31]).unwrap();

    assert!(public_key_base64(&private).is_err());
}

#[test]
fn deriving_from_a_missing_private_key_fails() {
    let dir = tempfile::tempdir().unwrap();

    assert!(public_key_base64(&dir.path().join("assente.priv")).is_err());
}
