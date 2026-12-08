//! Archivio cifrato dei backup, manifesto e chiavi (senza Mongo).

use std::io::Read;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use age::secrecy::ExposeSecret;
use yggdrasil_server::backup::archive::{
    ArchiveError, ArchiveWriter, KEYS_FILE, KeyRing, MANIFEST_MEMBER, for_each_member, verify,
};
use yggdrasil_server::backup::manifest::{
    BackupKind, CollectionEntry, DbEntry, FORMAT, Manifest, MemberEntry,
};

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
                only_indexes: false,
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
    for_each_member(&path, &keys, &m, |nome, r| {
        let mut buf = Vec::new();
        r.read_to_end(&mut buf)?;
        visti.push((nome.to_owned(), buf));
        Ok(())
    })
    .expect("for_each_member");
    assert_eq!(visti[0].1, grande);
    assert_eq!(visti[1].1, b"audio finto");
}

/// Nomi e contenuti dei membri letti direttamente dal tar, senza controlli.
fn raw_members(path: &Path, keys: &KeyRing) -> Vec<(String, Vec<u8>)> {
    let file = std::fs::File::open(path).expect("apertura");
    let dec = age::Decryptor::new(file).expect("intestazione");
    let ids: Vec<age::pq::Identity> = vec![
        keys.primary_secret()
            .expose_secret()
            .parse()
            .expect("identità"),
    ];
    let stream = dec
        .decrypt(ids.iter().map(|i| i as &dyn age::Identity))
        .expect("decifra");
    let mut ar = tar::Archive::new(flate2::read::GzDecoder::new(stream));
    let mut out = Vec::new();
    for e in ar.entries().expect("entries") {
        let mut e = e.expect("entry");
        let nome = e.path().expect("path").to_string_lossy().into_owned();
        let mut buf = Vec::new();
        e.read_to_end(&mut buf).expect("lettura");
        out.push((nome, buf));
    }
    out
}

#[test]
fn manifest_is_the_last_member_and_lists_every_other_member() {
    let (dir, keys) = setup();
    scrivi(dir.path(), &keys);
    let membri = raw_members(&dir.path().join(NAME), &keys);
    assert_eq!(membri.last().map(|m| m.0.as_str()), Some(MANIFEST_MEMBER));
    let m: Manifest = serde_json::from_slice(&membri[membri.len() - 1].1).expect("manifesto");
    let elencati: Vec<&str> = m.members.iter().map(|x| x.path.as_str()).collect();
    let nomi: Vec<&str> = membri[..membri.len() - 1]
        .iter()
        .map(|x| x.0.as_str())
        .collect();
    assert_eq!(elencati, nomi);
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

// ---------------------------------------------------------------------
// Archivi «bugiardi» costruiti a mano con tar + age, senza ArchiveWriter.

fn sha(data: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(data)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn voce(path: &str, data: &[u8]) -> MemberEntry {
    MemberEntry {
        path: path.into(),
        size: data.len() as u64,
        sha256: sha(data),
    }
}

/// Un elemento da scrivere nel tar finto.
enum Finto<'a> {
    File(&'a str, &'a [u8]),
    /// Percorso scritto grezzo nell'header, anche se non valido.
    Grezzo(&'a str, &'a [u8]),
    Symlink(&'a str, &'a str),
    Manifest(Vec<MemberEntry>),
}

fn forgia(dir: &Path, keys: &KeyRing, elementi: &[Finto]) -> std::path::PathBuf {
    let path = dir.join("finto.yggbak");
    let file = std::fs::File::create(&path).expect("file");
    let rec = keys.recipient();
    let enc = age::Encryptor::with_recipients(std::iter::once(&rec as &dyn age::Recipient))
        .expect("cifratore");
    let stream = enc.wrap_output(file).expect("stream");
    let gz = flate2::write::GzEncoder::new(stream, flate2::Compression::default());
    let mut tar = tar::Builder::new(gz);
    for el in elementi {
        match el {
            Finto::File(p, d) => {
                let mut h = tar::Header::new_gnu();
                h.set_size(d.len() as u64);
                h.set_mode(0o600);
                tar.append_data(&mut h, p, *d).expect("append");
            }
            Finto::Grezzo(p, d) => {
                let mut h = tar::Header::new_gnu();
                h.set_size(d.len() as u64);
                h.set_mode(0o600);
                h.as_old_mut().name[..p.len()].copy_from_slice(p.as_bytes());
                h.set_cksum();
                tar.append(&h, *d).expect("append");
            }
            Finto::Symlink(p, bersaglio) => {
                let mut h = tar::Header::new_gnu();
                h.set_entry_type(tar::EntryType::Symlink);
                h.set_size(0);
                h.set_mode(0o777);
                tar.append_link(&mut h, p, bersaglio).expect("link");
            }
            Finto::Manifest(membri) => {
                let mut m = manifest();
                m.members = membri.clone();
                let json = serde_json::to_vec(&m).expect("json");
                let mut h = tar::Header::new_gnu();
                h.set_size(json.len() as u64);
                h.set_mode(0o600);
                tar.append_data(&mut h, MANIFEST_MEMBER, json.as_slice())
                    .expect("append");
            }
        }
    }
    tar.into_inner()
        .expect("tar")
        .finish()
        .expect("gz")
        .finish()
        .expect("age");
    path
}

fn corrotto(r: Result<Manifest, ArchiveError>, member: &str) {
    match r {
        Err(ArchiveError::Corrupt { member: m }) => assert_eq!(m, member),
        altro => panic!("atteso Corrupt({member}), trovato {altro:?}"),
    }
}

#[test]
fn forged_archive_that_is_honest_passes() {
    let (dir, keys) = setup();
    let p = forgia(
        dir.path(),
        &keys,
        &[
            Finto::File("a", b"AAA"),
            Finto::File("b", b"BBB"),
            Finto::Manifest(vec![voce("a", b"AAA"), voce("b", b"BBB")]),
        ],
    );
    verify(&p, &keys).expect("onesto");
}

#[test]
fn manifest_with_wrong_sha_is_rejected() {
    let (dir, keys) = setup();
    let mut sbagliata = voce("a", b"AAA");
    sbagliata.sha256 = sha(b"altro");
    let p = forgia(
        dir.path(),
        &keys,
        &[Finto::File("a", b"AAA"), Finto::Manifest(vec![sbagliata])],
    );
    corrotto(verify(&p, &keys), "a");
}

#[test]
fn manifest_with_wrong_size_is_rejected() {
    let (dir, keys) = setup();
    let mut sbagliata = voce("a", b"AAA");
    sbagliata.size = 99;
    let p = forgia(
        dir.path(),
        &keys,
        &[Finto::File("a", b"AAA"), Finto::Manifest(vec![sbagliata])],
    );
    corrotto(verify(&p, &keys), "a");
}

#[test]
fn member_listed_but_missing_is_rejected() {
    let (dir, keys) = setup();
    let p = forgia(
        dir.path(),
        &keys,
        &[
            Finto::File("a", b"AAA"),
            Finto::Manifest(vec![voce("a", b"AAA"), voce("b", b"BBB")]),
        ],
    );
    corrotto(verify(&p, &keys), "b");
}

#[test]
fn member_present_but_not_listed_is_rejected() {
    let (dir, keys) = setup();
    let p = forgia(
        dir.path(),
        &keys,
        &[
            Finto::File("a", b"AAA"),
            Finto::File("b", b"BBB"),
            Finto::Manifest(vec![voce("a", b"AAA")]),
        ],
    );
    corrotto(verify(&p, &keys), "b");
}

#[test]
fn manifest_with_duplicate_entries_is_rejected() {
    let (dir, keys) = setup();
    // Stessa lunghezza dei membri reali {a, b}, ma `a` due volte.
    let p = forgia(
        dir.path(),
        &keys,
        &[
            Finto::File("a", b"AAA"),
            Finto::File("b", b"BBB"),
            Finto::Manifest(vec![voce("a", b"AAA"), voce("a", b"AAA")]),
        ],
    );
    assert!(matches!(
        verify(&p, &keys),
        Err(ArchiveError::Corrupt { .. })
    ));
}

#[test]
fn duplicate_member_in_the_tar_is_rejected() {
    let (dir, keys) = setup();
    let p = forgia(
        dir.path(),
        &keys,
        &[
            Finto::File("a", b"AAA"),
            Finto::File("a", b"AAA"),
            Finto::Manifest(vec![voce("a", b"AAA")]),
        ],
    );
    corrotto(verify(&p, &keys), "a");
}

#[test]
fn manifest_not_last_is_rejected() {
    let (dir, keys) = setup();
    let p = forgia(
        dir.path(),
        &keys,
        &[
            Finto::Manifest(vec![voce("a", b"AAA")]),
            Finto::File("a", b"AAA"),
        ],
    );
    corrotto(verify(&p, &keys), "a");
}

#[test]
fn missing_manifest_is_rejected() {
    let (dir, keys) = setup();
    let p = forgia(dir.path(), &keys, &[Finto::File("a", b"AAA")]);
    corrotto(verify(&p, &keys), MANIFEST_MEMBER);
}

#[test]
fn unknown_format_is_rejected() {
    let (dir, keys) = setup();
    let p = dir.path().join("f.yggbak");
    let mut m = manifest();
    m.formato = 7;
    // Si forgia un manifesto con formato diverso a mano.
    let json = serde_json::to_vec(&m).expect("json");
    let file = std::fs::File::create(&p).expect("file");
    let rec = keys.recipient();
    let enc = age::Encryptor::with_recipients(std::iter::once(&rec as &dyn age::Recipient))
        .expect("cifratore");
    let gz = flate2::write::GzEncoder::new(
        enc.wrap_output(file).expect("stream"),
        flate2::Compression::default(),
    );
    let mut tar = tar::Builder::new(gz);
    let mut h = tar::Header::new_gnu();
    h.set_size(json.len() as u64);
    h.set_mode(0o600);
    tar.append_data(&mut h, MANIFEST_MEMBER, json.as_slice())
        .expect("append");
    tar.into_inner()
        .expect("t")
        .finish()
        .expect("g")
        .finish()
        .expect("a");
    assert!(matches!(
        verify(&p, &keys),
        Err(ArchiveError::UnknownFormat(7))
    ));
}

#[test]
fn unsafe_names_and_non_regular_members_are_rejected() {
    let (dir, keys) = setup();
    for nome in ["../x", "/etc/x", "a//b", "./a"] {
        let p = forgia(
            dir.path(),
            &keys,
            &[
                Finto::Grezzo(nome, b"AAA"),
                Finto::Manifest(vec![voce(nome, b"AAA")]),
            ],
        );
        assert!(
            matches!(verify(&p, &keys), Err(ArchiveError::Corrupt { .. })),
            "{nome}"
        );
    }
    let p = forgia(
        dir.path(),
        &keys,
        &[
            Finto::Symlink("link", "/etc/passwd"),
            Finto::Manifest(vec![]),
        ],
    );
    corrotto(verify(&p, &keys), "link");
}

#[test]
fn for_each_member_rechecks_size_and_sha_against_the_manifest() {
    let (dir, keys) = setup();
    scrivi(dir.path(), &keys);
    let path = dir.path().join(NAME);
    let m = verify(&path, &keys).expect("verify");

    // Manifesto con un'impronta diversa: il file «è cambiato» fra le aperture.
    let mut cambiato = m.clone();
    cambiato.members[1].sha256 = sha(b"altro");
    let e = for_each_member(&path, &keys, &cambiato, |_, _| Ok(())).expect_err("sha");
    assert!(matches!(e, ArchiveError::Corrupt { .. }), "{e:?}");

    // Un membro del manifesto assente dal file.
    let mut piu = m.clone();
    piu.members.push(voce("files/extra", b"x"));
    assert!(for_each_member(&path, &keys, &piu, |_, _| Ok(())).is_err());

    // Un membro del file non elencato.
    let mut meno = m.clone();
    meno.members.pop();
    assert!(for_each_member(&path, &keys, &meno, |_, _| Ok(())).is_err());

    // Un callback che non legge nulla non aggira il controllo.
    for_each_member(&path, &keys, &m, |_, _| Ok(())).expect("ok senza leggere");
}

#[test]
fn file_shrinking_during_the_copy_is_an_error() {
    let (dir, keys) = setup();
    let mut w = ArchiveWriter::create(dir.path(), NAME, keys.recipient()).expect("create");
    // Dichiara 100 byte ma il reader ne dà 40: file accorciato durante la copia.
    let e = w
        .add_reader("a", 100, &[7u8; 40][..])
        .expect_err("accorciato");
    assert!(matches!(e, ArchiveError::SourceChanged(_)), "{e:?}");
    // Lo scrittore non è più utilizzabile e non pubblica nulla.
    assert!(w.add_bytes("b", b"x").is_err());
    assert!(w.finish(manifest()).is_err());
    assert!(!dir.path().join(NAME).exists());
}

#[test]
fn file_growing_during_the_copy_keeps_the_archive_valid() {
    let (dir, keys) = setup();
    let mut w = ArchiveWriter::create(dir.path(), NAME, keys.recipient()).expect("create");
    // Dichiara 10 byte, il reader ne darebbe 50: si copiano solo i primi 10.
    w.add_reader("a", 10, &[9u8; 50][..]).expect("cresciuto");
    w.add_bytes("b", b"dopo").expect("add");
    w.finish(manifest()).expect("finish");
    let m = verify(&dir.path().join(NAME), &keys).expect("verify");
    assert_eq!(m.members[0].size, 10);
    assert_eq!(m.members[1].path, "b");
}

#[test]
fn finish_forces_the_format_and_refuses_to_overwrite() {
    let (dir, keys) = setup();
    let mut m = manifest();
    m.formato = 99;
    let mut w = ArchiveWriter::create(dir.path(), NAME, keys.recipient()).expect("create");
    w.add_bytes("a", b"x").expect("add");
    let fin = w.finish(m).expect("finish");
    assert_eq!(fin.manifest.formato, FORMAT);
    verify(&dir.path().join(NAME), &keys).expect("verify");

    // Stesso nome: rifiutato subito e il file esistente resta intatto.
    let prima = std::fs::read(dir.path().join(NAME)).expect("lettura");
    assert!(matches!(
        ArchiveWriter::create(dir.path(), NAME, keys.recipient()),
        Err(ArchiveError::AlreadyExists(_))
    ));
    assert_eq!(
        std::fs::read(dir.path().join(NAME)).expect("lettura"),
        prima
    );
}

#[test]
fn finish_does_not_overwrite_a_file_created_in_the_meantime() {
    let (dir, keys) = setup();
    let mut w = ArchiveWriter::create(dir.path(), NAME, keys.recipient()).expect("create");
    w.add_bytes("a", b"x").expect("add");
    std::fs::write(dir.path().join(NAME), b"preesistente").expect("scrittura");
    assert!(matches!(
        w.finish(manifest()),
        Err(ArchiveError::AlreadyExists(_))
    ));
    assert_eq!(
        std::fs::read(dir.path().join(NAME)).expect("lettura"),
        b"preesistente"
    );
}

#[test]
fn a_summary_failure_does_not_invalidate_the_published_archive() {
    let (dir, keys) = setup();
    // Una cartella al posto del riepilogo: la rinomina fallisce.
    std::fs::create_dir(dir.path().join(format!("{NAME}.json"))).expect("dir");
    let mut w = ArchiveWriter::create(dir.path(), NAME, keys.recipient()).expect("create");
    w.add_bytes("a", b"x").expect("add");
    w.finish(manifest()).expect("l'archivio resta valido");
    verify(&dir.path().join(NAME), &keys).expect("verify");
    assert!(!dir.path().join(format!("{NAME}.json.part")).exists());
}

#[test]
fn keyring_file_with_wide_mode_is_refused() {
    let (dir, _keys) = setup();
    let path = dir.path().join(KEYS_FILE);
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).expect("chmod");
    assert!(matches!(
        KeyRing::load_or_create(dir.path()),
        Err(ArchiveError::KeyFileTooOpen)
    ));
    assert!(matches!(
        KeyRing::add_front(
            dir.path(),
            age::pq::Identity::generate().to_string().expose_secret()
        ),
        Err(ArchiveError::KeyFileTooOpen)
    ));
}
