//! Archivio cifrato dei backup: `tar` + gzip dentro lo stream di `age`, tutto
//! in streaming, con manifesto (`manifest.json`, ultimo membro) e SHA-256 di
//! ogni membro. Chiavi: un'identità `age::pq` per riga in
//! `chiavi.age-identity`; si cifra con la prima, si decifra con tutte.

use std::collections::{HashMap, HashSet};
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
const MANIFEST_MAX: u64 = 8 * 1024 * 1024;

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
    #[error("il file di origine è cambiato durante la copia: {0}")]
    SourceChanged(String),
    #[error("esiste già un backup con questo nome: {0}")]
    AlreadyExists(String),
    #[error("il file delle chiavi ha permessi troppo larghi (serve 0600)")]
    KeyFileTooOpen,
    #[error("errore di cifratura: {0}")]
    Encrypt(String),
    #[error("manifesto troppo grande ({0} byte, massimo {MANIFEST_MAX})")]
    ManifestTooLarge(u64),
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

/// Vero se `path` è un percorso relativo e pulito: niente assoluti, componenti
/// vuote, `.` o `..`.
fn is_safe_member_path(path: &str) -> bool {
    !path.is_empty()
        && !path.starts_with('/')
        && path
            .split('/')
            .all(|c| !c.is_empty() && c != "." && c != "..")
}

/// fsync della cartella: rende durevole la voce di un file creato o rinominato.
fn sync_dir(dir: &Path) -> io::Result<()> {
    File::open(dir)?.sync_all()
}

/// Errore se il file ha permessi più larghi di 0600.
fn check_key_mode(path: &Path) -> Result<(), ArchiveError> {
    use std::os::unix::fs::PermissionsExt;
    if std::fs::metadata(path)?.permissions().mode() & 0o077 != 0 {
        return Err(ArchiveError::KeyFileTooOpen);
    }
    Ok(())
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
                    check_key_mode(&path)?;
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
                            sync_dir(dir)?;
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

    /// Identità lette da un testo nella forma del file delle chiavi (una per
    /// riga; righe vuote e commenti ignorati), per esempio una chiave di
    /// recupero passata a `yggdrasil restore --chiave`.
    pub fn from_text(text: &str) -> Result<KeyRing, ArchiveError> {
        let identities = parse_keys(text)?;
        if identities.is_empty() {
            return Err(ArchiveError::InvalidKey);
        }
        Ok(KeyRing { identities })
    }

    /// Le identità private, nell'ordine del file.
    pub fn secrets(&self) -> Vec<SecretString> {
        self.identities.iter().map(|i| i.to_string()).collect()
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
            Ok(t) => {
                check_key_mode(&path)?;
                t
            }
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
        sync_dir(dir)?;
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
    /// Un membro è finito a metà: l'archivio non è più valido.
    broken: bool,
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
        if path.exists() {
            return Err(ArchiveError::AlreadyExists(name.to_owned()));
        }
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
            broken: false,
        })
    }

    fn check_path(&self, path: &str) -> Result<(), ArchiveError> {
        if path == MANIFEST_MEMBER
            || !is_safe_member_path(path)
            || self.members.iter().any(|m| m.path == path)
        {
            return Err(ArchiveError::InvalidMember(path.to_owned()));
        }
        if self.broken {
            return Err(ArchiveError::SourceChanged(path.to_owned()));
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
        self.add_reader(path, len, file)
    }

    /// Aggiunge un membro di `len` byte letti da `reader`. Se il flusso
    /// produce meno byte (file accorciato durante la copia) l'errore è
    /// `SourceChanged` e lo scrittore non è più utilizzabile: va scartato. Se
    /// ne produce di più, si copiano solo i primi `len`.
    pub fn add_reader(
        &mut self,
        path: &str,
        len: u64,
        reader: impl Read,
    ) -> Result<(), ArchiveError> {
        self.check_path(path)?;
        let mut reader = HashingReader::new(reader.take(len));
        let res = self.tar.append_data(&mut header(len), path, &mut reader);
        let (size, sha256) = reader.digest();
        if res.is_err() || size != len {
            self.broken = true;
            return match res {
                Err(e) if size == len => Err(e.into()),
                _ => Err(ArchiveError::SourceChanged(path.to_owned())),
            };
        }
        self.members.push(MemberEntry {
            path: path.to_owned(),
            size,
            sha256,
        });
        Ok(())
    }

    /// Scrive `manifest.json` (con i membri raccolti e `formato` = `FORMAT`),
    /// chiude, pubblica come `.yggbak` (mai sovrascrivendo) e scrive il
    /// riepilogo `<nome>.json` (0600, atomico). Un errore del solo riepilogo
    /// non invalida l'archivio già pubblicato: si registra e basta.
    pub fn finish(mut self, mut manifest: Manifest) -> Result<FinishedArchive, ArchiveError> {
        if self.broken {
            return Err(ArchiveError::SourceChanged(self.part.display().to_string()));
        }
        manifest.formato = FORMAT;
        manifest.members = std::mem::take(&mut self.members);
        let json = serde_json::to_vec_pretty(&manifest)
            .map_err(|e| ArchiveError::Encrypt(e.to_string()))?;
        // Un manifesto oltre il limite di lettura renderebbe il backup
        // illeggibile da `verify`: meglio fallire adesso.
        if json.len() as u64 > MANIFEST_MAX {
            return Err(ArchiveError::ManifestTooLarge(json.len() as u64));
        }
        self.tar.append_data(
            &mut header(json.len() as u64),
            MANIFEST_MEMBER,
            json.as_slice(),
        )?;
        let gz = self.tar.into_inner()?;
        let stream = gz.finish()?;
        let file = stream.finish()?;
        file.sync_all()?;
        let size = file.metadata()?.len();
        drop(file);
        // `hard_link` fallisce se il nome esiste già: nessuna sovrascrittura.
        match std::fs::hard_link(&self.part, &self.path) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                return Err(ArchiveError::AlreadyExists(self.path.display().to_string()));
            }
            Err(e) => return Err(e.into()),
        }
        // Da qui l'archivio è pubblicato: gli errori successivi non lo
        // invalidano, si registrano e basta.
        if let Err(e) = std::fs::remove_file(&self.part) {
            tracing::warn!(file = %self.part.display(), errore = %e, "file temporaneo del backup non cancellato");
        }
        if let Some(dir) = self.path.parent()
            && let Err(e) = sync_dir(dir)
        {
            tracing::warn!(cartella = %dir.display(), errore = %e, "sincronizzazione della cartella dei backup non riuscita");
        }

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
        if let Err(e) = write_summary(&self.path, &summary) {
            tracing::warn!(
                file = %self.path.display(),
                errore = %e,
                "riepilogo del backup non scritto: l'elenco lo ricostruirà dall'archivio"
            );
        }
        Ok(FinishedArchive {
            path: self.path,
            size,
            manifest,
        })
    }
}

/// Scrive `<archivio>.json` in modo atomico (`.part` 0600 + rinomina).
fn write_summary(archive: &Path, summary: &Summary) -> io::Result<()> {
    let json = serde_json::to_vec_pretty(summary).map_err(io::Error::other)?;
    let finale = PathBuf::from(format!("{}.json", archive.display()));
    let tmp = PathBuf::from(format!("{}.json.part", archive.display()));
    let _ = std::fs::remove_file(&tmp);
    create_private(&tmp, &json)?;
    std::fs::rename(&tmp, &finale).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })?;
    if let Some(dir) = finale.parent() {
        sync_dir(dir)?;
    }
    Ok(())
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

/// Nome del membro se è un file regolare con percorso pulito.
fn member_name<R: Read>(entry: &tar::Entry<'_, R>) -> Result<String, ArchiveError> {
    let nome = entry
        .path()
        .map_err(|e| read_error(e, "archivio"))?
        .to_string_lossy()
        .into_owned();
    if !entry.header().entry_type().is_file() || !is_safe_member_path(&nome) {
        return Err(ArchiveError::Corrupt { member: nome });
    }
    Ok(nome)
}

/// Decifra in streaming, ricalcola gli SHA-256 di ogni membro e li confronta
/// con il manifesto: membri mancanti, in più, duplicati o diversi sono un
/// errore. Ammessi solo file regolari con percorso relativo pulito.
pub fn verify(path: &Path, keys: &KeyRing) -> Result<Manifest, ArchiveError> {
    let mut archive = open(path, keys)?;
    let mut visti: HashMap<String, (u64, String)> = HashMap::new();
    let mut manifest: Option<Manifest> = None;
    {
        let entries = archive.entries().map_err(|e| read_error(e, "archivio"))?;
        for entry in entries {
            let mut entry = entry.map_err(|e| read_error(e, "archivio"))?;
            let nome = member_name(&entry)?;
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
    // Il manifesto non può elencare lo stesso percorso due volte.
    let mut elencati: HashSet<&str> = HashSet::new();
    for m in &manifest.members {
        if !elencati.insert(m.path.as_str()) {
            return Err(ArchiveError::Corrupt {
                member: m.path.clone(),
            });
        }
    }
    // Insiemi uguali: niente in più, niente di mancante.
    if let Some(extra) = visti.keys().find(|k| !elencati.contains(k.as_str())) {
        return Err(ArchiveError::Corrupt {
            member: extra.clone(),
        });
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

/// Secondo passaggio: chiama `f` per ogni membro (tranne `manifest.json`), in
/// ordine, con il suo contenuto in streaming. `manifest` è quello restituito
/// da `verify` sullo stesso file: per ogni membro si ricontrollano dimensione
/// e SHA-256 mentre lo si legge e, se non coincidono (file cambiato fra le due
/// aperture), si interrompe con `Corrupt` prima del membro successivo. `f`
/// non deve considerare definitivo un membro finché la funzione non ritorna.
pub fn for_each_member(
    path: &Path,
    keys: &KeyRing,
    manifest: &Manifest,
    mut f: impl FnMut(&str, &mut dyn Read) -> Result<(), ArchiveError>,
) -> Result<(), ArchiveError> {
    let attesi: HashMap<&str, &MemberEntry> = manifest
        .members
        .iter()
        .map(|m| (m.path.as_str(), m))
        .collect();
    let mut archive = open(path, keys)?;
    let mut fatti: HashSet<String> = HashSet::new();
    {
        let entries = archive.entries().map_err(|e| read_error(e, "archivio"))?;
        for entry in entries {
            let mut entry = entry.map_err(|e| read_error(e, "archivio"))?;
            let nome = member_name(&entry)?;
            if nome == MANIFEST_MEMBER {
                continue;
            }
            let Some(atteso) = attesi.get(nome.as_str()) else {
                return Err(ArchiveError::Corrupt { member: nome });
            };
            if !fatti.insert(nome.clone()) {
                return Err(ArchiveError::Corrupt { member: nome });
            }
            let mut reader = HashingReader::new(&mut entry);
            f(&nome, &mut reader)?;
            // Il resto non letto da `f` conta comunque per l'impronta.
            io::copy(&mut reader, &mut io::sink()).map_err(|e| read_error(e, &nome))?;
            let (size, sha) = reader.digest();
            if size != atteso.size || sha != atteso.sha256 {
                return Err(ArchiveError::Corrupt { member: nome });
            }
        }
    }
    if let Some(mancante) = attesi.keys().find(|k| !fatti.contains(**k)) {
        return Err(ArchiveError::Corrupt {
            member: (*mancante).to_owned(),
        });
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
