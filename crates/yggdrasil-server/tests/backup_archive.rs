//! Archivio cifrato dei backup, manifesto e chiavi (senza Mongo).

use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use age::secrecy::ExposeSecret;
use yggdrasil_server::backup::archive::{
    ArchiveError, ArchiveWriter, KEYS_FILE, KeyRing, MANIFEST_MEMBER, for_each_member, verify,
};
use yggdrasil_server::backup::manifest::{BackupKind, CollectionEntry, DbEntry, FORMAT, Manifest};

const NAME: &str = "yggdrasil-20261202-023000-manuale.yggbak";

fn manifest() -> Manifest {
    Manifest {
        formato: FORMAT,
        versione: "0.1.0".into(),
        creato: jiff::Timestamp::from_second(1_796_178_600).expect("istante"),
        tipo: BackupKind::Manual,
        segreterie: true,
        databases: vec![DbEntry {
            name: "tenant_acme".into(),
            tenant: Some("acme".into()),
            migrations: vec!["tenant:3".into()],
            collections: vec![CollectionEntry {
                name: "extensions".into(),
                documents: 2,
                indexes: vec![],
            }],
        }],
        members: vec![],
    }
}

/// Dati non uniformi e poco comprimibili.
fn dati(n: usize) -> Vec<u8> {
    (0..n as u32)
        .map(|i| (i.wrapping_mul(2_654_435_761) >> 24) as u8)
        .collect()
}

fn scrivi(dir: &Path, keys: &KeyRing) -> Vec<u8> {
    let mut w = ArchiveWriter::create(dir, NAME, keys.recipient()).expect("create");
    let grande = dati(300_000);
    w.add_bytes("mongo/tenant_acme/extensions.bson", &grande)
        .expect("add_bytes");
    let src = dir.join("sorgente.wav");
    std::fs::write(&src, b"audio finto").expect("sorgente");
    w.add_file("files/sounds/acme/ciao.wav", &src)
        .expect("add_file");
    w.finish(manifest()).expect("finish");
    grande
}

fn setup() -> (tempfile::TempDir, KeyRing) {
    let dir = tempfile::tempdir().expect("tempdir");
    let keys = KeyRing::load_or_create(dir.path()).expect("keys");
    (dir, keys)
}

#[test]
fn round_trip_preserves_members_and_manifest() {
    let (dir, keys) = setup();
    let grande = scrivi(dir.path(), &keys);
    let path = dir.path().join(NAME);
    let m = verify(&path, &keys).expect("verify");
    assert_eq!(m.formato, FORMAT);
    assert_eq!(m.databases[0].tenant.as_deref(), Some("acme"));
    assert_eq!(m.members.len(), 2);
    assert_eq!(m.members[0].size, grande.len() as u64);

    let mut visti = Vec::new();
    for_each_member(&path, &keys, |nome, r| {
        let mut buf = Vec::new();
        r.read_to_end(&mut buf)?;
        visti.push((nome.to_owned(), buf));
        Ok(())
    })
    .expect("for_each_member");
    assert_eq!(visti[0].1, grande);
    assert_eq!(visti[1].1, b"audio finto");
}

#[test]
fn manifest_is_the_last_member_and_lists_every_other_member() {
    let (dir, keys) = setup();
    scrivi(dir.path(), &keys);
    let mut nomi = Vec::new();
    let mut manifest_json = Vec::new();
    for_each_member(&dir.path().join(NAME), &keys, |nome, r| {
        nomi.push(nome.to_owned());
        if nome == MANIFEST_MEMBER {
            r.read_to_end(&mut manifest_json)?;
        }
        Ok(())
    })
    .expect("lettura");
    assert_eq!(nomi.last().map(String::as_str), Some(MANIFEST_MEMBER));
    let m: Manifest = serde_json::from_slice(&manifest_json).expect("manifesto");
    let elencati: Vec<&str> = m.members.iter().map(|x| x.path.as_str()).collect();
    assert_eq!(elencati, &nomi[..nomi.len() - 1]);
}

#[test]
fn tampered_byte_is_rejected() {
    let (dir, keys) = setup();
    scrivi(dir.path(), &keys);
    let path = dir.path().join(NAME);
    let mut bytes = std::fs::read(&path).expect("lettura");
    let meta = bytes.len() / 2;
    bytes[meta] ^= 0x01;
    std::fs::write(&path, bytes).expect("scrittura");
    assert!(verify(&path, &keys).is_err());
}

#[test]
fn truncated_file_is_rejected() {
    let (dir, keys) = setup();
    scrivi(dir.path(), &keys);
    let path = dir.path().join(NAME);
    let bytes = std::fs::read(&path).expect("lettura");
    for taglio in [bytes.len() - 1, bytes.len() / 2, 40] {
        std::fs::write(&path, &bytes[..taglio]).expect("scrittura");
        let e = verify(&path, &keys).expect_err("troncato");
        assert!(
            matches!(e, ArchiveError::Truncated | ArchiveError::Corrupt { .. }),
            "taglio {taglio}: {e:?}"
        );
    }
}

#[test]
fn wrong_key_is_rejected_with_wrong_key_error() {
    let (dir, keys) = setup();
    scrivi(dir.path(), &keys);
    let altra_dir = tempfile::tempdir().expect("tempdir");
    let altre = KeyRing::load_or_create(altra_dir.path()).expect("keys");
    let e = verify(&dir.path().join(NAME), &altre).expect_err("chiave sbagliata");
    assert!(matches!(e, ArchiveError::WrongKey), "{e:?}");
}

#[test]
fn second_identity_in_keyring_still_decrypts() {
    let (dir, keys) = setup();
    scrivi(dir.path(), &keys);
    let vecchia = keys.primary_secret();
    let nuova = age::pq::Identity::generate().to_string();
    assert!(KeyRing::add_front(dir.path(), nuova.expose_secret()).expect("add_front"));
    let dopo = KeyRing::load_or_create(dir.path()).expect("keys");
    assert_eq!(dopo.primary_secret().expose_secret(), nuova.expose_secret());
    assert_ne!(
        dopo.primary_secret().expose_secret(),
        vecchia.expose_secret()
    );
    verify(&dir.path().join(NAME), &dopo).expect("la vecchia apre ancora");
    // Già presente: non si duplica.
    assert!(!KeyRing::add_front(dir.path(), nuova.expose_secret()).expect("add_front"));
    assert!(matches!(
        KeyRing::add_front(dir.path(), "non-una-chiave"),
        Err(ArchiveError::InvalidKey)
    ));
}

#[test]
fn keyring_file_is_created_0600() {
    let (dir, keys) = setup();
    let path = dir.path().join(KEYS_FILE);
    let mode = std::fs::metadata(&path).expect("file").permissions().mode() & 0o777;
    assert_eq!(mode, 0o600);
    // Rilettura: stessa identità, file invariato.
    let di_nuovo = KeyRing::load_or_create(dir.path()).expect("keys");
    assert_eq!(
        di_nuovo.primary_secret().expose_secret(),
        keys.primary_secret().expose_secret()
    );
    let testo = std::fs::read_to_string(&path).expect("testo");
    assert!(testo.starts_with("AGE-SECRET-KEY-PQ-1"));
    // Dopo add_front il file resta 0600.
    KeyRing::add_front(
        dir.path(),
        age::pq::Identity::generate().to_string().expose_secret(),
    )
    .expect("add_front");
    let mode = std::fs::metadata(&path).expect("file").permissions().mode() & 0o777;
    assert_eq!(mode, 0o600);
}

#[test]
fn summary_has_no_secrets_and_is_0600() {
    let (dir, keys) = setup();
    scrivi(dir.path(), &keys);
    let riepilogo = dir.path().join(format!("{NAME}.json"));
    let mode = std::fs::metadata(&riepilogo)
        .expect("file")
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(mode, 0o600);
    let testo = std::fs::read_to_string(&riepilogo).expect("testo");
    assert!(!testo.contains("AGE-SECRET-KEY"));
    assert!(!testo.contains(keys.primary_secret().expose_secret()));
    let v: serde_json::Value = serde_json::from_str(&testo).expect("json");
    assert_eq!(v["tipo"], "manuale");
    assert_eq!(v["tenants"][0], "acme");
    assert_eq!(v["segreterie"], true);
    let size = std::fs::metadata(dir.path().join(NAME))
        .expect("file")
        .len();
    assert_eq!(v["dimensione"], size);
}

#[test]
fn part_file_is_renamed_only_on_finish() {
    let (dir, keys) = setup();
    let part = dir.path().join(format!("{NAME}.part"));
    let finale = dir.path().join(NAME);
    let mut w = ArchiveWriter::create(dir.path(), NAME, keys.recipient()).expect("create");
    w.add_bytes("a.bin", b"uno").expect("add");
    assert!(part.exists());
    assert!(!finale.exists());
    let mode = std::fs::metadata(&part).expect("part").permissions().mode() & 0o777;
    assert_eq!(mode, 0o600);
    w.finish(manifest()).expect("finish");
    assert!(!part.exists());
    assert!(finale.exists());
}

#[test]
fn plaintext_secret_does_not_appear_in_the_file() {
    let (dir, keys) = setup();
    let mut w = ArchiveWriter::create(dir.path(), NAME, keys.recipient()).expect("create");
    w.add_bytes("mongo/t/trunks.bson", b"password: segreto-sip-123")
        .expect("add");
    w.finish(manifest()).expect("finish");
    let bytes = std::fs::read(dir.path().join(NAME)).expect("lettura");
    assert!(!bytes.windows(15).any(|w| w == b"segreto-sip-123"));
    assert!(bytes.starts_with(b"age-encryption.org/v1\n"));
}

#[test]
fn reserved_and_unsafe_member_names_are_refused() {
    let (dir, keys) = setup();
    let mut w = ArchiveWriter::create(dir.path(), NAME, keys.recipient()).expect("create");
    assert!(w.add_bytes("manifest.json", b"x").is_err());
    assert!(w.add_bytes("../x", b"x").is_err());
    assert!(w.add_bytes("/etc/x", b"x").is_err());
    w.add_bytes("a", b"x").expect("ok");
    assert!(w.add_bytes("a", b"y").is_err());
}
