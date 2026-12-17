//! Porte del motore (spec §7, §12): chiamata, rete in uscita e portafoglio.
//! Il motore non conosce ARI né `webhooks::net`: il server le implementa e i
//! test le sostituiscono con porte finte. I futuri sono `BoxFuture`, come
//! `SecretReferences`.

use crate::error::StepErrorCode;
use crate::http::{HttpReply, PreparedRequest};
use futures::future::BoxFuture;
use std::time::Duration;
use yggdrasil_vault::SecretValue;

/// Errore della porta della chiamata.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CallError {
    /// L'audio non c'è più nella libreria.
    SoundMissing,
    /// Qualunque altro errore ARI.
    Call,
}

impl CallError {
    /// Il codice con cui il passo fallisce.
    pub fn code(self) -> StepErrorCode {
        match self {
            CallError::SoundMissing => StepErrorCode::SoundMissing,
            CallError::Call => StepErrorCode::Call,
        }
    }
}

/// Il canale del chiamante. Un futuro lasciato cadere deve fermare
/// l'operazione in corso (audio fermato): il motore annulla così i passi al
/// riaggancio e allo scadere del tempo complessivo.
pub trait CallPort: Send + Sync {
    fn answer(&self) -> BoxFuture<'_, Result<(), CallError>>;
    /// Riproduce `sound`; con `stop_on_digit` si ferma alla prima cifra e la
    /// restituisce.
    fn play(
        &self,
        sound: &str,
        stop_on_digit: bool,
    ) -> BoxFuture<'_, Result<Option<char>, CallError>>;
    /// Prossima cifra, `None` allo scadere di `timeout`.
    fn next_digit(&self, timeout: Duration) -> BoxFuture<'_, Result<Option<char>, CallError>>;
    /// Si risolve quando il chiamante riaggancia.
    fn hung_up(&self) -> BoxFuture<'_, ()>;
}

/// La rete in uscita. Non segue i reindirizzamenti; risposta al più
/// [`crate::limits::MAX_RESPONSE_BYTES`], oltre `too_large`.
pub trait HttpPort: Send + Sync {
    fn send(
        &self,
        request: PreparedRequest,
        timeout: Duration,
    ) -> BoxFuture<'_, Result<HttpReply, StepErrorCode>>;
}

/// Il portafoglio: il valore si ottiene al momento del passo.
pub trait SecretPort: Send + Sync {
    fn resolve<'a>(&'a self, id: &'a str) -> BoxFuture<'a, Result<SecretValue, ()>>;
}
