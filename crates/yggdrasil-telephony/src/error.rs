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

    /// L'interno ha già tutti i telefoni dell'inventario che può avere
    /// (`max_devices`): porta il messaggio di
    /// [`crate::provisioning::full_message`].
    #[error("{0}")]
    ExtensionFull(String),

    /// L'elemento (audio, IVR, ring group, classe di servizio) è usato da
    /// altri: la cancellazione lascerebbe riferimenti a un elemento
    /// inesistente. Porta chi lo usa, come [`crate::references::Ref`] in
    /// testo (`"ivr menu"`, `"extension 100"`), in ordine.
    #[error("in uso da: {}", .0.join(", "))]
    InUse(Vec<String>),

    /// Le destinazioni formerebbero un giro chiuso fra IVR, ring group, code
    /// e follow-me.
    /// Porta il percorso dall'elemento scritto fino al ritorno su di lui
    /// (`["ivr A", "ring_group B", "ivr A"]`).
    #[error("giro chiuso fra le destinazioni: {}", .0.join(" → "))]
    Cycle(Vec<String>),

    /// Su un percorso di passi automatici ci sarebbero più instradamenti
    /// dinamici di `MAX_DYNAMIC_CHAIN`. Porta il percorso più lungo, dal
    /// primo nodo all'ultimo (`["dynamic_route a", "ivr menu", …]`).
    #[error("catena di instradamenti dinamici troppo lunga: {}", .0.join(" → "))]
    ChainTooLong(Vec<String>),

    /// Il ripiego di un instradamento dinamico non è valido o porta a un
    /// elemento che non esiste: 422 con `field: "fallback"`.
    #[error("ripiego non valido: {0}")]
    InvalidFallback(String),

    /// Un elemento con un'uscita esterna (destinazione `external` o membro
    /// esterno) non ha la classe per le uscite esterne: senza, la chiamata
    /// non saprebbe da quali rotte uscire.
    #[error("serve la classe di servizio per le uscite esterne")]
    ExternalClassRequired,

    /// L'orario è richiamato da altri orari: la cancellazione lascerebbe
    /// riferimenti a un orario inesistente. Porta i loro nomi.
    #[error("orario in uso dagli orari: {}", .0.join(", "))]
    ScheduleInUse(Vec<String>),

    /// I riferimenti fra orari formerebbero un ciclo. Porta il percorso, dal
    /// primo orario fino al suo ritorno.
    #[error("riferimento circolare fra orari: {}", .0.join(" → "))]
    ScheduleCycle(Vec<String>),

    /// I passi di un attuatore o di un instradamento non sono validi: una riga per ogni errore
    /// trovato, con il percorso (`steps.2.then.0.url`).
    #[error("passi non validi: {} errori", .0.len())]
    InvalidSteps(Vec<yggdrasil_heimdall::error::StepIssue>),

    /// Il tenant ha già il massimo di elementi di questo tipo (porta il
    /// massimo): 409 `limit_reached` per chi la mappa.
    #[error("limite di {0} elementi raggiunto")]
    LimitReached(u32),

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
