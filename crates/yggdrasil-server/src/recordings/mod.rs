//! Registrazioni delle chiamate: metadati dal registro chiamate, file e
//! conservazione. Vedi `docs/superpowers/specs/2026-11-30-phase2-recordings-design.md`,
//! §5-§7.
//!
//! Le regole scrivono già in `recordings/<tenant>/<AAAA>/<MM>/<GG>/`; i
//! tratti del tasto `*1` nascono in `spool/monitor` e le sale in
//! `spool/recording`: il collettore li sposta con un `rename` (stesso
//! filesystem, date in UTC dalla fine del tratto) senza mai sovrascrivere
//! un file. `RecordingMeta::file` è il percorso finale, relativo alla
//! radice. La pulizia oraria ([`purge`]) guarda la radice e anche i due
//! spool: un file che il collettore non ha raccolto vi resterebbe per
//! sempre. Nessun log con numeri o nomi.

pub mod purge;
pub mod rest;

pub use purge::{PurgeReport, check_present, purge_spools, purge_tenant, run_recording_purge};

use crate::cdr::collector::RawRecording;
use mongodb::Database;
use mongodb::bson::DateTime;
use std::io::{Read, Seek, SeekFrom};
use std::os::unix::fs::DirBuilderExt;
use std::path::{Component, Path, PathBuf};
use yggdrasil_telephony::cdr::number::normalize;
use yggdrasil_telephony::cdr::record::{CdrRecord, Step};
use yggdrasil_telephony::queue::list_queues;
use yggdrasil_telephony::recording::{
    RecordingMeta, RecordingOrigin, insert_recording, recording_dir,
};

/// Radice delle registrazioni: `<data_dir>/asterisk-var/recordings`.
pub fn recordings_root(data_dir: &Path) -> PathBuf {
    data_dir.join("asterisk-var").join("recordings")
}

/// Cartella dei tratti del tasto in chiamata: `<astspooldir>/monitor`.
pub fn monitor_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("asterisk-var").join("spool").join("monitor")
}

/// Cartella delle registrazioni ARI (le sale): `<astspooldir>/recording`.
pub fn room_spool_dir(data_dir: &Path) -> PathBuf {
    data_dir
        .join("asterisk-var")
        .join("spool")
        .join("recording")
}

/// Cartelle del disco che servono al collettore.
#[derive(Debug, Clone)]
pub struct RecordingPaths {
    pub root: PathBuf,
    pub monitor: PathBuf,
    pub room_spool: PathBuf,
}

impl RecordingPaths {
    pub fn from_data_dir(data_dir: &Path) -> Self {
        Self {
            root: recordings_root(data_dir),
            monitor: monitor_dir(data_dir),
            room_spool: room_spool_dir(data_dir),
        }
    }
}

/// Percorso assoluto del file di `file` (relativo alla radice) se sta sotto
/// `root/<slug>`: rifiuta percorsi assoluti, `..`, `.` e i file il cui
/// percorso reale (symlink compresi) esce dalla cartella del tenant. Il file
/// può anche non esistere.
pub fn tenant_audio_file(root: &Path, slug: &str, file: &str) -> Option<PathBuf> {
    let relative = Path::new(file);
    let mut components = relative.components();
    let first = components.next()?;
    if first != Component::Normal(slug.as_ref()) {
        return None;
    }
    let mut depth = 0;
    for component in components {
        if !matches!(component, Component::Normal(_)) {
            return None;
        }
        depth += 1;
    }
    if depth == 0 {
        return None;
    }
    let joined = root.join(relative);
    // Un symlink (del file o di una cartella) che porta fuori dal tenant.
    if std::fs::symlink_metadata(&joined).is_ok() {
        let base = std::fs::canonicalize(root.join(slug)).ok()?;
        let real = std::fs::canonicalize(&joined).ok()?;
        if !real.starts_with(&base) {
            return None;
        }
    }
    Some(joined)
}

/// Come [`tenant_audio_file`], con il tenant letto dal primo componente del
/// percorso: serve a chi ha solo i metadati. Chi conosce il tenant (la
/// pulizia, l'ascolto) usa [`tenant_audio_file`], che rifiuta i metadati di
/// un altro tenant.
pub fn audio_file(root: &Path, meta: &RecordingMeta) -> Option<PathBuf> {
    let slug = match Path::new(&meta.file).components().next()? {
        Component::Normal(first) => first.to_str()?.to_string(),
        _ => return None,
    };
    tenant_audio_file(root, &slug, &meta.file)
}

/// Sposta `source` in `root/<slug>/<AAAA>/<MM>/<GG>/` (date in UTC di
/// `ended_at`) e restituisce il percorso relativo alla radice. Non
/// sovrascrive mai: se il nome c'è già aggiunge `-2`, `-3`, ... Con un file
/// già al suo posto non fa nulla.
pub fn move_into_tenant(
    root: &Path,
    slug: &str,
    source: &Path,
    ended_at: DateTime,
) -> std::io::Result<String> {
    let invalid =
        |text: &str| std::io::Error::new(std::io::ErrorKind::InvalidInput, text.to_string());
    let name = source
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| invalid("nome del file non valido"))?;
    let relative_dir = recording_dir(slug, ended_at);
    let dir = root.join(&relative_dir);
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&dir)?;
    if source.parent() == Some(dir.as_path()) {
        return Ok(relative_dir.join(name).display().to_string());
    }
    let (stem, extension) = match name.rsplit_once('.') {
        Some((stem, extension)) => (stem, format!(".{extension}")),
        None => (name, String::new()),
    };
    for attempt in 1..=1000u32 {
        let candidate = if attempt == 1 {
            name.to_string()
        } else {
            format!("{stem}-{attempt}{extension}")
        };
        // `hard_link` fallisce se la destinazione esiste: niente
        // sovrascritture neppure in gara con un altro collettore.
        match std::fs::hard_link(source, dir.join(&candidate)) {
            Ok(()) => {
                if std::fs::remove_file(source).is_err() {
                    tracing::warn!(
                        "registrazioni: file di origine non rimosso dopo lo spostamento"
                    );
                }
                return Ok(relative_dir.join(candidate).display().to_string());
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
    }
    Err(invalid("troppi file con lo stesso nome"))
}

/// Sposta il file di una sala da `spool/recording` alla cartella del tenant;
/// `name` è il percorso relativo allo spool (`<tenant>/AAAA/MM/GG/<nome>.wav`,
/// senza `..`). Per il Task 5, a `RecordingFinished`.
pub fn move_room_recording(
    paths: &RecordingPaths,
    slug: &str,
    name: &str,
    ended_at: DateTime,
) -> std::io::Result<String> {
    let relative = Path::new(name.trim_start_matches('/'));
    let clean = relative
        .components()
        .all(|c| matches!(c, Component::Normal(_)))
        && relative.file_name().is_some();
    if !clean {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "percorso della registrazione non valido",
        ));
    }
    move_into_tenant(
        &paths.root,
        slug,
        &paths.room_spool.join(relative),
        ended_at,
    )
}

/// Sala registrata da salvare.
#[derive(Debug, Clone)]
pub struct RoomRecording<'a> {
    /// Numero della sala.
    pub number: &'a str,
    /// Nome della sala.
    pub name: &'a str,
    /// File nello spool, relativo a `spool/recording` (con l'estensione).
    pub spool_file: &'a str,
    pub started_at: DateTime,
    /// `CALLERID(num)` di chi è entrato durante il tratto.
    pub numbers: &'a [String],
    /// `linkedid` del primo partecipante; vuoto se non noto.
    pub linkedid: &'a str,
    /// File già spostato da un tentativo precedente (relativo alla radice
    /// delle registrazioni): non si cerca più nello spool.
    pub moved: Option<&'a str>,
}

/// Esito di [`store_room_recording`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RoomStore {
    /// Metadati salvati (o già presenti per quel file).
    Stored,
    /// Il file non si è spostato: è ancora nello spool, se c'è.
    NotMoved,
    /// File spostato in `file` (relativo alla radice), metadati non salvati.
    NotSaved { file: String },
}

fn push_unique(list: &mut Vec<String>, value: &str) {
    if !value.is_empty() && !list.iter().any(|existing| existing == value) {
        list.push(value.to_string());
    }
}

/// Divide i numeri dei partecipanti di una sala con le regole del registro
/// chiamate (`cdr::writer`): gli interni veri del tenant vanno negli interni
/// (la ricerca per interno è permessa a chi non vede i numeri, quindi solo
/// interni veri: nessun oracolo); i numeri propri del tenant (code, DID,
/// CallerID di rotte, trunk e interni) in nessuno dei due; ogni altro numero
/// è esterno, grezzo ed E.164, solo fra i numeri di ricerca.
async fn classify_parties(db: &Database, numbers: &[String]) -> (Vec<String>, Vec<String>) {
    let mut extensions = Vec::new();
    let mut search_numbers = Vec::new();
    if numbers.is_empty() {
        return (extensions, search_numbers);
    }
    let read = tokio::try_join!(
        yggdrasil_telephony::extension::list_extensions(db),
        yggdrasil_telephony::settings::get_settings(db),
        list_queues(db),
        yggdrasil_telephony::route::list_inbound_routes(db),
        yggdrasil_telephony::route::list_outbound_routes(db),
        yggdrasil_telephony::trunk::list_trunks(db),
    );
    let Ok((tenant_extensions, settings, queues, inbound, outbound, trunks)) = read else {
        tracing::warn!("registrazioni: dati del tenant non letti; sala senza parti");
        return (extensions, search_numbers);
    };
    let country = settings.default_country.as_str();
    let mut own: std::collections::HashSet<String> = std::collections::HashSet::new();
    let own_numbers = queues
        .iter()
        .map(|q| q.number.as_str())
        .chain(
            inbound
                .iter()
                .map(|r| r.did.as_str())
                .filter(|did| *did != "any"),
        )
        .chain(outbound.iter().filter_map(|r| r.caller_id.as_deref()))
        .chain(trunks.iter().filter_map(|t| t.caller_id.as_deref()))
        .chain(
            tenant_extensions
                .iter()
                .filter_map(|e| e.outbound_caller_id.as_deref()),
        );
    for number in own_numbers {
        own.insert(number.to_string());
        if let Some(e164) = normalize(number, country).e164 {
            own.insert(e164);
        }
    }
    for number in numbers {
        if tenant_extensions.iter().any(|e| e.number == *number) {
            push_unique(&mut extensions, number);
            continue;
        }
        let normalized = normalize(number, country);
        let is_own = own.contains(number.as_str())
            || normalized
                .e164
                .as_ref()
                .is_some_and(|e164| own.contains(e164));
        if is_own {
            continue;
        }
        push_unique(&mut search_numbers, &normalized.raw);
        if let Some(e164) = &normalized.e164 {
            push_unique(&mut search_numbers, e164);
        }
    }
    (extensions, search_numbers)
}

/// Sposta il file di una sala registrata nella cartella del tenant (se
/// [`RoomRecording::moved`] non dice che lo è già) e ne salva i metadati
/// (origine `Conference`); la fine è la modifica del file. Un errore è un
/// `debug` senza numeri: chi chiama riprova con l'esito.
pub async fn store_room_recording(
    db: &Database,
    slug: &str,
    paths: &RecordingPaths,
    room: &RoomRecording<'_>,
) -> RoomStore {
    let source = match room.moved {
        Some(file) => paths.root.join(file),
        None => paths
            .room_spool
            .join(room.spool_file.trim_start_matches('/')),
    };
    let modified_ms = std::fs::metadata(&source)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX));
    let ended_ms = modified_ms
        .unwrap_or_else(|| DateTime::now().timestamp_millis())
        .max(room.started_at.timestamp_millis());
    let ended_at = DateTime::from_millis(ended_ms);
    let file = match room.moved {
        Some(file) => file.to_string(),
        None => match move_room_recording(paths, slug, room.spool_file, ended_at) {
            Ok(file) => file,
            Err(_) => {
                tracing::debug!(
                    tenant = slug,
                    room = room.number,
                    "registrazioni: file della sala non spostato"
                );
                return RoomStore::NotMoved;
            }
        },
    };
    let path = paths.root.join(&file);
    let size_bytes = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
    let duration_s = wav_duration_s(&path).unwrap_or_else(|| {
        u32::try_from((ended_ms - room.started_at.timestamp_millis()).max(0) / 1000).unwrap_or(0)
    });
    let (extensions, search_numbers) = classify_parties(db, room.numbers).await;
    let meta = RecordingMeta {
        id: uuid::Uuid::new_v4().to_string(),
        // Una sala non è una chiamata: il `linkedid` del primo partecipante.
        linkedid: room.linkedid.to_string(),
        origin: RecordingOrigin::Conference {
            id: room.number.to_string(),
            name: room.name.to_string(),
        },
        file: file.clone(),
        started_at: room.started_at,
        ended_at,
        duration_s,
        size_bytes,
        caller: String::new(),
        called: String::new(),
        extensions,
        search_numbers,
        missing: false,
    };
    let mut inserted = insert_recording(db, &meta).await;
    if inserted.is_err() {
        inserted = insert_recording(db, &meta).await;
    }
    match inserted {
        Ok(_) => RoomStore::Stored,
        Err(_) => {
            tracing::debug!(
                tenant = slug,
                room = room.number,
                "registrazioni: metadati della sala non salvati"
            );
            RoomStore::NotSaved { file }
        }
    }
}

/// Intervallo fra due letture della dimensione in [`settled_size`].
const SETTLE_STEP: std::time::Duration = std::time::Duration::from_millis(300);
/// Attesa massima in [`settled_size`].
const SETTLE_MAX: std::time::Duration = std::time::Duration::from_secs(5);
/// Un file non modificato da almeno tanto è chiuso: [`settled_size`] non
/// aspetta.
const SETTLE_QUIET: std::time::Duration = std::time::Duration::from_secs(1);

/// Dimensione del file quando smette di crescere: il record della chiamata
/// può arrivare mentre `MixMonitor` scrive ancora gli ultimi blocchi e
/// l'intestazione. Un file non modificato da [`SETTLE_QUIET`] è chiuso e si
/// legge subito; altrimenti due letture uguali a [`SETTLE_STEP`] di
/// distanza, al più [`SETTLE_MAX`] (poi un `warn` e l'ultima dimensione
/// letta). `None` se il file non c'è.
pub async fn settled_size(path: &Path) -> Option<u64> {
    let first = tokio::fs::metadata(path).await.ok()?;
    let mut last = first.len();
    let quiet = first
        .modified()
        .ok()
        .and_then(|modified| std::time::SystemTime::now().duration_since(modified).ok())
        .is_some_and(|age| age >= SETTLE_QUIET);
    if quiet {
        return Some(last);
    }
    let started = tokio::time::Instant::now();
    loop {
        if started.elapsed() >= SETTLE_MAX {
            tracing::warn!("registrazioni: il file cresce ancora dopo l'attesa massima");
            break;
        }
        tokio::time::sleep(SETTLE_STEP).await;
        let now = tokio::fs::metadata(path).await.ok()?.len();
        if now == last {
            break;
        }
        last = now;
    }
    Some(last)
}

/// Durata in secondi di un WAV PCM dall'intestazione; con la dimensione dei
/// dati non ancora scritta (file aperto) usa la dimensione del file.
fn wav_duration_s(path: &Path) -> Option<u32> {
    let mut file = std::fs::File::open(path).ok()?;
    let length = file.metadata().ok()?.len();
    let mut header = [0u8; 12];
    file.read_exact(&mut header).ok()?;
    if &header[0..4] != b"RIFF" || &header[8..12] != b"WAVE" {
        return None;
    }
    let mut byte_rate = None;
    let mut position = 12u64;
    for _ in 0..16 {
        file.seek(SeekFrom::Start(position)).ok()?;
        let mut chunk = [0u8; 8];
        file.read_exact(&mut chunk).ok()?;
        let size = u64::from(u32::from_le_bytes(chunk[4..8].try_into().ok()?));
        match &chunk[0..4] {
            b"fmt " => {
                let mut fmt = [0u8; 12];
                file.read_exact(&mut fmt).ok()?;
                byte_rate = Some(u64::from(u32::from_le_bytes(fmt[8..12].try_into().ok()?)));
            }
            b"data" => {
                let available = length.saturating_sub(position + 8);
                let data = if size == 0 || size > available {
                    available
                } else {
                    size
                };
                let rate = byte_rate.filter(|r| *r > 0)?;
                return u32::try_from((data + rate / 2) / rate).ok();
            }
            _ => {}
        }
        position += 8 + size + (size & 1);
    }
    None
}

/// Un passo `recording` per tratto del tasto (spec §7). Il marcatore del
/// tasto arriva una volta per lato autorizzato, dall'hangup handler, e i
/// tratti si conoscono solo dai file in `monitor`: prima di scrivere il
/// record il passo di ogni marcatore `on_demand` diventa un passo per tratto,
/// all'istante d'inizio del tratto (`call_start_ms` è l'inizio della
/// chiamata). Come in [`store_call_recordings`], un tratto va al primo
/// marcatore che lo trova. Un marcatore senza tratti (il `*1` non è mai
/// stato premuto, o ha dato il bip d'errore perché registrava una regola)
/// non lascia passi.
pub fn expand_on_demand_steps(
    steps: &mut Vec<Step>,
    call_start_ms: i64,
    monitor: &Path,
    raws: &[RawRecording],
) {
    let mut claimed: std::collections::HashSet<PathBuf> = std::collections::HashSet::new();
    let mut starts: std::collections::HashMap<usize, Vec<i64>> = std::collections::HashMap::new();
    for raw in raws.iter().filter(|raw| raw.origin == "on_demand") {
        let Some(index) = steps.iter().enumerate().position(|(i, step)| {
            !starts.contains_key(&i)
                && step.kind == "recording"
                && step.detail.as_deref() == Some("tasto")
                && step.subject == raw.subject
        }) else {
            continue;
        };
        let found = on_demand_files(monitor, raw)
            .into_iter()
            .filter(|(path, _, _)| claimed.insert(path.clone()))
            .map(|(_, started_ms, _)| (started_ms - call_start_ms).max(0))
            .collect();
        starts.insert(index, found);
    }
    if starts.is_empty() {
        return;
    }
    let old = std::mem::take(steps);
    for (index, step) in old.into_iter().enumerate() {
        match starts.get(&index) {
            None => steps.push(step),
            Some(offsets) => steps.extend(offsets.iter().map(|offset| Step {
                offset_ms: *offset,
                ..step.clone()
            })),
        }
    }
    steps.sort_by_key(|step| step.offset_ms);
}

/// [`expand_on_demand_steps`] fuori dal runtime (`spawn_blocking`): legge
/// la cartella del tasto con `std::fs`. Se il task non finisce i passi
/// restano quelli di prima.
pub async fn expand_on_demand_steps_async(
    steps: &mut Vec<Step>,
    call_start_ms: i64,
    monitor: &Path,
    raws: &[RawRecording],
) {
    if !raws.iter().any(|raw| raw.origin == "on_demand") {
        return;
    }
    let mut expanded = steps.clone();
    let (monitor, raws) = (monitor.to_path_buf(), raws.to_vec());
    let task = tokio::task::spawn_blocking(move || {
        expand_on_demand_steps(&mut expanded, call_start_ms, &monitor, &raws);
        expanded
    });
    match task.await {
        Ok(expanded) => *steps = expanded,
        Err(_) => tracing::warn!("registrazioni: passi del tasto non letti"),
    }
}

/// Tratto da salvare, con il file già al suo posto.
struct Segment {
    raw_index: usize,
    file: String,
    started_ms: i64,
    ended_ms: i64,
}

/// Cerca nello spool del tasto i tratti di `linkedid`
/// (`<linkedid>-<epoch>-od.wav`), con inizio dal nome e fine dalla modifica
/// del file (per l'ultimo, l'istante dell'evento).
fn on_demand_files(monitor: &Path, raw: &RawRecording) -> Vec<(PathBuf, i64, i64)> {
    let Some(linkedid) = raw.linkedid.as_deref() else {
        return Vec::new();
    };
    let last_name = raw
        .last
        .as_deref()
        .and_then(|l| Path::new(l).file_name())
        .map(|n| n.to_os_string());
    let Ok(entries) = std::fs::read_dir(monitor) else {
        return Vec::new();
    };
    let mut found = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(text) = name.to_str() else { continue };
        let Some(epoch) = text
            .strip_prefix(linkedid)
            .and_then(|rest| rest.strip_prefix('-'))
            .and_then(|rest| rest.strip_suffix("-od.wav"))
            .and_then(|epoch| epoch.parse::<i64>().ok())
        else {
            continue;
        };
        let started_ms = epoch * 1000;
        let modified_ms = entry
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX));
        let ended_ms = if last_name.as_deref() == Some(name.as_os_str()) {
            raw.end_s * 1000
        } else {
            modified_ms.unwrap_or(raw.end_s * 1000)
        };
        found.push((entry.path(), started_ms, ended_ms.max(started_ms)));
    }
    found.sort_by_key(|(path, started, _)| (*started, path.clone()));
    found
}

/// Tratti di una chiamata con il file al suo posto: sposta quelli del tasto
/// da `spool/monitor` e controlla quelli delle regole. Solo `std::fs`: gira
/// in `spawn_blocking`.
fn collect_segments(
    slug: &str,
    linkedid: &str,
    paths: &RecordingPaths,
    raws: &[RawRecording],
) -> Vec<Segment> {
    let mut segments: Vec<Segment> = Vec::new();
    for (raw_index, raw) in raws.iter().enumerate() {
        if raw.origin == "on_demand" {
            for (source, started_ms, ended_ms) in on_demand_files(&paths.monitor, raw) {
                match move_into_tenant(&paths.root, slug, &source, DateTime::from_millis(ended_ms))
                {
                    Ok(file) => segments.push(Segment {
                        raw_index,
                        file,
                        started_ms,
                        ended_ms,
                    }),
                    Err(_) => tracing::warn!(
                        tenant = slug,
                        linkedid,
                        "registrazioni: tratto del tasto non spostato"
                    ),
                }
            }
        } else if let (Some(file), Some(start_s)) = (raw.file.as_deref(), raw.start_s) {
            // Percorsi reali: `data_dir` può essere relativo, avere `..` o
            // passare da un symlink.
            let relative = std::fs::canonicalize(file).ok().and_then(|real| {
                let base = std::fs::canonicalize(&paths.root).ok()?;
                real.strip_prefix(base).ok()?.to_str().map(str::to_string)
            });
            let ok = relative
                .as_deref()
                .and_then(|r| tenant_audio_file(&paths.root, slug, r).map(|_| r.to_string()));
            match ok {
                Some(relative) if paths.root.join(&relative).is_file() => segments.push(Segment {
                    raw_index,
                    file: relative,
                    started_ms: start_s * 1000,
                    ended_ms: (raw.end_s * 1000).max(start_s * 1000),
                }),
                _ => tracing::warn!(
                    tenant = slug,
                    linkedid,
                    "registrazioni: file della regola non trovato o fuori dal tenant"
                ),
            }
        }
    }
    segments
}

/// Dimensione a file fermo ([`settled_size`]) e durata di un tratto; `None`
/// se il file non c'è.
async fn measure(path: PathBuf, segment: &Segment) -> Option<(u64, u32)> {
    let size = settled_size(&path).await?;
    let fallback =
        u32::try_from((segment.ended_ms - segment.started_ms).max(0) / 1000).unwrap_or(0);
    let duration_s = tokio::task::spawn_blocking(move || wav_duration_s(&path))
        .await
        .ok()
        .flatten()
        .unwrap_or(fallback);
    Some((size, duration_s))
}

/// Salva i metadati dei tratti registrati di una chiamata conclusa: le regole
/// hanno il file già in `recordings/<tenant>`, quelli del tasto si spostano da
/// `spool/monitor`. Un file che non si trova o un errore su un tratto non
/// fermano gli altri. I file si toccano fuori dal runtime e le attese dei
/// tratti ([`settled_size`]) vanno in parallelo: una chiamata con molti
/// tratti non aspetta la somma. Restituisce quanti metadati ha salvato.
pub async fn store_call_recordings(
    db: &Database,
    slug: &str,
    paths: &RecordingPaths,
    record: &CdrRecord,
    raws: &[RawRecording],
) -> usize {
    if raws.is_empty() {
        return 0;
    }
    let queue_names: std::collections::HashMap<String, String> = list_queues(db)
        .await
        .map(|queues| {
            queues
                .into_iter()
                .map(|q| (q.number, q.display_name))
                .collect()
        })
        .unwrap_or_default();
    let segments = {
        let (slug, linkedid) = (slug.to_string(), record.id.clone());
        let (paths, raws) = (paths.clone(), raws.to_vec());
        tokio::task::spawn_blocking(move || collect_segments(&slug, &linkedid, &paths, &raws)).await
    };
    let Ok(segments) = segments else {
        tracing::error!(
            tenant = slug,
            linkedid = record.id,
            "registrazioni: tratti della chiamata non letti"
        );
        return 0;
    };
    let measured = futures::future::join_all(
        segments
            .iter()
            .map(|segment| measure(paths.root.join(&segment.file), segment)),
    )
    .await;
    let mut stored = 0;
    for (segment, measured) in segments.into_iter().zip(measured) {
        let Some(raw) = raws.get(segment.raw_index) else {
            continue;
        };
        let Some((size, duration_s)) = measured else {
            continue;
        };
        let origin = match raw.origin.as_str() {
            "inbound_route" => RecordingOrigin::InboundRoute {
                id: raw.subject.clone(),
                name: raw.subject.clone(),
            },
            "outbound_route" => RecordingOrigin::OutboundRoute {
                id: raw.subject.clone(),
                name: raw.subject.clone(),
            },
            "queue" => RecordingOrigin::Queue {
                id: raw.subject.clone(),
                name: queue_names
                    .get(&raw.subject)
                    .cloned()
                    .unwrap_or_else(|| raw.subject.clone()),
            },
            "extension" => RecordingOrigin::Extension {
                number: raw.subject.clone(),
            },
            _ => RecordingOrigin::OnDemand {
                extension: raw.subject.clone(),
            },
        };
        let meta = RecordingMeta {
            id: uuid::Uuid::new_v4().to_string(),
            linkedid: record.id.clone(),
            origin,
            file: segment.file,
            started_at: DateTime::from_millis(segment.started_ms),
            ended_at: DateTime::from_millis(segment.ended_ms),
            duration_s,
            size_bytes: size,
            caller: record.caller.number.clone(),
            called: record.callee.number.clone(),
            extensions: record.search_extensions.clone(),
            search_numbers: record.search_numbers.clone(),
            missing: false,
        };
        // Un solo nuovo tentativo: senza metadati il file resterebbe orfano
        // fino alla pulizia.
        let mut inserted = insert_recording(db, &meta).await;
        if inserted.is_err() {
            inserted = insert_recording(db, &meta).await;
        }
        match inserted {
            Ok(true) => stored += 1,
            Ok(false) => {}
            Err(_) => tracing::error!(
                tenant = slug,
                linkedid = record.id,
                "registrazioni: metadati non salvati"
            ),
        }
    }
    stored
}
