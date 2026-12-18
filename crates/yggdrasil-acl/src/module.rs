use serde::{Deserialize, Serialize};

/// Modulo del RBAC. L'ordine delle varianti è quello di [`Module::ALL`] e
/// dell'ordinamento (`Ord`), usato dalle mappe dei livelli per modulo.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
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
    /// Utenti del tenant e ruoli personalizzati.
    Users,
    /// Applicazioni del tenant e loro token per l'API.
    Applications,
    /// Click-to-call, riaggancio, attesa e trasferimento delle chiamate.
    CallControl,
    /// Non disturbare e stato manuale degli interni.
    Presence,
    /// Creazione e uso dei propri token personali per l'API.
    PersonalTokens,
    /// Pagina dell'utente per il proprio interno (Web CTI).
    WebCti,
    /// Portafoglio credenziali del tenant: segreti usati da attuatori,
    /// instradamenti dinamici e script (il valore non si rilegge mai).
    Vault,
    /// Attuatori: interni che eseguono una sequenza di passi (chiamate HTTP,
    /// audio, cifre, destinazioni).
    Actuators,
    /// Instradamenti dinamici: destinazioni che decidono dove va la chiamata
    /// con una sequenza di passi.
    DynamicRoutes,
    /// Script: codice JavaScript eseguito in isolamento dai passi `script`,
    /// con permessi di rete, credenziali e programmi.
    Scripts,
}

impl Module {
    /// Tutti i moduli, nell'ordine delle varianti: il catalogo dei moduli
    /// (API e interfacce dei ruoli) si genera da qui, così un modulo nuovo
    /// compare da solo.
    pub const ALL: [Module; 28] = [
        Module::Extensions,
        Module::Trunks,
        Module::Queues,
        Module::Cdr,
        Module::CallRecordings,
        Module::PersonalData,
        Module::Stato,
        Module::Routes,
        Module::ActiveCalls,
        Module::Sounds,
        Module::Ivr,
        Module::RingGroups,
        Module::Parking,
        Module::Paging,
        Module::Voicemail,
        Module::Conferences,
        Module::Phones,
        Module::Contacts,
        Module::Users,
        Module::Applications,
        Module::CallControl,
        Module::Presence,
        Module::PersonalTokens,
        Module::WebCti,
        Module::Vault,
        Module::Actuators,
        Module::DynamicRoutes,
        Module::Scripts,
    ];

    /// Nome italiano del modulo, per le interfacce dei ruoli.
    pub fn label_it(self) -> &'static str {
        match self {
            Module::Extensions => "Interni",
            Module::Trunks => "Trunk",
            Module::Queues => "Code",
            Module::Cdr => "Registro chiamate",
            Module::CallRecordings => "Registrazioni delle chiamate",
            Module::PersonalData => "Dati personali",
            Module::Stato => "Stato del sistema",
            Module::Routes => "Rotte",
            Module::ActiveCalls => "Chiamate attive",
            Module::Sounds => "Audio",
            Module::Ivr => "Menu vocali",
            Module::RingGroups => "Gruppi di squillo",
            Module::Parking => "Parcheggio",
            Module::Paging => "Paging",
            Module::Voicemail => "Segreteria",
            Module::Conferences => "Conferenze",
            Module::Phones => "Telefoni",
            Module::Contacts => "Rubrica",
            Module::Users => "Utenti e ruoli",
            Module::Applications => "Applicazioni",
            Module::CallControl => "Controllo delle chiamate",
            Module::Presence => "Presenza",
            Module::PersonalTokens => "Token personali",
            Module::WebCti => "Web CTI",
            Module::Vault => "Credenziali",
            Module::Actuators => "Attuatori",
            Module::DynamicRoutes => "Instradamenti dinamici",
            Module::Scripts => "Script",
        }
    }

    /// Descrizione italiana di cosa governa il modulo.
    pub fn description_it(self) -> &'static str {
        match self {
            Module::Extensions => "Interni, postazioni e collegamento agli utenti.",
            Module::Trunks => "Trunk SIP verso i fornitori.",
            Module::Queues => "Code di chiamata e operatori.",
            Module::Cdr => "Registro delle chiamate, esportazioni e impostazioni del tenant.",
            Module::CallRecordings => "Ascolto e gestione delle registrazioni delle chiamate.",
            Module::PersonalData => {
                "Dati personali degli utenti, per il responsabile della privacy."
            }
            Module::Stato => "Dashboard con lo stato di Asterisk e del database.",
            Module::Routes => "Rotte in uscita e in entrata, orari e classi di servizio.",
            Module::ActiveCalls => "Chiamate in corso nel tenant.",
            Module::Sounds => "Libreria degli audio del tenant.",
            Module::Ivr => "Menu vocali interattivi (IVR).",
            Module::RingGroups => "Gruppi di squillo.",
            Module::Parking => "Lotti di parcheggio e vista degli slot.",
            Module::Paging => "Gruppi di paging.",
            Module::Voicemail => "Caselle vocali e messaggi.",
            Module::Conferences => "Sale di conferenza e vista dal vivo.",
            Module::Phones => "Telefoni e provisioning.",
            Module::Contacts => "Rubrica aziendale condivisa e nome del chiamante.",
            Module::Users => "Utenti del tenant, ruoli personalizzati e assegnazione dei ruoli.",
            Module::Applications => "Applicazioni del tenant e loro token per l'API.",
            Module::CallControl => {
                "Click-to-call, riaggancio, attesa e trasferimento delle chiamate degli interni."
            }
            Module::Presence => "Non disturbare e stato manuale degli interni.",
            Module::PersonalTokens => "Creazione e uso dei propri token personali per l'API.",
            Module::WebCti => {
                "Pagina dell'utente per il proprio interno: presenza, chiamate, storico e segreteria."
            }
            Module::Vault => "Segreti usati da attuatori, instradamenti dinamici e script.",
            Module::Actuators => {
                "Interni che eseguono una sequenza di passi: chiamate HTTP, audio, cifre, destinazioni"
            }
            Module::DynamicRoutes => {
                "Destinazioni che decidono dove va la chiamata con una sequenza di passi: chiamate HTTP, condizioni, audio, cifre"
            }
            Module::Scripts => {
                "Codice JavaScript eseguito in isolamento dai passi Script di attuatori e instradamenti dinamici, con permessi di rete, credenziali e programmi"
            }
        }
    }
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
            (Module::Users, "Users"),
            (Module::Applications, "Applications"),
            (Module::CallControl, "CallControl"),
            (Module::Presence, "Presence"),
            (Module::PersonalTokens, "PersonalTokens"),
            (Module::WebCti, "WebCti"),
        ] {
            let value = mongodb::bson::to_bson(&module).unwrap();
            assert_eq!(value, mongodb::bson::Bson::String(name.to_string()));
            let back: Module = mongodb::bson::from_bson(value).unwrap();
            assert_eq!(back, module);
        }
    }

    /// `ALL` elenca ogni variante una volta, nell'ordine di `Ord`, e ogni
    /// modulo ha nome e descrizione.
    #[test]
    fn all_lists_every_module_once_in_order() {
        assert!(Module::ALL.windows(2).all(|pair| pair[0] < pair[1]));
        assert_eq!(Module::ALL.last(), Some(&Module::Scripts));
        assert_eq!(Module::Users.label_it(), "Utenti e ruoli");
        assert_eq!(Module::Applications.label_it(), "Applicazioni");
        for module in Module::ALL {
            assert!(!module.label_it().is_empty());
            assert!(!module.description_it().is_empty());
        }
    }

    /// `CallControl`: ultimo in `ALL`, con etichetta e descrizione dei Valori.
    #[test]
    fn call_control_module() {
        assert_eq!(Module::CallControl.label_it(), "Controllo delle chiamate");
        assert_eq!(
            Module::CallControl.description_it(),
            "Click-to-call, riaggancio, attesa e trasferimento delle chiamate degli interni."
        );
    }

    /// `Presence`: con etichetta e descrizione dei Valori.
    #[test]
    fn presence_module() {
        assert_eq!(Module::ALL[21], Module::Presence);
        assert_eq!(Module::Presence.label_it(), "Presenza");
        assert_eq!(
            Module::Presence.description_it(),
            "Non disturbare e stato manuale degli interni."
        );
    }

    /// `PersonalTokens`: penultimo in `ALL` (dopo di lui solo `WebCti`), con
    /// etichetta e descrizione dei Valori.
    #[test]
    fn personal_tokens_module() {
        assert_eq!(Module::ALL[22], Module::PersonalTokens);
        assert_eq!(Module::PersonalTokens.label_it(), "Token personali");
        assert_eq!(
            Module::PersonalTokens.description_it(),
            "Creazione e uso dei propri token personali per l'API."
        );
    }

    /// `WebCti`: penultimo in `ALL` (dopo di lui solo `Vault`), con
    /// etichetta e descrizione dei Valori.
    #[test]
    fn web_cti_module() {
        assert_eq!(Module::ALL[23], Module::WebCti);
        assert_eq!(Module::WebCti.label_it(), "Web CTI");
        assert_eq!(
            Module::WebCti.description_it(),
            "Pagina dell'utente per il proprio interno: presenza, chiamate, storico e segreteria."
        );
    }

    /// `Vault`: penultimo in `ALL` (dopo di lui solo `Actuators`), con
    /// etichetta e descrizione dei Valori.
    #[test]
    fn vault_module_is_second_to_last() {
        assert_eq!(Module::ALL[24], Module::Vault);
        assert_eq!(Module::Vault.label_it(), "Credenziali");
        assert_eq!(
            Module::Vault.description_it(),
            "Segreti usati da attuatori, instradamenti dinamici e script."
        );
    }

    /// `Actuators`: penultimo in `ALL` (dopo di lui solo `DynamicRoutes`),
    /// con etichetta e descrizione dei Valori; si scrive su MongoDB col nome
    /// della variante.
    #[test]
    fn actuators_module_is_second_to_last() {
        assert_eq!(Module::ALL[25], Module::Actuators);
        assert_eq!(Module::Actuators.label_it(), "Attuatori");
        assert_eq!(
            Module::Actuators.description_it(),
            "Interni che eseguono una sequenza di passi: chiamate HTTP, audio, cifre, destinazioni"
        );
        let value = mongodb::bson::to_bson(&Module::Actuators).unwrap();
        assert_eq!(value, mongodb::bson::Bson::String("Actuators".to_string()));
    }

    /// `DynamicRoutes`: penultimo in `ALL` (dopo di lui solo `Scripts`),
    /// con etichetta e descrizione dei Valori; si scrive su MongoDB col nome
    /// della variante.
    #[test]
    fn dynamic_routes_module_is_second_to_last() {
        assert_eq!(Module::ALL[26], Module::DynamicRoutes);
        assert_eq!(Module::DynamicRoutes.label_it(), "Instradamenti dinamici");
        assert_eq!(
            Module::DynamicRoutes.description_it(),
            "Destinazioni che decidono dove va la chiamata con una sequenza di passi: chiamate HTTP, condizioni, audio, cifre"
        );
        let value = mongodb::bson::to_bson(&Module::DynamicRoutes).unwrap();
        assert_eq!(
            value,
            mongodb::bson::Bson::String("DynamicRoutes".to_string())
        );
    }

    /// `Scripts`: ultimo in `ALL` (28 moduli), con etichetta e descrizione
    /// dei Valori; si scrive su MongoDB col nome della variante.
    #[test]
    fn scripts_module_is_last_of_28() {
        assert_eq!(Module::ALL.len(), 28);
        assert_eq!(Module::ALL.last(), Some(&Module::Scripts));
        assert_eq!(Module::Scripts.label_it(), "Script");
        assert_eq!(
            Module::Scripts.description_it(),
            "Codice JavaScript eseguito in isolamento dai passi Script di attuatori e instradamenti dinamici, con permessi di rete, credenziali e programmi"
        );
        let value = mongodb::bson::to_bson(&Module::Scripts).unwrap();
        assert_eq!(value, mongodb::bson::Bson::String("Scripts".to_string()));
    }

    #[test]
    fn module_equality() {
        assert_eq!(Module::Extensions, Module::Extensions);
        assert_ne!(Module::Extensions, Module::Trunks);
    }
}
