//! Archivio cifrato dei backup: `tar` + gzip dentro lo stream di `age`, tutto
//! in streaming, con manifesto (`manifest.json`, ultimo membro) e SHA-256 di
//! ogni membro. Chiavi: un'identità `age::pq` per riga in
//! `chiavi.age-identity`; si cifra con la prima, si decifra con tutte.

use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use age::secrecy::{ExposeSecret, SecretString};
use flate2::Compression;
use flate2::read::GzDecoder;
use flate2::write::GzEncoder;
use sha2::{Digest, Sha256};

use super::manifest::{BackupKind, FORMAT, Manifest, MemberEntry, Summary};

/// Nome del file delle chiavi dentro la cartella dei backup.
pub const KEYS_FILE: &str = "chiavi.age-identity";
/// Nome del membro che contiene il manifesto.
pub const MANIFEST_MEMBER: &str = "manifest.json";
/// Limite di lettura del manifesto, contro file malevoli.
const MANIFEST_MAX: u64 = 64 * 1024 * 1024;

/// Errori dell'archivio. I messaggi non contengono mai segreti.
#[derive(Debug, thiserror::Error)]
pub enum ArchiveError {
    #[error("la chiave non apre questo backup")]
    WrongKey,
    #[error("backup danneggiato (membro «{member}»)")]
    Corrupt { member: String },
    #[error("backup troncato")]
    Truncated,
    #[error("formato del backup sconosciuto ({0})")]
    UnknownFormat(u32),
    #[error("identità di backup non valida")]
    InvalidKey,
    #[error("nome di membro non ammesso: {0}")]
    InvalidMember(String),
    #[error("errore di cifratura: {0}")]
    Encrypt(String),
    #[error("errore di lettura o scrittura: {0}")]
    Io(#[from] io::Error),
}

/// Traduce un errore di lettura del flusso nel tipo dell'archivio.
fn read_error(e: io::Error, member: &str) -> ArchiveError {
    match e.kind() {
        io::ErrorKind::UnexpectedEof => ArchiveError::Truncated,
        io::ErrorKind::InvalidData | io::ErrorKind::InvalidInput => ArchiveError::Corrupt {
            member: member.to_owned(),
        },
        _ => ArchiveError::Io(e),
    }
}

// ---------------------------------------------------------------- nomi

/// Nome del file di un backup: `yggdrasil-AAAAMMGG-HHMMSS-<tipo>.yggbak` (UTC).
pub fn file_name(kind: BackupKind, at: jiff::Timestamp) -> String {
    let tipo = match kind {
        BackupKind::Scheduled => "pianificato",
        BackupKind::Manual => "manuale",
        BackupKind::PreRestore => "prima_del_ripristino",
    };
    format!("yggdrasil-{}-{tipo}.yggbak", at.strftime("%Y%m%d-%H%M%S"))
}

/// Vero solo per `^yggdrasil-\d{8}-\d{6}-(pianificato|manuale|prima_del_ripristino)\.yggbak$`
/// (cifre ASCII).
pub fn is_valid_name(name: &str) -> bool {
    let Some(rest) = name
        .strip_prefix("yggdrasil-")
        .and_then(|r| r.strip_suffix(".yggbak"))
    else {
        return false;
    };
    let bytes = rest.as_bytes();
    if bytes.len() < 16 || bytes[8] != b'-' || bytes[15] != b'-' {
        return false;
    }
    bytes[..8].iter().all(u8::is_ascii_digit)
        && bytes[9..15].iter().all(u8::is_ascii_digit)
        && matches!(
            &rest[16..],
            "pianificato" | "manuale" | "prima_del_ripristino"
        )
}

// --------------------------------------------------------------- chiavi

/// Le identità di backup lette dal file delle chiavi (la prima cifra).
pub struct KeyRing {
    identities: Vec<age::pq::Identity>,
}

impl std::fmt::Debug for KeyRing {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "KeyRing({} identità)", self.identities.len())
    }
}

/// Legge un'identità da una riga di testo (`AGE-SECRET-KEY-PQ-1…`).
pub fn parse_identity(text: &str) -> Result<age::pq::Identity, ArchiveError> {
    text.trim()
        .parse::<age::pq::Identity>()
        .map_err(|_| ArchiveError::InvalidKey)
}

/// Righe significative del file delle chiavi (vuote e commenti esclusi).
fn parse_keys(text: &str) -> Result<Vec<age::pq::Identity>, ArchiveError> {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(parse_identity)
        .collect()
}

/// Crea un file 0600 nuovo con `content`; errore se esiste già.
fn create_private(path: &Path, content: &[u8]) -> io::Result<()> {
    let mut f = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)?;
    f.write_all(content)?;
    f.sync_all()
}

impl KeyRing {
    /// Legge `<dir>/chiavi.age-identity`; se manca lo crea (0600) con una
    /// nuova identità.
    pub fn load_or_create(dir: &Path) -> Result<KeyRing, ArchiveError> {
        let path = dir.join(KEYS_FILE);
        loop {
            match std::fs::read_to_string(&path) {
                Ok(text) => {
                    let identities = parse_keys(&text)?;
                    if identities.is_empty() {
                        return Err(ArchiveError::InvalidKey);
                    }
                    return Ok(KeyRing { identities });
                }
                Err(e) if e.kind() == io::ErrorKind::NotFound => {
                    let nuova = age::pq::Identity::generate();
                    let riga = format!("{}\n", nuova.to_string().expose_secret());
                    match create_private(&path, riga.as_bytes()) {
                        Ok(()) => {
                            return Ok(KeyRing {
                                identities: vec![nuova],
                            });
                        }
                        // Creato da un altro processo nel frattempo: si rilegge.
                        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                        Err(e) => return Err(e.into()),
                    }
                }
                Err(e) => return Err(e.into()),
            }
        }
    }

    /// Destinatario della prima identità: con questo si cifra.
    pub fn recipient(&self) -> age::pq::Recipient {
        self.identities[0].to_public()
    }

    /// Identità privata della prima chiave, per `backup chiave`.
    pub fn primary_secret(&self) -> SecretString {
        self.identities[0].to_string()
    }

    /// Mette `identity_text` in testa al file delle chiavi. Vero se è stata
    /// aggiunta, falso se era già presente.
    pub fn add_front(dir: &Path, identity_text: &str) -> Result<bool, ArchiveError> {
        let nuova = parse_identity(identity_text)?;
        let nuova_riga = nuova.to_string();
        let path = dir.join(KEYS_FILE);
        let attuale = match std::fs::read_to_string(&path) {
            Ok(t) => t,
            Err(e) if e.kind() == io::ErrorKind::NotFound => String::new(),
            Err(e) => return Err(e.into()),
        };
        let presente = parse_keys(&attuale)?
            .iter()
            .any(|i| i.to_string().expose_secret() == nuova_riga.expose_secret());
        if presente {
            return Ok(false);
        }
        let mut contenuto = format!("{}\n", nuova_riga.expose_secret());
        contenuto.push_str(&attuale);
        if !contenuto.ends_with('\n') {
            contenuto.push('\n');
        }
        // Scrittura atomica: file temporaneo 0600 e rinomina.
        let tmp = dir.join(format!("{KEYS_FILE}.tmp"));
        let _ = std::fs::remove_file(&tmp);
        create_private(&tmp, contenuto.as_bytes())?;
        std::fs::rename(&tmp, &path)?;
        Ok(true)
    }
}

// ------------------------------------------------------------ scrittura

/// Legge da `inner` calcolando SHA-256 e lunghezza.
struct HashingReader<R> {
    inner: R,
    hasher: Sha256,
    len: u64,
}

impl<R> HashingReader<R> {
    fn new(inner: R) -> Self {
        Self {
            inner,
            hasher: Sha256::new(),
            len: 0,
        }
    }
    fn digest(self) -> (u64, String) {
        (self.len, hex(&self.hasher.finalize()))
    }
}

impl<R: Read> Read for HashingReader<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.inner.read(buf)?;
        self.hasher.update(&buf[..n]);
        self.len += n as u64;
        Ok(n)
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

type Sink = GzEncoder<age::stream::StreamWriter<File>>;

/// Scrive un backup in `<name>.part` e lo rinomina solo in `finish`.
pub struct ArchiveWriter {
    tar: tar::Builder<Sink>,
    part: PathBuf,
    path: PathBuf,
    members: Vec<MemberEntry>,
}

/// Archivio completato.
#[derive(Debug)]
pub struct FinishedArchive {
    pub path: PathBuf,
    pub size: u64,
    pub manifest: Manifest,
}

fn header(size: u64) -> tar::Header {
    let mut h = tar::Header::new_gnu();
    h.set_size(size);
    h.set_mode(0o600);
    h.set_mtime(0);
    h
}

impl ArchiveWriter {
    /// Apre `<dir>/<name>.part` (0600). `name` è il nome finale, con `.yggbak`.
    pub fn create(
        dir: &Path,
        name: &str,
        recipient: age::pq::Recipient,
    ) -> Result<Self, ArchiveError> {
        let path = dir.join(name);
        let part = dir.join(format!("{name}.part"));
        let _ = std::fs::remove_file(&part);
        let file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&part)?;
        let enc =
            age::Encryptor::with_recipients(std::iter::once(&recipient as &dyn age::Recipient))
                .map_err(|e| ArchiveError::Encrypt(e.to_string()))?;
        let stream = enc.wrap_output(file)?;
        let gz = GzEncoder::new(stream, Compression::default());
        Ok(Self {
            tar: tar::Builder::new(gz),
            part,
            path,
            members: Vec::new(),
        })
    }

    fn check_path(&self, path: &str) -> Result<(), ArchiveError> {
        if path == MANIFEST_MEMBER
            || path.is_empty()
            || path.starts_with('/')
            || path.split('/').any(|c| c == "..")
            || self.members.iter().any(|m| m.path == path)
        {
            return Err(ArchiveError::InvalidMember(path.to_owned()));
        }
        Ok(())
    }

    /// Aggiunge un membro con i byte dati.
    pub fn add_bytes(&mut self, path: &str, data: &[u8]) -> Result<(), ArchiveError> {
        self.check_path(path)?;
        let mut reader = HashingReader::new(data);
        self.tar
            .append_data(&mut header(data.len() as u64), path, &mut reader)?;
        let (size, sha256) = reader.digest();
        self.members.push(MemberEntry {
            path: path.to_owned(),
            size,
            sha256,
        });
        Ok(())
    }

    /// Aggiunge un membro leggendo `src` in streaming.
    pub fn add_file(&mut self, path: &str, src: &Path) -> Result<(), ArchiveError> {
        self.check_path(path)?;
        let file = File::open(src)?;
        let len = file.metadata()?.len();
        let mut reader = HashingReader::new(file);
        self.tar.append_data(&mut header(len), path, &mut reader)?;
        let (size, sha256) = reader.digest();
        self.members.push(MemberEntry {
            path: path.to_owned(),
            size,
            sha256,
        });
        Ok(())
    }

    /// Scrive `manifest.json` (con i membri raccolti), chiude, rinomina in
    /// `.yggbak` e scrive il riepilogo `<nome>.json` (0600).
    pub fn finish(mut self, mut manifest: Manifest) -> Result<FinishedArchive, ArchiveError> {
        manifest.members = std::mem::take(&mut self.members);
        let json = serde_json::to_vec_pretty(&manifest)
            .map_err(|e| ArchiveError::Encrypt(e.to_string()))?;
        self.tar.append_data(
            &mut header(json.len() as u64),
            MANIFEST_MEMBER,
            json.as_slice(),
        )?;
        let gz = self.tar.into_inner()?;
        let stream = gz.finish()?;
        let file = stream.finish()?;
        file.sync_all()?;
        drop(file);
        std::fs::rename(&self.part, &self.path)?;
        let size = std::fs::metadata(&self.path)?.len();

        let summary = Summary {
            tipo: manifest.tipo,
            creato: manifest.creato,
            versione: manifest.versione.clone(),
            dimensione: size,
            tenants: manifest
                .databases
                .iter()
                .filter_map(|d| d.tenant.clone())
                .collect(),
            segreterie: manifest.segreterie,
        };
        let summary_json = serde_json::to_vec_pretty(&summary)
            .map_err(|e| ArchiveError::Encrypt(e.to_string()))?;
        let summary_path = PathBuf::from(format!("{}.json", self.path.display()));
        let _ = std::fs::remove_file(&summary_path);
        create_private(&summary_path, &summary_json)?;
        Ok(FinishedArchive {
            path: self.path,
            size,
            manifest,
        })
    }
}

// -------------------------------------------------------------- lettura

type Reader = tar::Archive<GzDecoder<age::stream::StreamReader<File>>>;

fn open(path: &Path, keys: &KeyRing) -> Result<Reader, ArchiveError> {
    let file = File::open(path)?;
    let header_err = |e: age::DecryptError| match e {
        age::DecryptError::NoMatchingKeys => ArchiveError::WrongKey,
        age::DecryptError::Io(e) => read_error(e, "intestazione"),
        _ => ArchiveError::Corrupt {
            member: "intestazione".to_owned(),
        },
    };
    let dec = age::Decryptor::new(file).map_err(header_err)?;
    let stream = dec
        .decrypt(keys.identities.iter().map(|i| i as &dyn age::Identity))
        .map_err(header_err)?;
    Ok(tar::Archive::new(GzDecoder::new(stream)))
}

/// Legge tutto il resto del flusso, per validare anche il finale cifrato.
fn drain(archive: Reader) -> Result<(), ArchiveError> {
    let mut rest = archive.into_inner();
    io::copy(&mut rest, &mut io::sink()).map_err(|e| read_error(e, "archivio"))?;
    Ok(())
}

/// Decifra in streaming, ricalcola gli SHA-256 di ogni membro e li confronta
/// con il manifesto: membri mancanti, in più o diversi sono un errore.
pub fn verify(path: &Path, keys: &KeyRing) -> Result<Manifest, ArchiveError> {
    let mut archive = open(path, keys)?;
    let mut visti: HashMap<String, (u64, String)> = HashMap::new();
    let mut manifest: Option<Manifest> = None;
    {
        let entries = archive.entries().map_err(|e| read_error(e, "archivio"))?;
        for entry in entries {
            let mut entry = entry.map_err(|e| read_error(e, "archivio"))?;
            let nome = entry
                .path()
                .map_err(|e| read_error(e, "archivio"))?
                .to_string_lossy()
                .into_owned();
            // Dopo il manifesto non può esserci altro.
            if manifest.is_some() || visti.contains_key(&nome) {
                return Err(ArchiveError::Corrupt { member: nome });
            }
            if nome == MANIFEST_MEMBER {
                let mut buf = Vec::new();
                (&mut entry)
                    .take(MANIFEST_MAX)
                    .read_to_end(&mut buf)
                    .map_err(|e| read_error(e, &nome))?;
                manifest =
                    Some(
                        serde_json::from_slice(&buf).map_err(|_| ArchiveError::Corrupt {
                            member: nome.clone(),
                        })?,
                    );
            } else {
                let mut reader = HashingReader::new(&mut entry);
                io::copy(&mut reader, &mut io::sink()).map_err(|e| read_error(e, &nome))?;
                visti.insert(nome, reader.digest());
            }
        }
    }
    drain(archive)?;
    let manifest = manifest.ok_or_else(|| ArchiveError::Corrupt {
        member: MANIFEST_MEMBER.to_owned(),
    })?;
    if manifest.formato != FORMAT {
        return Err(ArchiveError::UnknownFormat(manifest.formato));
    }
    if manifest.members.len() != visti.len() {
        // Mancante o in più: si indica il primo che non torna.
        let elencati: Vec<&str> = manifest.members.iter().map(|m| m.path.as_str()).collect();
        let strano = visti
            .keys()
            .find(|k| !elencati.contains(&k.as_str()))
            .cloned()
            .or_else(|| {
                manifest
                    .members
                    .iter()
                    .find(|m| !visti.contains_key(&m.path))
                    .map(|m| m.path.clone())
            })
            .unwrap_or_else(|| MANIFEST_MEMBER.to_owned());
        return Err(ArchiveError::Corrupt { member: strano });
    }
    for m in &manifest.members {
        match visti.get(&m.path) {
            Some((size, sha)) if *size == m.size && *sha == m.sha256 => {}
            _ => {
                return Err(ArchiveError::Corrupt {
                    member: m.path.clone(),
                });
            }
        }
    }
    Ok(manifest)
}

/// Secondo passaggio: chiama `f` per ogni membro (anche `manifest.json`), in
/// ordine, con il suo contenuto in streaming. Non verifica gli SHA-256: si
/// chiama dopo `verify`.
pub fn for_each_member(
    path: &Path,
    keys: &KeyRing,
    mut f: impl FnMut(&str, &mut dyn Read) -> Result<(), ArchiveError>,
) -> Result<(), ArchiveError> {
    let mut archive = open(path, keys)?;
    {
        let entries = archive.entries().map_err(|e| read_error(e, "archivio"))?;
        for entry in entries {
            let mut entry = entry.map_err(|e| read_error(e, "archivio"))?;
            let nome = entry
                .path()
                .map_err(|e| read_error(e, "archivio"))?
                .to_string_lossy()
                .into_owned();
            f(&nome, &mut entry)?;
        }
    }
    drain(archive)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_validated() {
        assert!(is_valid_name("yggdrasil-20261202-023000-manuale.yggbak"));
        assert!(is_valid_name(
            "yggdrasil-20261202-023000-pianificato.yggbak"
        ));
        assert!(is_valid_name(
            "yggdrasil-20261202-023000-prima_del_ripristino.yggbak"
        ));
        assert!(!is_valid_name("../x.yggbak"));
        assert!(!is_valid_name("a b.yggbak"));
        assert!(!is_valid_name("yggdrasil-20261202-023000-altro.yggbak"));
        assert!(!is_valid_name("yggdrasil-2026120-0230000-manuale.yggbak"));
        assert!(!is_valid_name(
            "yggdrasil-20261202-023000-manuale.yggbak.part"
        ));
        assert!(!is_valid_name(
            "yggdrasil-20261202-023000-manuale.yggbak/../x"
        ));
        assert!(!is_valid_name("yggdrasil-２0261202-023000-manuale.yggbak"));
    }

    #[test]
    fn file_name_is_valid_and_utc() {
        let at: jiff::Timestamp = "2026-12-02T02:30:00Z".parse().unwrap_or_default();
        let n = file_name(BackupKind::Manual, at);
        assert_eq!(n, "yggdrasil-20261202-023000-manuale.yggbak");
        assert!(is_valid_name(&n));
    }
}
