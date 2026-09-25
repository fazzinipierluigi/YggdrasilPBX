use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Module {
    Extensions,
    Trunks,
    Queues,
    Cdr,
    CallRecordings,
    PersonalData,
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

    #[test]
    fn module_equality() {
        assert_eq!(Module::Extensions, Module::Extensions);
        assert_ne!(Module::Extensions, Module::Trunks);
    }
}
