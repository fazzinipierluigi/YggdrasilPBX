//! Testi e regole pure degli instradamenti dinamici (Fase 5, pezzo 3, spec
//! §17), condivisi fra il pannello web, la TUI e il server. Nessuna
//! dipendenza dal server, quindi si compila anche per il browser.
//!
//! I testi dell'editor dei passi, dei tipi di passo e del registro sono
//! quelli degli attuatori ([`crate::actuators`]): qui solo ciò che cambia
//! (l'avviso del §17.1, i rami che finiscono senza destinazione, il segno
//! dei passi che scrivono, il ripiego) e i messaggi dell'elenco chiuso.

use crate::actuators::step_path_label;
use yggdrasil_wire::flow::{HttpMethod, Step};

// ------------------------------------------------------------ titoli ----

/// Voce della barra e titolo della pagina.
pub const TITLE: &str = "Instradamenti dinamici";
pub const DESCRIPTION: &str = "Destinazioni che decidono dove va la chiamata con una sequenza di passi: chiamate HTTP, condizioni, audio, cifre.";

// ---------------------------------------------------------- elenco ----

pub const COL_NAME: &str = "Nome";
pub const COL_STATE: &str = "Stato";
pub const COL_FALLBACK_DESTINATION: &str = "Ripiego";
pub const COL_STEPS: &str = "Passi";
pub const COL_LAST: &str = "Ultima esecuzione";
pub const EMPTY_TITLE: &str = "Nessun instradamento dinamico";
pub const EMPTY_DESCRIPTION: &str = "Un instradamento dinamico sceglie la destinazione di una chiamata in base a ciò che leggono i suoi passi; si usa come destinazione di rotte, IVR, code e altro.";

// ----------------------------------------------------------- azioni ----

pub const NEW_ROUTE: &str = "Nuovo instradamento";
pub const NEW_DESCRIPTION: &str = "Nome, descrizione e destinazione di ripiego. L'instradamento parte con un solo passo, «Vai a» verso il ripiego: i passi si scrivono poi nella sua pagina.";
pub const DELETE_DESCRIPTION: &str = "L'instradamento e il suo registro spariscono. Se una rotta, un IVR o un altro instradamento lo usa, l'eliminazione è rifiutata.";

// ------------------------------------------------------------ campi ----

pub const FIELD_NAME: &str = "Nome";
pub const FIELD_NAME_HINT: &str =
    "Lettere ASCII, cifre e _, da 1 a 64 caratteri, diverso da new. Non si potrà cambiare.";
pub const FIELD_DESCRIPTION: &str = "Descrizione (facoltativa)";
pub const FIELD_ENABLED: &str = "Attivo";
pub const FIELD_ENABLED_HINT: &str =
    "Spento, nessun passo parte: la chiamata va subito alla destinazione di ripiego.";
pub const FIELD_FALLBACK: &str = "Destinazione di ripiego";
pub const FIELD_FALLBACK_HINT: &str = "Dove va la chiamata quando la sequenza non decide: un ramo che finisce senza «Vai a», un errore, un servizio esterno che non risponde, il tempo scaduto.";
pub const FIELD_CLASS: &str = "Classe per le uscite esterne";
pub const FIELD_CLASS_HINT: &str =
    "Serve se un passo «Vai a» o il ripiego mandano la chiamata a un numero esterno.";
pub const FIELD_TOTAL: &str = "Tempo complessivo (secondi)";
pub const FIELD_TOTAL_HINT: &str =
    "Da 10 a 900 secondi (predefinito 120): allo scadere la chiamata va al ripiego.";

// ----------------------------------------------------------- editor ----

/// Titolo dell'avviso in cima all'editor (spec §17.1).
pub const NOTICE_TITLE: &str = "Solo per decidere dove va la chiamata";
/// Testo dell'avviso (spec §17.1), sempre visibile e non chiudibile.
pub const NOTICE_TEXT: &str = "Un instradamento dinamico sceglie una destinazione: i suoi passi devono leggere, non cambiare niente nei sistemi esterni. Per aprire un cancello, creare una pratica o mandare una notifica usa un attuatore. Il centralino non lo impedisce: una richiesta POST che serve solo a cercare va bene, ma ricorda che parte a ogni chiamata in arrivo, anche da numeri sconosciuti. Ogni ramo deve finire con «Vai a destinazione»; un ramo che finisce senza manda la chiamata alla destinazione di ripiego, come un errore o un servizio esterno che non risponde.";
/// Titolo dell'avviso dei rami aperti.
pub const OPEN_ENDS_TITLE: &str = "Rami che finiscono senza destinazione";
/// Cosa succede in fondo a un ramo aperto.
pub const OPEN_END_TEXT: &str = "finisce senza destinazione, la chiamata va al ripiego";
/// La lista principale, nell'avviso dei rami aperti.
pub const MAIN_SEQUENCE: &str = "La sequenza";
/// Segno sui passi `http` con un metodo che non è di sola lettura.
pub const WRITES_BADGE: &str = "Scrive?";
pub const WRITES_BADGE_HINT: &str = "Il metodo non è GET né HEAD: un instradamento dinamico dovrebbe solo leggere. Per cambiare qualcosa nei sistemi esterni usa un attuatore.";
/// Descrizione del passo «Riaggancia» in un instradamento.
pub const HANGUP_NOTE: &str = "Chiude la chiamata senza destinazione";
/// Lista principale vuota.
pub const NO_STEPS: &str = "Nessun passo: la chiamata va subito alla destinazione di ripiego.";

// ---------------------------------------------------------- registro ----

/// Colonna del registro: la chiamata è uscita verso il ripiego.
pub const COL_FALLBACK: &str = "Ripiego";
pub const FALLBACK_YES: &str = "Sì";

// --------------------------------------------------------------- esiti ----

pub const CREATED_DONE: &str = "Instradamento creato.";
pub const STEPS_SAVED_DONE: &str = "Passi salvati.";
pub const SETTINGS_SAVED_DONE: &str = "Impostazioni salvate.";
pub const DELETED_DONE: &str = "Instradamento eliminato.";

/// Etichetta di chi usa un elemento: «Instradamento dinamico f5c_capo».
pub fn usage_label(name: &str) -> String {
    format!("Instradamento dinamico {name}")
}

/// Chi cita un instradamento (riferimenti del dominio, `"<tipo> <nome>"`)
/// come voce dell'elenco dell'avviso: «Instradamento dinamico f5c_capo»,
/// «Attuatore 690», «IVR menu».
pub fn in_use_label(raw: &str) -> String {
    match raw.split_once(' ') {
        Some(("dynamic_route", name)) => usage_label(name),
        Some(("actuator", number)) => format!("Attuatore {number}"),
        Some(("secretary_filter", name)) => format!("Filtro segretaria {name}"),
        _ => crate::call_apps::in_use_label(raw),
    }
}

// ---------------------------------------------------------- regole ----

fn join(prefix: &str, tail: &str) -> String {
    if prefix.is_empty() {
        tail.to_string()
    } else {
        format!("{prefix}.{tail}")
    }
}

fn collect(steps: &[Step], path: &str, out: &mut Vec<String>) {
    match steps.last() {
        None => out.push(path.to_string()),
        Some(Step::Goto(_) | Step::Hangup) => {}
        Some(Step::If(branch)) => {
            let index = steps.len() - 1;
            collect(&branch.then, &join(path, &format!("{index}.then")), out);
            collect(&branch.else_, &join(path, &format!("{index}.else")), out);
        }
        Some(_) => out.push(path.to_string()),
    }
}

/// Le liste che finiscono senza `goto` né `hangup` (Ruling P3, la stessa
/// regola di `yggdrasil_heimdall::open_ends`): `""` la lista principale,
/// `"1.else"` un ramo. L'editor le ricalcola a ogni modifica, prima del
/// salvataggio.
pub fn open_ends(steps: &[Step]) -> Vec<String> {
    let mut out = Vec::new();
    collect(steps, "", &mut out);
    out
}

/// Un ramo aperto in italiano: «Passo 2 → Altrimenti: finisce senza
/// destinazione, la chiamata va al ripiego».
pub fn open_end_label(path: &str) -> String {
    let place = if path.is_empty() {
        MAIN_SEQUENCE.to_string()
    } else {
        step_path_label(path)
    };
    format!("{place}: {OPEN_END_TEXT}")
}

/// Il passo è una richiesta HTTP che può scrivere (metodo diverso da `GET`
/// e `HEAD`).
pub fn writes(step: &Step) -> bool {
    matches!(step, Step::Http(http) if !matches!(http.method, HttpMethod::Get | HttpMethod::Head))
}

// -------------------------------------------------------------- errori ----

pub const NOT_FOUND: &str = "Instradamento dinamico non trovato";
pub const INVALID_NAME: &str =
    "Nome non valido: lettere ASCII, cifre e _, da 1 a 64 caratteri, diverso da new";
pub const INVALID_DESCRIPTION: &str = crate::actuators::INVALID_DESCRIPTION;
pub const INVALID_TOTAL: &str = crate::actuators::INVALID_TOTAL;
pub const INVALID_CLASS: &str = crate::actuators::INVALID_CLASS;
pub const CLASS_REQUIRED: &str =
    "Un passo o il ripiego vanno a un numero esterno: scegli la classe per le uscite esterne";
pub const INVALID_FALLBACK: &str =
    "La destinazione di ripiego è obbligatoria e deve esistere: scegline una dell'elenco";
pub const DUPLICATE_NAME: &str = "Esiste già un instradamento dinamico con questo nome.";
pub const LIMIT_REACHED: &str = "Al massimo 200 instradamenti dinamici per tenant.";
/// Catena di instradamenti oltre il limite (409 `chain_too_long`).
pub const CHAIN_TOO_LONG: &str = "Questa destinazione mette in fila più di 3 instradamenti dinamici, con passi «Vai a» o ripieghi: scegline un'altra";
/// L'instradamento è citato da altri: l'elenco arriva nelle voci `users`.
pub const IN_USE: &str = "L'instradamento è usato da altri elementi: toglilo prima da lì.";

/// Messaggi dell'elenco chiuso di questa pagina (descrizione, tempo e
/// classe sono quelli degli attuatori, già nell'elenco).
pub const MESSAGES: &[&str] = &[
    NOT_FOUND,
    INVALID_NAME,
    CLASS_REQUIRED,
    INVALID_FALLBACK,
    DUPLICATE_NAME,
    LIMIT_REACHED,
    CHAIN_TOO_LONG,
    IN_USE,
];

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn steps(value: serde_json::Value) -> Vec<Step> {
        serde_json::from_value(value).unwrap()
    }

    #[test]
    fn open_ends_follow_ruling_p3() {
        let goto = json!({"type": "goto", "destination": {"kind": "hangup", "number": ""}});
        let cond = |then: serde_json::Value, otherwise: serde_json::Value| {
            json!({"type": "if", "match": "all",
                   "conditions": [{"var": "a", "op": "eq", "value": "1"}],
                   "then": then, "else": otherwise})
        };
        assert_eq!(open_ends(&[]), vec![String::new()]);
        assert!(open_ends(&steps(json!([goto.clone()]))).is_empty());
        assert!(open_ends(&steps(json!([{"type": "hangup"}]))).is_empty());
        assert_eq!(
            open_ends(&steps(json!([{"type": "wait", "seconds": 1}]))),
            vec![String::new()]
        );
        // L'esempio della spec: `else` vuoto.
        assert_eq!(
            open_ends(&steps(json!([cond(json!([goto.clone()]), json!([]))]))),
            vec!["0.else".to_string()]
        );
        // Annidato: il percorso della lista padre fa da prefisso.
        let inner = cond(
            json!([{"type": "wait", "seconds": 1}]),
            json!([goto.clone()]),
        );
        assert_eq!(
            open_ends(&steps(json!([
                {"type": "wait", "seconds": 1},
                cond(json!([inner]), json!([{"type": "hangup"}]))
            ]))),
            vec!["1.then.0.then".to_string()]
        );
        // Un `if` che non è l'ultimo passo non produce voci.
        assert!(
            open_ends(&steps(
                json!([cond(json!([]), json!([])), {"type": "hangup"}])
            ))
            .is_empty()
        );
    }

    #[test]
    fn open_ends_are_read_as_step_trails() {
        assert_eq!(
            open_end_label("2.else"),
            "Passo 3 → Altrimenti: finisce senza destinazione, la chiamata va al ripiego"
        );
        assert_eq!(
            open_end_label(""),
            "La sequenza: finisce senza destinazione, la chiamata va al ripiego"
        );
    }

    #[test]
    fn only_read_methods_are_unmarked() {
        let http = |method: &str| {
            steps(json!([{"type": "http", "method": method, "url": "https://a.example/"}]))
        };
        for method in ["GET", "HEAD"] {
            assert!(!writes(&http(method)[0]), "{method}");
        }
        for method in ["POST", "PUT", "PATCH", "DELETE"] {
            assert!(writes(&http(method)[0]), "{method}");
        }
        assert!(!writes(&Step::Hangup));
    }

    #[test]
    fn in_use_entries_name_the_kind() {
        assert_eq!(
            in_use_label("dynamic_route f5c_capo"),
            "Instradamento dinamico f5c_capo"
        );
        assert_eq!(in_use_label("ivr menu"), "IVR menu");
        assert_eq!(in_use_label("actuator 690"), "Attuatore 690");
        assert_eq!(in_use_label("menu"), "menu");
    }
}
