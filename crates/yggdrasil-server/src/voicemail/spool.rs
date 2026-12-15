//! Spool delle caselle vocali di `app_voicemail`: elenco, spostamento fra
//! «nuovi» e «vecchi», cancellazione e archiviazione della casella.
//!
//! Layout (Asterisk 22): `<radice>/tenant-{slug}/{interno}/INBOX|Old/msgNNNN.*`.
//! Un messaggio è l'insieme dei file con lo stesso `msgNNNN` e qualunque
//! estensione (`.txt` con i metadati, `.wav` e gli altri formati). I
//! metadati sono nel `.txt`, un INI con la sezione `[message]` (`origtime`,
//! `callerid`, `duration`).
//!
//! # Concorrenza
//!
//! `app_voicemail` scrive i messaggi nuovi da solo, con il blocco di cartella
//! di Asterisk (`ast_lock_path`, modalità `lockfile`, quella predefinita e
//! quella del `asterisk.conf` generato): crea un file univoco
//! `<cartella>/.lock-XXXXXXXX`, lo collega (`link`) a `<cartella>/.lock`
//! ritentando finché `link` risponde `EEXIST` per al massimo 5 secondi, poi
//! scollega il file univoco; sblocca con `unlink` di `<cartella>/.lock`.
//! [`DirLock`] fa lo stesso sulla stessa cartella (`INBOX` o `Old`), quindi
//! ogni operazione che modifica o rinumera una cartella esclude le scritture
//! di Asterisk. In più ogni casella ha un blocco interno al processo, valido
//! per tutte le operazioni, perché due richieste del pannello non si
//! intreccino.
//!
//! Una rinomina non sostituisce mai un file esistente: si crea un
//! collegamento fisso alla destinazione (che fallisce se esiste) e poi si
//! toglie l'origine. Se la destinazione è occupata la rinumerazione sceglie
//! un altro indice o lascia il messaggio dov'è.
//!
//! Le funzioni sono sincrone e possono attendere fino a 5 secondi il blocco
//! di Asterisk: da un contesto asincrono vanno chiamate con
//! `tokio::task::spawn_blocking`. Nessun log contiene numeri di telefono.

use mongodb::bson::DateTime;
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::io;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime};
use yggdrasil_telephony::voicemail::message_key;

/// Attesa massima del blocco di cartella, come `ast_lock_path`.
const LOCK_TIMEOUT: Duration = Duration::from_secs(5);
/// Un `.lock` più vecchio di così è di un processo morto.
const STALE_LOCK_AGE: Duration = Duration::from_secs(60);
const LOCK_NAME: &str = ".lock";
/// Tentativi di collocare un messaggio quando la destinazione è occupata.
const PLACE_ATTEMPTS: usize = 8;

#[derive(Debug, thiserror::Error)]
pub enum SpoolError {
    /// Interno o tenant con caratteri non ammessi in un percorso.
    #[error("nome non valido per lo spool")]
    InvalidName,
    /// Il blocco di cartella è tenuto da altri oltre il tempo massimo.
    #[error("cartella della casella occupata")]
    Busy,
    #[error("errore di I/O sullo spool: {0}")]
    Io(#[from] io::Error),
}

/// Cartella di una casella: `inbox` («nuovi») e `old` («vecchi») in JSON.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize, utoipa::ToSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum Folder {
    Inbox,
    Old,
}

impl Folder {
    fn dir_name(self) -> &'static str {
        match self {
            Self::Inbox => "INBOX",
            Self::Old => "Old",
        }
    }

    const ALL: [Self; 2] = [Self::Inbox, Self::Old];
}

/// Messaggio di una casella, dal dato grezzo del `.txt`: il chiamante non è
/// mascherato (lo fa chi lo espone).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VmMessage {
    /// [`message_key`] della casella: stabile fra le rinumerazioni e gli
    /// spostamenti perché dipende solo dal contenuto del `.txt`. Due messaggi
    /// con la stessa chiave condividono l'`id`: `delete`, `move_to` e
    /// `audio_path` agiscono sulla prima copia (indice più basso, INBOX
    /// prima di Old).
    pub id: String,
    pub folder: Folder,
    /// Numero `NNNN` del file `msgNNNN`: cambia a ogni rinumerazione.
    pub index: u32,
    /// `callerid` com'è nel file, ad esempio `"Nome" <numero>`.
    pub caller: String,
    pub origtime: DateTime,
    pub duration_s: u32,
}

/// Una casella nello spool di un tenant.
#[derive(Debug, Clone)]
pub struct Mailbox {
    tenant_dir: PathBuf,
    dir: PathBuf,
    number: String,
}

impl Mailbox {
    /// `root` è la radice dello spool delle caselle
    /// (`yggdrasil_asterisk_supervisor::voicemail_spool_dir`), `slug` il
    /// tenant (context `tenant-{slug}`), `number` l'interno.
    pub fn new(root: &Path, slug: &str, number: &str) -> Result<Self, SpoolError> {
        let slug_ok = !slug.is_empty()
            && slug
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
        let number_ok = !number.is_empty() && number.chars().all(|c| c.is_ascii_digit());
        if !slug_ok || !number_ok {
            return Err(SpoolError::InvalidName);
        }
        let tenant_dir = root.join(format!("tenant-{slug}"));
        Ok(Self {
            dir: tenant_dir.join(number),
            tenant_dir,
            number: number.to_string(),
        })
    }

    fn folder_dir(&self, folder: Folder) -> PathBuf {
        self.dir.join(folder.dir_name())
    }
}

type Files = BTreeMap<u32, Vec<PathBuf>>;

/// Voci oltre le quali le tabelle di processo dello spool si sfoltiscono.
const PROCESS_TABLE_MAX: usize = 4096;

fn process_lock(dir: &Path) -> Arc<Mutex<()>> {
    static LOCKS: OnceLock<Mutex<HashMap<PathBuf, Arc<Mutex<()>>>>> = OnceLock::new();
    let mut map = crate::util::lock_unpoisoned(LOCKS.get_or_init(Default::default));
    if map.len() >= PROCESS_TABLE_MAX {
        // Solo i mutex che nessuno tiene: ogni copia si prende sotto questo
        // lucchetto, quindi un conteggio di 1 (la sola tabella) non può
        // crescere mentre si toglie la voce, e due operazioni sulla stessa
        // casella continuano a usare lo stesso mutex.
        map.retain(|_, lock| Arc::strong_count(lock) > 1);
    }
    map.entry(dir.to_path_buf()).or_default().clone()
}

/// Blocco di cartella compatibile con `ast_lock_path` (modalità `lockfile`).
/// Si rilascia alla `drop`.
pub struct DirLock {
    lock: PathBuf,
}

impl DirLock {
    /// Prende il blocco di `dir` (che deve esistere); attende al massimo
    /// [`LOCK_TIMEOUT`], poi [`SpoolError::Busy`].
    pub fn acquire(dir: &Path) -> Result<Self, SpoolError> {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let unique = dir.join(format!(
            ".lock-ygg-{}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&unique)?;
        let lock = dir.join(LOCK_NAME);
        let mut deadline = Instant::now() + LOCK_TIMEOUT;
        let mut stale_cleared = false;
        let result = loop {
            match fs::hard_link(&unique, &lock) {
                Ok(()) => break Ok(()),
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                    if Instant::now() >= deadline {
                        if !stale_cleared && is_stale(&lock) {
                            stale_cleared = true;
                            let _ = fs::remove_file(&lock);
                            deadline = Instant::now() + LOCK_TIMEOUT;
                            continue;
                        }
                        break Err(SpoolError::Busy);
                    }
                    std::thread::sleep(Duration::from_millis(5));
                }
                Err(error) => break Err(SpoolError::Io(error)),
            }
        };
        let _ = fs::remove_file(&unique);
        result.map(|()| Self { lock })
    }
}

impl Drop for DirLock {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.lock);
    }
}

fn is_stale(lock: &Path) -> bool {
    fs::metadata(lock)
        .and_then(|metadata| metadata.modified())
        .ok()
        .and_then(|modified| SystemTime::now().duration_since(modified).ok())
        .is_some_and(|age| age > STALE_LOCK_AGE)
}

/// `msg0003.wav` -> `(3, "wav")`. Ignora tutto il resto (`.lock`, `.lock-*`).
fn parse_name(name: &str) -> Option<(u32, &str)> {
    let rest = name.strip_prefix("msg")?;
    let (digits, extension) = rest.split_once('.')?;
    if digits.is_empty() || !digits.chars().all(|c| c.is_ascii_digit()) || extension.is_empty() {
        return None;
    }
    Some((digits.parse().ok()?, extension))
}

fn scan(dir: &Path) -> io::Result<Files> {
    let mut files = Files::new();
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(files),
        Err(error) => return Err(error),
    };
    for entry in entries {
        let entry = entry?;
        let name = entry.file_name();
        if let Some((index, _)) = name.to_str().and_then(parse_name) {
            files.entry(index).or_default().push(entry.path());
        }
    }
    for group in files.values_mut() {
        group.sort();
    }
    Ok(files)
}

fn extension_of(path: &Path) -> &str {
    path.file_name()
        .and_then(|name| name.to_str())
        .and_then(parse_name)
        .map_or("", |(_, extension)| extension)
}

fn message_name(index: u32, extension: &str) -> String {
    format!("msg{index:04}.{extension}")
}

fn smallest_free(files: &Files) -> u32 {
    (0..)
        .find(|index| !files.contains_key(index))
        .unwrap_or(u32::MAX)
}

/// `(origtime, callerid, duration)` dal `.txt`; `None` se manca uno dei tre
/// o non è un numero valido.
fn parse_meta(text: &str) -> Option<(i64, String, u32)> {
    let (mut origtime, mut caller, mut duration) = (None, None, None);
    let mut in_message = false;
    for line in text.lines() {
        let line = line.trim_end_matches('\r');
        if line.starts_with(';') || line.is_empty() {
            continue;
        }
        if let Some(section) = line.strip_prefix('[') {
            in_message = section.trim_end().strip_suffix(']') == Some("message");
            continue;
        }
        if !in_message {
            continue;
        }
        if let Some((key, value)) = line.split_once('=') {
            match key.trim() {
                "origtime" => origtime = value.trim().parse::<i64>().ok(),
                "callerid" => caller = Some(value.trim().to_string()),
                "duration" => duration = value.trim().parse::<u32>().ok(),
                _ => {}
            }
        }
    }
    Some((origtime?, caller?, duration?))
}

/// Avviso (senza dati del messaggio) una sola volta per file e per processo:
/// `list` gira spesso e non deve riempire il log.
fn warn_unreadable_once(txt: &Path) {
    static SEEN: OnceLock<Mutex<std::collections::HashSet<PathBuf>>> = OnceLock::new();
    let first = {
        let mut seen = crate::util::lock_unpoisoned(SEEN.get_or_init(Default::default));
        // Al più `PROCESS_TABLE_MAX` file ricordati: oltre si ricomincia, e
        // un file già segnalato può tornare una volta nel log.
        if seen.len() >= PROCESS_TABLE_MAX {
            seen.clear();
        }
        seen.insert(txt.to_path_buf())
    };
    if first {
        tracing::warn!("metadati di un messaggio della casella illeggibili: ignorato");
    }
}

fn read_messages(mailbox: &Mailbox, folder: Folder) -> io::Result<Vec<VmMessage>> {
    let mut messages = Vec::new();
    for (index, group) in scan(&mailbox.folder_dir(folder))? {
        let Some(txt) = group
            .iter()
            .find(|path| extension_of(path).eq_ignore_ascii_case("txt"))
        else {
            continue;
        };
        let text = match fs::read(txt) {
            Ok(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
            // Cancellato fra la scansione e la lettura: non c'è più.
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            // Illeggibile (ad esempio permessi): come un `.txt` malformato,
            // salta solo questo messaggio.
            Err(_) => {
                warn_unreadable_once(txt);
                continue;
            }
        };
        let Some((origtime, caller, duration_s)) = parse_meta(&text) else {
            warn_unreadable_once(txt);
            continue;
        };
        messages.push(VmMessage {
            id: message_key(&mailbox.number, origtime, &caller, duration_s),
            folder,
            index,
            caller,
            origtime: DateTime::from_millis(origtime.saturating_mul(1000)),
            duration_s,
        });
    }
    Ok(messages)
}

/// Collega fisicamente ogni file di `group` come `msg{index}.{estensione}` in
/// `dst_dir` e poi toglie le origini. Non sostituisce mai nulla: se una
/// destinazione esiste (`AlreadyExists`) annulla i collegamenti già fatti e
/// lascia le origini dove sono.
fn move_group(group: &[PathBuf], dst_dir: &Path, index: u32) -> io::Result<()> {
    let mut linked: Vec<PathBuf> = Vec::new();
    for source in group {
        let target = dst_dir.join(message_name(index, extension_of(source)));
        if let Err(error) = fs::hard_link(source, &target) {
            for done in &linked {
                let _ = fs::remove_file(done);
            }
            return Err(error);
        }
        linked.push(target);
    }
    for source in group {
        match fs::remove_file(source) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => {
                // Rollback: le origini già tolte tornano dal collegamento
                // della destinazione (stesso file), poi si tolgono le
                // destinazioni. Nulla va perso.
                for (source, target) in group.iter().zip(&linked) {
                    if !source.exists() {
                        let _ = fs::hard_link(target, source);
                    }
                }
                for target in &linked {
                    let _ = fs::remove_file(target);
                }
                tracing::warn!("spostamento di un messaggio annullato: origine non rimovibile");
                return Err(error);
            }
        }
    }
    Ok(())
}

/// Chiude i buchi di una cartella spostando i messaggi verso il basso, in
/// ordine, come `app_voicemail`. Un messaggio la cui destinazione è occupata
/// (non dovrebbe accadere con i blocchi) resta dov'è.
fn renumber(dir: &Path) -> io::Result<()> {
    let mut expected = 0;
    for (index, group) in scan(dir)? {
        if index > expected {
            match move_group(&group, dir, expected) {
                Ok(()) => expected += 1,
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                    tracing::warn!(
                        "rinumerazione della casella: destinazione occupata, messaggio lasciato dov'è"
                    );
                    expected = index + 1;
                }
                Err(error) => return Err(error),
            }
        } else {
            expected = index + 1;
        }
    }
    Ok(())
}

/// Messaggi con il loro gruppo di file, cercando `id` in una cartella.
/// Con `id` duplicato (stessa chiave) vale la prima copia: indice più basso.
fn locate(mailbox: &Mailbox, folder: Folder, id: &str) -> io::Result<Option<(u32, Vec<PathBuf>)>> {
    let messages = read_messages(mailbox, folder)?;
    let Some(found) = messages.into_iter().find(|message| message.id == id) else {
        return Ok(None);
    };
    let mut files = scan(&mailbox.folder_dir(folder))?;
    Ok(files.remove(&found.index).map(|group| (found.index, group)))
}

/// Cartella del messaggio `id`; con `id` duplicato vince la prima copia:
/// INBOX prima di Old.
fn find_folder(mailbox: &Mailbox, id: &str) -> io::Result<Option<Folder>> {
    for folder in Folder::ALL {
        if read_messages(mailbox, folder)?
            .iter()
            .any(|message| message.id == id)
        {
            return Ok(Some(folder));
        }
    }
    Ok(None)
}

fn lock_in_process(mailbox: &Mailbox) -> Arc<Mutex<()>> {
    process_lock(&mailbox.dir)
}

/// Messaggi della casella: prima «nuovi» poi «vecchi», ciascuna cartella in
/// ordine di indice. Legge soltanto: prende il blocco interno alla casella
/// (non quello di Asterisk, che al massimo aggiunge file). Casella assente:
/// elenco vuoto. Un messaggio senza `.txt` leggibile è ignorato.
///
/// Contratto: prende solo il mutex interno al processo, non il blocco di
/// cartella. Ogni lettore dello spool nel processo (anche l'osservatore degli
/// avvisi del Task 5) deve passare da qui, per non vedere lo stato transitorio
/// a doppio collegamento di una rinumerazione.
pub fn list(mailbox: &Mailbox) -> Result<Vec<VmMessage>, SpoolError> {
    let process = lock_in_process(mailbox);
    let _guard = crate::util::lock_unpoisoned(&process);
    let mut all = Vec::new();
    for folder in Folder::ALL {
        all.extend(read_messages(mailbox, folder)?);
    }
    Ok(all)
}

/// Quale messaggio: la prima copia di `id` (vedi [`VmMessage::id`]) o la
/// riga `index` della cartella, solo se ha ancora quell'`id`.
#[derive(Clone, Copy)]
enum Target<'a> {
    First(&'a str),
    At(Folder, u32, &'a str),
}

impl Target<'_> {
    fn folder(self, mailbox: &Mailbox) -> io::Result<Option<Folder>> {
        match self {
            Target::First(id) => find_folder(mailbox, id),
            Target::At(folder, _, _) => Ok(Some(folder)),
        }
    }

    fn locate(self, mailbox: &Mailbox, folder: Folder) -> io::Result<Option<Vec<PathBuf>>> {
        match self {
            Target::First(id) => Ok(locate(mailbox, folder, id)?.map(|(_, group)| group)),
            Target::At(_, index, id) => {
                let current = read_messages(mailbox, folder)?
                    .iter()
                    .any(|message| message.index == index && message.id == id);
                if !current {
                    return Ok(None);
                }
                Ok(scan(&mailbox.folder_dir(folder))?.remove(&index))
            }
        }
    }
}

fn audio_of(mailbox: &Mailbox, target: Target<'_>) -> Result<Option<PathBuf>, SpoolError> {
    let process = lock_in_process(mailbox);
    let _guard = crate::util::lock_unpoisoned(&process);
    let Some(folder) = target.folder(mailbox)? else {
        return Ok(None);
    };
    let Some(group) = target.locate(mailbox, folder)? else {
        return Ok(None);
    };
    let audio = group
        .iter()
        .find(|path| extension_of(path).eq_ignore_ascii_case("wav"))
        .or_else(|| {
            group
                .iter()
                .find(|path| !extension_of(path).eq_ignore_ascii_case("txt"))
        });
    Ok(audio.cloned())
}

/// File audio del messaggio: il `.wav` se c'è, altrimenti il primo file che
/// non sia il `.txt`. `None` se il messaggio non c'è. Il percorso vale
/// finché un'altra operazione non rinumera la cartella. Come [`list`] prende
/// solo il mutex interno al processo, non il blocco di cartella.
pub fn audio_path(mailbox: &Mailbox, id: &str) -> Result<Option<PathBuf>, SpoolError> {
    audio_of(mailbox, Target::First(id))
}

/// Come [`audio_path`] per la riga `index` di `folder`: `None` se a
/// quell'indice non c'è più il messaggio `id` (una riga dell'elenco ormai
/// vecchia, o un altro messaggio con la stessa chiave).
pub fn audio_at(
    mailbox: &Mailbox,
    folder: Folder,
    index: u32,
    id: &str,
) -> Result<Option<PathBuf>, SpoolError> {
    audio_of(mailbox, Target::At(folder, index, id))
}

fn move_of(mailbox: &Mailbox, which: Target<'_>, target: Folder) -> Result<bool, SpoolError> {
    let process = lock_in_process(mailbox);
    let _guard = crate::util::lock_unpoisoned(&process);
    let Some(source) = which.folder(mailbox)? else {
        return Ok(false);
    };
    if source == target {
        return Ok(which.locate(mailbox, source)?.is_some());
    }
    let (source_dir, target_dir) = (mailbox.folder_dir(source), mailbox.folder_dir(target));
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o755)
        .create(&target_dir)?;
    // Stesso ordine per tutti (INBOX, poi Old): nessuno stallo.
    let (first, second) = if source == Folder::Inbox {
        (&source_dir, &target_dir)
    } else {
        (&target_dir, &source_dir)
    };
    let _first = DirLock::acquire(first)?;
    let _second = DirLock::acquire(second)?;
    let Some(group) = which.locate(mailbox, source)? else {
        return Ok(false);
    };
    let mut attempts = 0;
    loop {
        let index = smallest_free(&scan(&target_dir)?);
        match move_group(&group, &target_dir, index) {
            Ok(()) => break,
            Err(error)
                if error.kind() == io::ErrorKind::AlreadyExists && attempts < PLACE_ATTEMPTS =>
            {
                attempts += 1;
            }
            Err(error) => return Err(error.into()),
        }
    }
    renumber(&source_dir)?;
    Ok(true)
}

/// Sposta il messaggio nell'altra cartella (in coda) e rinumera quella di
/// partenza. L'`id` non cambia. Restituisce `false` se il messaggio non c'è.
/// Già nella cartella richiesta: nessuna modifica, `true`.
pub fn move_to(mailbox: &Mailbox, id: &str, target: Folder) -> Result<bool, SpoolError> {
    move_of(mailbox, Target::First(id), target)
}

/// Come [`move_to`] per la riga `index` di `folder`: `false` se a
/// quell'indice non c'è più il messaggio `id`.
pub fn move_at(
    mailbox: &Mailbox,
    folder: Folder,
    index: u32,
    id: &str,
    target: Folder,
) -> Result<bool, SpoolError> {
    move_of(mailbox, Target::At(folder, index, id), target)
}

fn delete_of(mailbox: &Mailbox, which: Target<'_>) -> Result<bool, SpoolError> {
    let process = lock_in_process(mailbox);
    let _guard = crate::util::lock_unpoisoned(&process);
    let Some(folder) = which.folder(mailbox)? else {
        return Ok(false);
    };
    let dir = mailbox.folder_dir(folder);
    let _lock = DirLock::acquire(&dir)?;
    let Some(mut group) = which.locate(mailbox, folder)? else {
        return Ok(false);
    };
    group.sort_by_key(|path| !extension_of(path).eq_ignore_ascii_case("txt"));
    for path in &group {
        match fs::remove_file(path) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
        }
    }
    renumber(&dir)?;
    Ok(true)
}

/// Cancella il messaggio (tutti i suoi file, il `.txt` per primo) e rinumera
/// la cartella senza buchi. Restituisce `false` se non c'è.
pub fn delete(mailbox: &Mailbox, id: &str) -> Result<bool, SpoolError> {
    delete_of(mailbox, Target::First(id))
}

/// Come [`delete`] per la riga `index` di `folder`: `false` se a
/// quell'indice non c'è più il messaggio `id`.
pub fn delete_at(
    mailbox: &Mailbox,
    folder: Folder,
    index: u32,
    id: &str,
) -> Result<bool, SpoolError> {
    delete_of(mailbox, Target::At(folder, index, id))
}

/// Saluti della casella registrati dal telefono (file `unavail.*`,
/// `busy.*` e `greet.*` di `app_voicemail` nella cartella della casella).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, utoipa::ToSchema)]
pub struct Greetings {
    pub unavailable: bool,
    pub busy: bool,
    pub name: bool,
}

/// Quali saluti ha la casella; casella assente: nessuno.
pub fn greetings(mailbox: &Mailbox) -> Result<Greetings, SpoolError> {
    let mut found = Greetings::default();
    let entries = match fs::read_dir(&mailbox.dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(found),
        Err(error) => return Err(error.into()),
    };
    for entry in entries {
        let name = entry?.file_name();
        let Some(stem) = name
            .to_str()
            .and_then(|name| name.split_once('.'))
            .map(|(stem, _)| stem)
        else {
            continue;
        };
        match stem {
            "unavail" => found.unavailable = true,
            "busy" => found.busy = true,
            "greet" => found.name = true,
            _ => {}
        }
    }
    Ok(found)
}

/// Sposta l'intera casella in `tenant-{slug}/deleted/{interno}-{AAAAMMGG-hhmmss}`
/// (UTC), senza cancellare nulla; è la sorte dei messaggi quando si cancella
/// l'interno. Restituisce la nuova cartella, `None` se la casella non
/// esisteva. Una cartella in arrivo mentre si sposta segue la rinomina della
/// cartella: l'operazione è atomica e non prende il blocco di Asterisk.
pub fn archive_box(mailbox: &Mailbox) -> Result<Option<PathBuf>, SpoolError> {
    let process = lock_in_process(mailbox);
    let _guard = crate::util::lock_unpoisoned(&process);
    if !mailbox.dir.is_dir() {
        return Ok(None);
    }
    let deleted = mailbox.tenant_dir.join("deleted");
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o755)
        .create(&deleted)?;
    let stamp = jiff::Timestamp::now().strftime("%Y%m%d-%H%M%S");
    let mut target = deleted.join(format!("{}-{stamp}", mailbox.number));
    let mut suffix = 0u32;
    while target.exists() {
        suffix += 1;
        target = deleted.join(format!("{}-{stamp}-{suffix}", mailbox.number));
    }
    fs::rename(&mailbox.dir, &target)?;
    Ok(Some(target))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn move_group_never_overwrites_an_existing_file() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("msg0001.txt"), "nuovo").unwrap();
        fs::write(dir.path().join("msg0001.wav"), "nuovo-audio").unwrap();
        fs::write(dir.path().join("msg0000.wav"), "occupato").unwrap();
        let group = vec![
            dir.path().join("msg0001.txt"),
            dir.path().join("msg0001.wav"),
        ];
        let error = move_group(&group, dir.path(), 0).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(
            fs::read_to_string(dir.path().join("msg0000.wav")).unwrap(),
            "occupato"
        );
        assert!(!dir.path().join("msg0000.txt").exists());
        assert!(dir.path().join("msg0001.txt").exists());
        assert!(dir.path().join("msg0001.wav").exists());
    }

    #[test]
    #[cfg(unix)]
    fn unreadable_txt_skips_only_that_message() {
        use std::os::unix::fs::PermissionsExt;
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("tenant-acme/100/INBOX");
        fs::create_dir_all(&dir).unwrap();
        for (index, caller) in ["A", "B"].iter().enumerate() {
            fs::write(
                dir.join(format!("msg{index:04}.txt")),
                format!(
                    "[message]\norigtime={}\ncallerid={caller}\nduration=3\n",
                    10 + index
                ),
            )
            .unwrap();
        }
        let unreadable = dir.join("msg0000.txt");
        fs::set_permissions(&unreadable, fs::Permissions::from_mode(0o000)).unwrap();
        // Come root la lettura riuscirebbe: il test non dimostrerebbe nulla.
        if fs::read(&unreadable).is_ok() {
            return;
        }
        let mailbox = Mailbox::new(root.path(), "acme", "100").unwrap();
        let messages = list(&mailbox).unwrap();
        assert_eq!(messages.len(), 1);
        assert_eq!(messages[0].index, 1);
    }

    #[test]
    fn dir_lock_excludes_and_releases() {
        let dir = tempfile::tempdir().unwrap();
        let first = DirLock::acquire(dir.path()).unwrap();
        assert!(dir.path().join(LOCK_NAME).exists());
        drop(first);
        assert!(!dir.path().join(LOCK_NAME).exists());
        let _again = DirLock::acquire(dir.path()).unwrap();
    }

    #[test]
    fn parse_meta_reads_the_message_section() {
        let text = ";\n[message]\norigtime=10\ncallerid=\"B\" <200>\nduration=4\nflag=\n";
        assert_eq!(parse_meta(text), Some((10, "\"B\" <200>".to_string(), 4)));
        assert_eq!(parse_meta("[message]\norigtime=x\n"), None);
    }

    #[test]
    fn mailbox_rejects_path_tricks() {
        let root = Path::new("/spool");
        assert!(Mailbox::new(root, "acme", "100").is_ok());
        assert!(Mailbox::new(root, "..", "100").is_err());
        assert!(Mailbox::new(root, "acme", "../100").is_err());
        assert!(Mailbox::new(root, "acme", "").is_err());
    }
}
