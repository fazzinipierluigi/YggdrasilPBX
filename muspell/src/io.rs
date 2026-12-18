//! Cornici verso e dal server su stdin e stdout (§9.2): le sole vie d'uscita
//! del processo. Nessun file, nessun socket.

use std::io::Write;

use yggdrasil_sandbox::frame::{self, FrameError};
use yggdrasil_sandbox::proto::{ChildMsg, ServerMsg};

/// Errore del canale. Salvo [`IoError::TooLarge`] (messaggio dello script
/// troppo grande, che diventa un errore per lo script) non ha rimedio: il
/// server è sparito o ha mandato qualcosa fuori protocollo, e `muspell` esce.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IoError {
    /// Scrittura su stdout non riuscita.
    Write,
    /// Cornice da scrivere oltre 1 MiB.
    TooLarge,
    /// Cornice in ingresso troncata, troppo grande o non conforme.
    Read(FrameError),
}

/// Scrive un messaggio su stdout come cornice.
pub fn send(msg: &ChildMsg) -> Result<(), IoError> {
    let bytes = frame::encode(msg).map_err(|e| match e {
        FrameError::TooLarge => IoError::TooLarge,
        _ => IoError::Write,
    })?;
    let mut out = std::io::stdout().lock();
    out.write_all(&bytes).map_err(|_| IoError::Write)?;
    out.flush().map_err(|_| IoError::Write)
}

/// Legge il prossimo messaggio del server da stdin.
pub fn recv() -> Result<ServerMsg, IoError> {
    let mut input = std::io::stdin().lock();
    let json = frame::read_sync(&mut input).map_err(IoError::Read)?;
    frame::decode(&json).map_err(IoError::Read)
}
