use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Module {
    Extensions,
    Trunks,
    Queues,
    Cdr,
    CallRecordings,
    PersonalData,
    /// Stato del sistema (dashboard della UI: Asterisk, MongoDB).
    Stato,
    /// Rotte in uscita e in entrata del tenant.
    Routes,
    /// Chiamate attive del tenant (osservazione via ARI).
    ActiveCalls,
    /// Libreria di audio del tenant.
    Sounds,
    /// Menu vocali (IVR).
    Ivr,
    /// Gruppi di squillo.
    RingGroups,
    /// Lotti di parcheggio e vista degli slot.
    Parking,
    /// Gruppi di paging.
    Paging,
    /// Caselle vocali e messaggi.
    Voicemail,
    /// Sale di conferenza e vista dal vivo.
    Conferences,
    /// Telefoni e provisioning.
    Phones,
    /// Rubrica aziendale condivisa e nome del chiamante.
    Contacts,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Level {
    Nessuno,
    Elenco,
    Lettura,
    Scrittura,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scrittura_is_greater_than_lettura() {
        assert!(Level::Scrittura > Level::Lettura);
    }

    #[test]
    fn lettura_is_greater_than_elenco() {
        assert!(Level::Lettura > Level::Elenco);
    }

    #[test]
    fn elenco_is_greater_than_nessuno() {
        assert!(Level::Elenco > Level::Nessuno);
    }

    #[test]
    fn nessuno_is_the_minimum() {
        assert_eq!(
            Level::Nessuno,
            [
                Level::Nessuno,
                Level::Elenco,
                Level::Lettura,
                Level::Scrittura
            ]
            .into_iter()
            .min()
            .unwrap()
        );
    }

    #[test]
    fn scrittura_is_the_maximum() {
        assert_eq!(
            Level::Scrittura,
            [
                Level::Nessuno,
                Level::Elenco,
                Level::Lettura,
                Level::Scrittura
            ]
            .into_iter()
            .max()
            .unwrap()
        );
    }

    /// I nomi delle varianti sono il valore salvato in MongoDB (ruoli e
    /// permessi): cambiarli renderebbe illeggibili i documenti esistenti.
    #[test]
    fn module_serializes_as_the_variant_name() {
        for (module, name) in [
            (Module::Extensions, "Extensions"),
            (Module::Trunks, "Trunks"),
            (Module::Queues, "Queues"),
            (Module::Cdr, "Cdr"),
            (Module::CallRecordings, "CallRecordings"),
            (Module::PersonalData, "PersonalData"),
            (Module::Stato, "Stato"),
            (Module::Routes, "Routes"),
            (Module::ActiveCalls, "ActiveCalls"),
            (Module::Sounds, "Sounds"),
            (Module::Ivr, "Ivr"),
            (Module::RingGroups, "RingGroups"),
            (Module::Parking, "Parking"),
            (Module::Paging, "Paging"),
            (Module::Voicemail, "Voicemail"),
            (Module::Conferences, "Conferences"),
            (Module::Phones, "Phones"),
            (Module::Contacts, "Contacts"),
        ] {
            let value = mongodb::bson::to_bson(&module).unwrap();
            assert_eq!(value, mongodb::bson::Bson::String(name.to_string()));
            let back: Module = mongodb::bson::from_bson(value).unwrap();
            assert_eq!(back, module);
        }
    }

    #[test]
    fn module_equality() {
        assert_eq!(Module::Extensions, Module::Extensions);
        assert_ne!(Module::Extensions, Module::Trunks);
    }
}
