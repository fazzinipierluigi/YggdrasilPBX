//! Lettura in coda e in tempo reale dei file di log.

use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

/// Lunghezza massima in byte di una riga restituita.
pub const MAX_LINE: usize = 4096;
/// Massimo di byte letti dalla coda del file per trovare le ultime righe.
const MAX_TAIL_WINDOW: u64 = 16 * 1024 * 1024;
/// Massimo di byte letti da una sola `poll` di aggiunte.
const MAX_POLL_READ: u64 = 1024 * 1024;
const BLOCK: u64 = 64 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LogChunk {
    /// Il file non esiste (ancora o più).
    Missing,
    /// Righe nuove. Con `reset` chi legge scarta quelle che ha già: il file
    /// è stato ruotato o troncato (o è la prima lettura).
    Lines { lines: Vec<String>, reset: bool },
}

fn to_line(mut bytes: &[u8]) -> String {
    if bytes.last() == Some(&b'\r') {
        bytes = &bytes[..bytes.len() - 1];
    }
    let cut = bytes.len().min(MAX_LINE);
    String::from_utf8_lossy(&bytes[..cut]).into_owned()
}

fn open_if_exists(path: &Path) -> io::Result<Option<File>> {
    match File::open(path) {
        Ok(f) => Ok(Some(f)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

/// Ultime `n` righe (in byte) dei primi `len` byte del file, e
/// se l'ultimo byte è un `\n`.
fn tail_raw(file: &mut File, len: u64, n: usize) -> io::Result<(Vec<Vec<u8>>, bool)> {
    if len == 0 || n == 0 {
        let ends_nl = len == 0;
        return Ok((Vec::new(), ends_nl));
    }
    let mut window: Vec<u8> = Vec::new();
    let mut start = len;
    let mut newlines = 0usize;
    while start > 0 && newlines <= n && (len - start) < MAX_TAIL_WINDOW {
        let step = BLOCK.min(start);
        start -= step;
        file.seek(SeekFrom::Start(start))?;
        let mut block = vec![0u8; step as usize];
        file.read_exact(&mut block)?;
        newlines += block.iter().filter(|b| **b == b'\n').count();
        block.extend_from_slice(&window);
        window = block;
    }
    let ends_nl = window.last() == Some(&b'\n');
    let mut parts: Vec<&[u8]> = window.split(|b| *b == b'\n').collect();
    if ends_nl {
        parts.pop();
    }
    if start > 0 && !parts.is_empty() {
        // la prima riga è tagliata dalla finestra
        parts.remove(0);
    }
    let skip = parts.len().saturating_sub(n);
    Ok((parts[skip..].iter().map(|p| p.to_vec()).collect(), ends_nl))
}

/// Ultime `n` righe del file; `None` se non esiste.
pub fn tail_lines(path: &Path, n: usize) -> io::Result<Option<Vec<String>>> {
    let Some(mut file) = open_if_exists(path)? else {
        return Ok(None);
    };
    let len = file.metadata()?.len();
    let (raw, _) = tail_raw(&mut file, len, n)?;
    Ok(Some(raw.iter().map(|l| to_line(l)).collect()))
}

/// Segue un file di log: la prima `poll` (e ogni rotazione o troncamento)
/// restituisce le ultime `initial` righe con `reset`, le successive solo le
/// righe aggiunte. Una riga finale senza `\n` aspetta di essere completata.
#[derive(Debug)]
pub struct LogFollower {
    path: PathBuf,
    initial: usize,
    /// Inode e posizione letta del file in corso; `None` prima della prima
    /// lettura e quando il file manca.
    state: Option<(u64, u64)>,
    pending: Vec<u8>,
}

impl LogFollower {
    pub fn open(path: PathBuf, initial: usize) -> Self {
        Self {
            path,
            initial,
            state: None,
            pending: Vec::new(),
        }
    }

    pub fn poll(&mut self) -> io::Result<LogChunk> {
        let Some(mut file) = open_if_exists(&self.path)? else {
            self.state = None;
            self.pending.clear();
            return Ok(LogChunk::Missing);
        };
        let meta = file.metadata()?;
        let (ino, len) = (meta.ino(), meta.len());
        match self.state {
            Some((known_ino, pos)) if known_ino == ino && len >= pos => {
                if len == pos {
                    return Ok(LogChunk::Lines {
                        lines: Vec::new(),
                        reset: false,
                    });
                }
                let want = (len - pos).min(MAX_POLL_READ);
                file.seek(SeekFrom::Start(pos))?;
                let mut data = Vec::new();
                file.take(want).read_to_end(&mut data)?;
                self.state = Some((ino, pos + data.len() as u64));
                Ok(LogChunk::Lines {
                    lines: self.split_complete(data),
                    reset: false,
                })
            }
            _ => {
                let (mut raw, ends_nl) = tail_raw(&mut file, len, self.initial)?;
                self.pending.clear();
                if !ends_nl && let Some(last) = raw.pop() {
                    self.pending = last;
                    self.pending.truncate(MAX_LINE);
                }
                self.state = Some((ino, len));
                Ok(LogChunk::Lines {
                    lines: raw.iter().map(|l| to_line(l)).collect(),
                    reset: true,
                })
            }
        }
    }

    /// Aggiunge `data` alla riga in sospeso e restituisce le righe complete.
    fn split_complete(&mut self, data: Vec<u8>) -> Vec<String> {
        let mut buf = std::mem::take(&mut self.pending);
        buf.extend_from_slice(&data);
        let mut out = Vec::new();
        let mut rest: &[u8] = &buf;
        while let Some(i) = rest.iter().position(|b| *b == b'\n') {
            out.push(to_line(&rest[..i]));
            rest = &rest[i + 1..];
        }
        self.pending = rest.to_vec();
        self.pending.truncate(MAX_LINE);
        out
    }
}
