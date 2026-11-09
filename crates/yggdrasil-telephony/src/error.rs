use thiserror::Error;

#[derive(Debug, Error)]
pub enum TelephonyError {
    #[error("esiste già un'entità con questo identificatore")]
    AlreadyExists,

    #[error("errore database: {0}")]
    Db(#[from] mongodb::error::Error),

    #[error("errore migrazione/tenant: {0}")]
    Migration(#[from] yggdrasil_db::DbError),

    #[error("errore di I/O: {0}")]
    Io(#[from] std::io::Error),

    #[error("identificatore non valido: {0}")]
    InvalidIdentifier(String),

    /// Valore di un campo (pattern, prefisso, DID, CallerID, cifre da
    /// togliere) fuori dal formato ammesso.
    #[error("valore non valido: {0}")]
    InvalidValue(String),

    /// Un'entità riferita (trunk di una rotta, destinazione di una rotta in
    /// entrata) non esiste.
    #[error("non trovato: {0}")]
    NotFound(String),

    /// L'operazione violerebbe un riferimento: per esempio la cancellazione
    /// di un trunk usato da una rotta.
    #[error("operazione in conflitto: {0}")]
    Conflict(String),

    /// La classe di servizio è assegnata a degli interni: la cancellazione
    /// lascerebbe interni con una classe inesistente. Porta i loro numeri.
    #[error("classe di servizio in uso dagli interni: {}", .0.join(", "))]
    ClassInUse(Vec<String>),

    /// L'orario è richiamato da altri orari: la cancellazione lascerebbe
    /// riferimenti a un orario inesistente. Porta i loro nomi.
    #[error("orario in uso dagli orari: {}", .0.join(", "))]
    ScheduleInUse(Vec<String>),

    /// I riferimenti fra orari formerebbero un ciclo. Porta il percorso, dal
    /// primo orario fino al suo ritorno.
    #[error("riferimento circolare fra orari: {}", .0.join(" → "))]
    ScheduleCycle(Vec<String>),

    /// L'entità è cambiata (o è sparita) fra la lettura e la scrittura:
    /// la modifica non è stata applicata, va riletta.
    #[error("modificato nel frattempo da un'altra operazione")]
    Modified,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn already_exists_has_fixed_message() {
        assert_eq!(
            TelephonyError::AlreadyExists.to_string(),
            "esiste già un'entità con questo identificatore"
        );
    }
}
