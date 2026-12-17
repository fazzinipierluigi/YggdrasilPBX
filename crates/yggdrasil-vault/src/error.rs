//! Errori del portafoglio credenziali. I messaggi non portano mai dati: né
//! valori, né chiavi, né nomi di segreti (spec §12); il dettaglio sta nel log.

use std::io;
use yggdrasil_db::DbError;

#[derive(Debug, thiserror::Error)]
pub enum VaultError {
    /// La chiave maestra manca mentre esistono segreti cifrati.
    #[error("chiave del portafoglio mancante")]
    KeyMissing,
    /// Il file della chiave c'è ma non è una chiave valida.
    #[error("file della chiave del portafoglio non valido")]
    KeyFileInvalid,
    /// Il valore non si decifra: chiave diversa, dati manomessi o versione
    /// del formato sconosciuta.
    #[error("valore non decifrabile con la chiave corrente")]
    Undecryptable,
    /// La cifratura è fallita (non succede con i limiti dei valori).
    #[error("cifratura del valore non riuscita")]
    Crypto,
    /// Il segreto non esiste (in quel tenant).
    #[error("segreto non trovato")]
    NotFound,
    #[error("errore di lettura o scrittura del file della chiave")]
    Io(#[from] io::Error),
    #[error("errore del database")]
    Db(#[from] DbError),
}
