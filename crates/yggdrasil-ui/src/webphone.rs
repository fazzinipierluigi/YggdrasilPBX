//! Telefono nel browser (Fase 4, pezzo 12b): costanti e testi.
//!
//! Le costanti di questo modulo sono l'elenco chiuso dei testi che il client
//! mostra (spec §16 e §20, più i Valori del piano): mai testo di JsSIP, del
//! browser, di serde o del server. `texts_match_spec` le confronta con la
//! spec carattere per carattere.

/// Versione di JsSIP vendorizzata in `assets/webphone/` (file `VERSION`).
pub const JSSIP_VERSION: &str = "3.10.10";
/// Percorso del bundle di JsSIP, servito dal prefisso `/webphone/`.
pub const JSSIP_SCRIPT: &str = "/webphone/jssip-3.10.10.min.js";
/// Percorso dello strato nostro, accanto al bundle.
pub const WEBPHONE_SCRIPT: &str = "/webphone/webphone.js";
/// Durata in secondi della registrazione SIP del browser (`register_expires`).
pub const REGISTER_EXPIRES: u32 = 120;
/// Attesa in millisecondi fra due `REGISTER` dopo un rifiuto (401/403 mentre
/// il centralino ricarica la configurazione).
pub const REGISTER_RETRY_MS: u32 = 3000;
/// Numero di nuovi `REGISTER` prima di dichiarare `failed`: 10 ogni 3 s sono
/// 30 s, la finestra del ricaricamento di Asterisk (Ruling PF8 del 12b).
pub const REGISTER_RETRIES: u32 = 10;

// Spec §20: casi in cui il telefono non c'è.
/// Nessun interno collegato all'utente.
pub const UNAVAILABLE_NO_EXTENSION: &str = "Nessun interno collegato al tuo utente.";
/// L'interno non ha il telefono nel browser attivo.
pub const UNAVAILABLE_NOT_ENABLED: &str = "Il telefono nel browser non è attivo per il tuo interno: lo attiva l'amministratore nella pagina dell'interno.";
/// Postazione condivisa o numero con lettere.
pub const UNAVAILABLE_NOT_ELIGIBLE: &str = "Il tuo interno non può avere il telefono nel browser.";
/// Pannello non in HTTPS.
pub const UNAVAILABLE_NOT_SECURE: &str =
    "Il telefono nel browser funziona solo con il pannello in HTTPS.";
/// Rete non ammessa dall'interno.
pub const UNAVAILABLE_NETWORK: &str = "Il tuo interno non accetta telefoni da questa rete.";
/// Il browser non ha WebRTC o le API che servono.
pub const UNSUPPORTED_BROWSER: &str = "Questo browser non supporta il telefono nel browser: usa una versione recente di Firefox, Chrome, Edge o Safari.";

// Spec §20 e §15.7: microfono e suoneria.
/// Permesso del microfono negato.
pub const MIC_DENIED: &str = "Il browser non dà l'accesso al microfono: consentilo nelle impostazioni del sito e premi «Riprova».";
/// Nessun microfono.
pub const MIC_MISSING: &str = "Nessun microfono trovato: collegane uno e premi «Riprova».";
/// Suoneria bloccata dal browser fino al primo clic.
pub const RINGER_BLOCKED: &str = "Fai clic in un punto della pagina per sentire la suoneria.";

// Spec §20 e §15.6: collegamento.
/// Chiusura di rete: JsSIP ritenta.
pub const DISCONNECTED: &str = "Telefono nel browser scollegato: nuovo tentativo in corso.";
/// Chiusura 4403.
pub const FORBIDDEN: &str = "Non hai più accesso alla Web CTI.";
/// Chiusura 4409.
pub const REPLACED: &str = "Il telefono nel browser è passato a un'altra finestra.";
/// Chiusura 1008.
pub const BROKEN: &str = "Il telefono nel browser si è fermato per un errore: ricarica la pagina.";

// Spec §20: chiamate.
/// Una chiamata nel browser è già aperta.
pub const ALREADY_IN_CALL: &str = "Sei già in chiamata nel browser: riaggancia prima.";
/// Esito `busy`.
pub const ENDED_BUSY: &str = "Il numero è occupato.";
/// Esito `rejected`.
pub const ENDED_REJECTED: &str = "La chiamata è stata rifiutata.";
/// Esito `unavailable`.
pub const ENDED_UNAVAILABLE: &str = "Il numero non è raggiungibile.";
/// Esito `not_found`.
pub const ENDED_NOT_FOUND: &str = "Numero inesistente.";
/// Esito `failed`.
pub const ENDED_FAILED: &str = "La chiamata non è partita: riprova fra poco.";
/// ICE fallito dopo la risposta (evento `media`).
pub const AUDIO_FAILED: &str = "Il collegamento audio non è riuscito: la rete fra il browser e il centralino potrebbe essere bloccata.";

// Spec §16: etichette di `WebPhoneCard`, `PhoneBar` e righe.
/// Titolo della `Card`.
pub const CARD_TITLE: &str = "Telefono nel browser";
/// Descrizione con il telefono spento.
pub const CARD_DESCRIPTION: &str =
    "Rispondi e chiama dal browser, con le cuffie o il microfono del computer.";
/// Accensione.
pub const ACTIVATE: &str = "Attiva il telefono nel browser";
/// Collegamento in corso.
pub const CONNECTING: &str = "Collegamento al centralino…";
/// Stato pronto.
pub const READY: &str = "Pronto";
/// Spegnimento.
pub const STOP: &str = "Spegni";
/// Risposta a una chiamata in arrivo.
pub const ANSWER: &str = "Rispondi";
/// Rifiuto di una chiamata in arrivo.
pub const REJECT: &str = "Rifiuta";
/// Chiamata in uscita: `{}` è il numero.
pub const OUTGOING: &str = "Chiamata a {}…";
/// Riaggancio.
pub const HANGUP: &str = "Riaggancia";
/// Muto.
pub const MUTE: &str = "Muto";
/// Fine del muto.
pub const UNMUTE: &str = "Riattiva microfono";
/// Stato con il muto attivo.
pub const MIC_MUTED: &str = "Microfono spento";
/// Tastiera DTMF.
pub const KEYPAD: &str = "Tastiera";
/// Scelta del microfono.
pub const MICROPHONE: &str = "Microfono";
/// Azione dopo la chiusura 4409.
pub const USE_THIS_WINDOW: &str = "Usa questa finestra";
/// Azione dopo un errore del microfono.
pub const RETRY: &str = "Riprova";
/// Collegamento della barra del telefono.
pub const OPEN_PHONE: &str = "Apri Il mio telefono";
/// Riga «Browser» di «Il mio interno».
pub const BROWSER_ROW: &str = "Browser";

// Spec §16.5: notifiche.
/// Telefono acceso.
pub const TOAST_ON: &str = "Telefono nel browser attivo.";
/// Telefono spento.
pub const TOAST_OFF: &str = "Telefono nel browser spento.";
/// Chiamata partita dal browser.
pub const TOAST_CALL_STARTED: &str = "Chiamata avviata dal browser.";

/// Titolo della scheda mentre squilla: `{}` è il numero.
pub const INCOMING_TITLE: &str = "Chiamata in arrivo · {}";
/// Testo nuovo (Ruling 2 e 12 del piano): il telefono è in un'altra scheda.
pub const MIRROR: &str = "Il telefono nel browser è attivo in un'altra finestra.";

#[cfg(test)]
mod tests {
    use super::*;
    use sha2::{Digest, Sha256};
    use std::collections::BTreeSet;
    use std::path::PathBuf;

    fn assets() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("assets/webphone")
    }

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|byte| format!("{byte:02x}")).collect()
    }

    /// Costanti e testi del §16, del §20 e dei Valori del piano, carattere
    /// per carattere.
    #[test]
    fn texts_match_spec() {
        assert_eq!(JSSIP_VERSION, "3.10.10");
        assert_eq!(JSSIP_SCRIPT, "/webphone/jssip-3.10.10.min.js");
        assert_eq!(WEBPHONE_SCRIPT, "/webphone/webphone.js");
        assert_eq!(REGISTER_EXPIRES, 120);
        assert_eq!(REGISTER_RETRY_MS, 3000);
        // Ruling PF8: 10 tentativi ogni 3 s, la finestra del ricaricamento.
        assert_eq!(REGISTER_RETRIES, 10);

        // §20, dalla riga «nessun interno» a «audio non avviato».
        assert_eq!(
            UNAVAILABLE_NO_EXTENSION,
            "Nessun interno collegato al tuo utente."
        );
        assert_eq!(
            UNAVAILABLE_NOT_ENABLED,
            "Il telefono nel browser non è attivo per il tuo interno: lo attiva l'amministratore nella pagina dell'interno."
        );
        assert_eq!(
            UNAVAILABLE_NOT_ELIGIBLE,
            "Il tuo interno non può avere il telefono nel browser."
        );
        assert_eq!(
            UNAVAILABLE_NOT_SECURE,
            "Il telefono nel browser funziona solo con il pannello in HTTPS."
        );
        assert_eq!(
            UNAVAILABLE_NETWORK,
            "Il tuo interno non accetta telefoni da questa rete."
        );
        assert_eq!(
            UNSUPPORTED_BROWSER,
            "Questo browser non supporta il telefono nel browser: usa una versione recente di Firefox, Chrome, Edge o Safari."
        );
        assert_eq!(
            MIC_DENIED,
            "Il browser non dà l'accesso al microfono: consentilo nelle impostazioni del sito e premi «Riprova»."
        );
        assert_eq!(
            MIC_MISSING,
            "Nessun microfono trovato: collegane uno e premi «Riprova»."
        );
        assert_eq!(
            RINGER_BLOCKED,
            "Fai clic in un punto della pagina per sentire la suoneria."
        );
        assert_eq!(
            DISCONNECTED,
            "Telefono nel browser scollegato: nuovo tentativo in corso."
        );
        assert_eq!(FORBIDDEN, "Non hai più accesso alla Web CTI.");
        assert_eq!(
            REPLACED,
            "Il telefono nel browser è passato a un'altra finestra."
        );
        assert_eq!(
            BROKEN,
            "Il telefono nel browser si è fermato per un errore: ricarica la pagina."
        );
        assert_eq!(
            ALREADY_IN_CALL,
            "Sei già in chiamata nel browser: riaggancia prima."
        );
        assert_eq!(ENDED_BUSY, "Il numero è occupato.");
        assert_eq!(ENDED_REJECTED, "La chiamata è stata rifiutata.");
        assert_eq!(ENDED_UNAVAILABLE, "Il numero non è raggiungibile.");
        assert_eq!(ENDED_NOT_FOUND, "Numero inesistente.");
        assert_eq!(ENDED_FAILED, "La chiamata non è partita: riprova fra poco.");
        assert_eq!(
            AUDIO_FAILED,
            "Il collegamento audio non è riuscito: la rete fra il browser e il centralino potrebbe essere bloccata."
        );

        // §16: etichette della `Card`, della barra e delle righe.
        assert_eq!(CARD_TITLE, "Telefono nel browser");
        assert_eq!(
            CARD_DESCRIPTION,
            "Rispondi e chiama dal browser, con le cuffie o il microfono del computer."
        );
        assert_eq!(ACTIVATE, "Attiva il telefono nel browser");
        assert_eq!(CONNECTING, "Collegamento al centralino…");
        assert_eq!(READY, "Pronto");
        assert_eq!(STOP, "Spegni");
        assert_eq!(ANSWER, "Rispondi");
        assert_eq!(REJECT, "Rifiuta");
        assert_eq!(OUTGOING, "Chiamata a {}…");
        assert_eq!(HANGUP, "Riaggancia");
        assert_eq!(MUTE, "Muto");
        assert_eq!(UNMUTE, "Riattiva microfono");
        assert_eq!(MIC_MUTED, "Microfono spento");
        assert_eq!(KEYPAD, "Tastiera");
        assert_eq!(MICROPHONE, "Microfono");
        assert_eq!(USE_THIS_WINDOW, "Usa questa finestra");
        assert_eq!(RETRY, "Riprova");
        assert_eq!(OPEN_PHONE, "Apri Il mio telefono");
        assert_eq!(BROWSER_ROW, "Browser");

        // §16.5: notifiche.
        assert_eq!(TOAST_ON, "Telefono nel browser attivo.");
        assert_eq!(TOAST_OFF, "Telefono nel browser spento.");
        assert_eq!(TOAST_CALL_STARTED, "Chiamata avviata dal browser.");

        // Titolo della scheda e testo nuovo dei Valori (Ruling 2 e 12 del
        // piano).
        assert_eq!(INCOMING_TITLE, "Chiamata in arrivo · {}");
        assert_eq!(
            MIRROR,
            "Il telefono nel browser è attivo in un'altra finestra."
        );
    }

    /// I file vendorizzati in `assets/webphone/`: versione, `package.json`,
    /// somme, host e importazioni dinamiche del bundle.
    #[test]
    fn jssip_vendored_files() {
        let dir = assets();
        let version = std::fs::read_to_string(dir.join("VERSION")).unwrap();
        assert_eq!(version.trim(), JSSIP_VERSION);
        assert_eq!(
            JSSIP_SCRIPT,
            format!("/webphone/jssip-{JSSIP_VERSION}.min.js")
        );

        let package = std::fs::read_to_string(dir.join("package.json")).unwrap();
        let package: serde_json::Value = serde_json::from_str(&package).unwrap();
        assert_eq!(package["name"], "jssip");
        assert_eq!(package["version"], JSSIP_VERSION);
        assert_eq!(package["license"], "MIT");

        let sums = std::fs::read_to_string(dir.join("SHA256SUMS")).unwrap();
        let mut named = BTreeSet::new();
        for line in sums.lines().filter(|line| !line.trim().is_empty()) {
            let (sum, name) = line.split_once("  ").unwrap();
            let file = std::fs::read(dir.join(name)).unwrap();
            assert_eq!(sum, hex(&Sha256::digest(&file)), "{name}");
            named.insert(name.to_string());
        }
        let bundle_name = format!("jssip-{JSSIP_VERSION}.min.js");
        for name in [bundle_name.as_str(), "LICENSE-jssip", "package.json"] {
            assert!(named.contains(name), "{name} manca in SHA256SUMS");
        }

        let bundle = std::fs::read(dir.join(&bundle_name)).unwrap();
        let header = String::from_utf8_lossy(&bundle[..512]).into_owned();
        assert!(
            header.contains(&format!("JsSIP v{JSSIP_VERSION}")),
            "{header}"
        );
        assert!(header.contains("License: MIT"), "{header}");
        assert!(
            !bundle.windows(7).any(|window| window == b"import("),
            "importazione dinamica nel bundle"
        );

        let listed: BTreeSet<String> = std::fs::read_to_string(dir.join("EXTERNAL_HOSTS"))
            .unwrap()
            .lines()
            .filter(|line| !line.trim().is_empty() && !line.starts_with('#'))
            .map(|line| {
                let (host, reason) = line.split_once(' ').unwrap_or((line, ""));
                assert!(!reason.trim().is_empty(), "{host} senza motivo");
                host.to_string()
            })
            .collect();
        let found = bundle_hosts(&bundle);
        assert!(!found.is_empty());
        let missing: Vec<&String> = found.difference(&listed).collect();
        assert!(
            missing.is_empty(),
            "host del bundle fuori elenco: {missing:?}"
        );
    }

    /// Host di ogni `http(s)://<host>` del bundle (stessa estrazione dello
    /// script di vendoring).
    fn bundle_hosts(bundle: &[u8]) -> BTreeSet<String> {
        let mut hosts = BTreeSet::new();
        for scheme in [&b"http://"[..], &b"https://"[..]] {
            let mut at = 0;
            while let Some(found) = bundle[at..]
                .windows(scheme.len())
                .position(|window| window == scheme)
            {
                let start = at + found + scheme.len();
                let end = bundle[start..]
                    .iter()
                    .position(|c| !(c.is_ascii_alphanumeric() || *c == b'.' || *c == b'-'))
                    .map_or(bundle.len(), |len| start + len);
                if end > start {
                    hosts.insert(String::from_utf8_lossy(&bundle[start..end]).into_owned());
                }
                at = start;
            }
        }
        hosts
    }
}
