use std::os::unix::fs::PermissionsExt;
use yggdrasil_tools::{generate_key_pair, sign_tarball, verify_tarball};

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
