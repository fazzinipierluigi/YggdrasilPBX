//! Testi e regole pure della pagina della piattaforma «Approvazioni degli
//! script» (Fase 5, pezzo 4b, spec degli script §16.3, §16.6, piano P10,
//! P19): le schede, le colonne, i controlli sul file, le impronte e i
//! messaggi dell'elenco chiuso. Nessuna dipendenza dal server, quindi si
//! compila anche per il browser.
//!
//! Il codice dello script si mostra solo se è ancora quello della richiesta
//! (P10); l'impronta del programma all'approvazione e quella di adesso
//! stanno affiancate, solo per informazione (§16.6): non fermano nulla.

use yggdrasil_wire::scripts::{
    ApprovalStatus, ArgRule, ExecApprovalDetail, ExecGrant, FileCheckName,
};

// ------------------------------------------------------------ titoli ----

/// Voce della barra e titolo della pagina.
pub const TITLE: &str = "Approvazioni degli script";
pub const DESCRIPTION: &str = "I programmi che gli script dei tenant chiedono di lanciare. Un programma gira solo dopo la tua approvazione, e solo con questo codice dello script e questa richiesta: se il tenant li cambia, serve una nuova approvazione.";
/// Il percorso della pagina.
pub const PATH: &str = "/platform/admin/script-approvals";

// ---------------------------------------------------------- schede ----

pub const TAB_PENDING: &str = "In attesa";
pub const TAB_APPROVED: &str = "Approvate";
pub const TAB_REFUSED: &str = "Rifiutate";
/// Schede (P19): valore dell'URL (`?scheda=…`, anche stato della server
/// function) ed etichetta. «Rifiutate» comprende anche le revocate;
/// `superseded` e `withdrawn` si vedono solo dalla v1 con `status`.
pub const TABS: [(&str, &str); 3] = [
    ("pending", TAB_PENDING),
    ("approved", TAB_APPROVED),
    ("refused", TAB_REFUSED),
];

/// La scheda valida per un valore dell'URL; la prima se non è nota.
pub fn tab_value(value: Option<&str>) -> &'static str {
    TABS.iter()
        .find(|(tab, _)| Some(*tab) == value)
        .map_or(TABS[0].0, |(tab, _)| *tab)
}

/// `Badge` del numero di richieste in attesa.
pub fn pending_badge(count: u64) -> String {
    format!("{count} in attesa")
}

pub const EMPTY_TITLE: &str = "Nessuna richiesta";
pub const EMPTY_PENDING: &str = "Quando un tenant salva uno script che chiede di lanciare un programma, la richiesta compare qui.";
pub const EMPTY_APPROVED: &str = "I programmi che approvi compaiono qui.";
pub const EMPTY_REFUSED: &str = "Le richieste che rifiuti o revochi compaiono qui.";
pub const LOAD_MORE: &str = "Carica altre";

// ---------------------------------------------------------- elenco ----

pub const COL_TENANT: &str = "Tenant";
pub const COL_SCRIPT: &str = "Script";
pub const COL_NAME: &str = "Nome";
pub const COL_PATH: &str = "Percorso";
pub const COL_STATUS: &str = "Stato";
pub const COL_REASON: &str = "Motivo";
pub const COL_DATE: &str = "Richiesta il";
pub const SHOW: &str = "Apri";
pub const SEARCH_PLACEHOLDER: &str = "Cerca per tenant, script, nome, percorso o motivo";

/// Lo stato di un'approvazione in italiano.
pub fn status_label(status: ApprovalStatus) -> &'static str {
    match status {
        ApprovalStatus::Pending => "In attesa",
        ApprovalStatus::Approved => "Approvata",
        ApprovalStatus::Refused => "Rifiutata",
        ApprovalStatus::Revoked => "Revocata",
        ApprovalStatus::Superseded => "Superata",
        ApprovalStatus::Withdrawn => "Ritirata",
    }
}

/// Gli argomenti di una richiesta in una riga: un testo fisso fra
/// virgolette, un'espressione regolare fra barre.
pub fn args_label(args: &[ArgRule]) -> String {
    if args.is_empty() {
        return "nessun argomento".to_string();
    }
    args.iter()
        .map(|rule| match rule {
            ArgRule::Literal(text) => format!("«{text}»"),
            ArgRule::Pattern(pattern) => format!("/{pattern}/"),
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Percorso e argomenti, per la conferma di ogni decisione.
pub fn request_line(request: &ExecGrant) -> String {
    format!("{} {}", request.path, args_label(&request.args))
}

// ---------------------------------------------------------- dettaglio ----

pub const DETAIL_TITLE: &str = "Richiesta di un programma";
pub const SECTION_REQUEST: &str = "Richiesta";
pub const SECTION_CHECKS: &str = "Controlli sul file";
pub const SECTION_HASHES: &str = "Impronte del programma";
pub const SECTION_CODE: &str = "Codice dello script";
pub const FIELD_TENANT: &str = "Tenant";
pub const FIELD_SCRIPT: &str = "Script";
pub const FIELD_NAME: &str = "Nome della richiesta";
pub const FIELD_PATH: &str = "Percorso";
pub const FIELD_ARGS: &str = "Argomenti";
pub const FIELD_READ_PATHS: &str = "Percorsi in lettura";
pub const FIELD_REASON: &str = "Motivo";
pub const FIELD_STATUS: &str = "Stato";
pub const FIELD_REQUESTED_BY: &str = "Richiesta da";
pub const FIELD_DECIDED_BY: &str = "Decisa da";
pub const NO_READ_PATHS: &str = "nessuno";
pub const CODE_STALE_TITLE: &str = "Il codice non è più corrente";
pub const CODE_STALE: &str = "Lo script o la richiesta sono cambiati dopo questa richiesta: il codice non si mostra e la richiesta non si può approvare. Il tenant ne ha già una nuova.";
pub const HASH_AT_APPROVAL: &str = "Impronta approvata";
pub const HASH_NOW: &str = "Impronta attuale";
pub const HASH_NONE: &str = "non ancora approvato";
pub const HASH_UNKNOWN: &str = "non leggibile";
pub const HASH_NOTE: &str = "Le impronte sono solo un'informazione: all'esecuzione contano i controlli sul file, non l'uguaglianza delle impronte.";
pub const NOTE_LABEL: &str = "Nota";
pub const NOTE_HINT: &str = "Il tenant la legge accanto alla richiesta. Obbligatoria per rifiutare, facoltativa per approvare e per revocare. Al massimo 500 caratteri.";
/// Caratteri al più della nota (come lo strato di servizio).
pub const MAX_NOTE_CHARS: usize = 500;

/// Il nome di un controllo sul file (P4), in italiano.
pub fn check_label(name: FileCheckName) -> &'static str {
    match name {
        FileCheckName::AllowedDir => "Cartella ammessa",
        FileCheckName::RegularFile => "File regolare",
        FileCheckName::OwnerRoot => "Di proprietà di root",
        FileCheckName::NotWritable => "Non scrivibile da altri",
        FileCheckName::Ancestors => "Cartelle superiori sicure",
        FileCheckName::Format => "Formato eseguibile",
        FileCheckName::Interpreter => "Interprete",
        FileCheckName::Loader => "Caricatore",
        FileCheckName::ReadPaths => "Percorsi in lettura",
    }
}

/// Il linguaggio dello script, accanto al suo codice: solo se il codice è
/// ancora quello della richiesta.
pub fn language_label(detail: &ExecApprovalDetail) -> Option<&'static str> {
    detail
        .language
        .filter(|_| detail.code_current)
        .map(crate::scripts::language_name)
}

/// Le due impronte da affiancare: quella all'approvazione e quella di
/// adesso (solo per informazione).
pub fn hash_pair(detail: &ExecApprovalDetail) -> (Option<String>, Option<String>) {
    (
        detail
            .approval
            .program
            .as_ref()
            .map(|program| program.sha256_at_approval.clone()),
        detail.current.as_ref().map(|now| now.sha256.clone()),
    )
}

/// «Approva» è possibile se la richiesta è in attesa, il codice è ancora
/// quello della richiesta e tutti i controlli sul file sono verdi.
pub fn approve_enabled(detail: &ExecApprovalDetail) -> bool {
    detail.approval.status == ApprovalStatus::Pending
        && detail.code_current
        && !detail.checks.is_empty()
        && detail.checks.iter().all(|check| check.ok)
        && detail.current.is_some()
}

/// La nota di un rifiuto: obbligatoria, al più [`MAX_NOTE_CHARS`] caratteri.
pub fn refuse_note_ok(note: &str) -> bool {
    let note = note.trim();
    !note.is_empty() && note.chars().count() <= MAX_NOTE_CHARS
}

// ---------------------------------------------------------- decisioni ----

pub const APPROVE: &str = "Approva";
pub const REFUSE: &str = "Rifiuta";
pub const REVOKE: &str = "Revoca";
pub const CANCEL: &str = "Annulla";
pub const APPROVE_DISABLED: &str =
    "Non si può approvare: un controllo sul file è rosso o il codice non è più corrente.";

pub fn approve_question(tenant: &str, script: &str, name: &str) -> String {
    format!("Approvare «{name}» dello script {script} di {tenant}?")
}

pub fn refuse_question(tenant: &str, script: &str, name: &str) -> String {
    format!("Rifiutare «{name}» dello script {script} di {tenant}?")
}

pub fn revoke_question(tenant: &str, script: &str, name: &str) -> String {
    format!("Revocare «{name}» dello script {script} di {tenant}?")
}

pub const APPROVE_TEXT: &str = "Lo script potrà lanciare questo programma, con questi argomenti, finché il codice dello script e la richiesta restano quelli che hai visto.";
pub const REFUSE_TEXT: &str =
    "Il programma non gira. Il tenant legge la tua nota e può correggere la richiesta.";
pub const REVOKE_TEXT: &str = "Da subito lo script non può più lanciare questo programma: la richiesta torna al tenant come revocata.";
pub const CONFIRM_REQUEST: &str = "Richiesta confermata";

/// Avviso dell'esito dall'URL (`?esito=…`).
pub fn decision_notice(outcome: Option<String>) -> Option<&'static str> {
    let outcome = outcome?;
    [
        ("approvata", "Approvazione concessa."),
        ("rifiutata", "Richiesta rifiutata: il tenant legge la nota."),
        ("revocata", "Approvazione revocata."),
    ]
    .into_iter()
    .find(|(value, _)| *value == outcome)
    .map(|(_, text)| text)
}

// -------------------------------------------------------------- errori ----

pub const NOT_FOUND: &str = "Richiesta non trovata";
/// L'approvazione non è possibile: un controllo sul file non passa.
pub const PROGRAM_INVALID: &str =
    "Il programma non supera i controlli sul file: l'approvazione non è possibile.";
/// Il codice o la richiesta sono cambiati.
pub const SUPERSEDED: &str =
    "Il codice dello script o la richiesta sono cambiati: ricarica l'elenco.";
/// La richiesta non è nello stato giusto per la decisione.
pub const NOT_PENDING: &str = "La richiesta non è più nello stato giusto: ricarica l'elenco.";
pub const NOTE_REQUIRED: &str = "Per rifiutare scrivi una nota: il tenant la legge.";
pub const NOTE_TOO_LONG: &str = "La nota è lunga al più 500 caratteri.";
pub const STORE_DOWN: &str = "Il database non ha risposto: riprova fra poco.";

/// Messaggi dell'elenco chiuso di questa pagina.
pub const MESSAGES: &[&str] = &[
    NOT_FOUND,
    PROGRAM_INVALID,
    SUPERSEDED,
    NOT_PENDING,
    NOTE_REQUIRED,
    NOTE_TOO_LONG,
    STORE_DOWN,
];

#[cfg(test)]
mod tests {
    use super::*;
    use yggdrasil_wire::scripts::{ExecApprovalView, FileCheck};

    fn request() -> ExecGrant {
        ExecGrant {
            name: "cancello".into(),
            path: "/usr/local/bin/apri-varco".into(),
            args: vec![
                ArgRule::Literal("--varco".into()),
                ArgRule::Pattern("[0-9]+".into()),
            ],
            read_paths: Vec::new(),
            reason: "apre il varco".into(),
        }
    }

    fn detail(checks: Vec<bool>, current: bool) -> ExecApprovalDetail {
        let approval = ExecApprovalView {
            id: "1".into(),
            tenant: "acme".into(),
            script_id: "s".into(),
            script_name: "apri".into(),
            exec_name: "cancello".into(),
            revision: 1,
            code_sha256: "aa".into(),
            request_sha256: "bb".into(),
            request: request(),
            status: ApprovalStatus::Pending,
            program: None,
            requested_at: yggdrasil_wire::Timestamp(0),
            requested_by: "admin".into(),
            decided_at: None,
            decided_by: None,
            note: None,
        };
        ExecApprovalDetail {
            approval,
            code: current.then(|| "function main() {}".to_string()),
            code_current: current,
            language: current.then_some(yggdrasil_wire::scripts::Language::Javascript),
            checks: checks
                .into_iter()
                .map(|ok| FileCheck {
                    name: FileCheckName::AllowedDir,
                    ok,
                    detail: None,
                })
                .collect(),
            current: Some(yggdrasil_wire::scripts::ProgramNow {
                canonical_path: "/usr/local/bin/apri-varco".into(),
                sha256: "cc".into(),
                size: 1,
                interpreter_sha256: None,
                loader_sha256: None,
            }),
        }
    }

    #[test]
    fn args_and_request_read_in_italian() {
        assert_eq!(args_label(&[]), "nessun argomento");
        assert_eq!(args_label(&request().args), "«--varco» /[0-9]+/");
        assert_eq!(
            request_line(&request()),
            "/usr/local/bin/apri-varco «--varco» /[0-9]+/"
        );
    }

    #[test]
    fn tabs_default_to_pending() {
        assert_eq!(tab_value(None), "pending");
        assert_eq!(tab_value(Some("refused")), "refused");
        assert_eq!(tab_value(Some("superseded")), "pending");
        assert_eq!(pending_badge(3), "3 in attesa");
    }

    #[test]
    fn approve_needs_green_checks_and_current_code() {
        assert!(approve_enabled(&detail(vec![true, true], true)));
        assert!(!approve_enabled(&detail(vec![true, false], true)));
        assert!(!approve_enabled(&detail(vec![true, true], false)));
        assert!(!approve_enabled(&detail(Vec::new(), true)));
    }

    #[test]
    fn refuse_needs_a_note() {
        assert!(!refuse_note_ok(" "));
        assert!(refuse_note_ok("percorso sbagliato"));
        assert!(!refuse_note_ok(&"x".repeat(MAX_NOTE_CHARS + 1)));
    }

    #[test]
    fn hashes_side_by_side() {
        let view = detail(vec![true], true);
        assert_eq!(hash_pair(&view), (None, Some("cc".to_string())));
    }

    #[test]
    fn notices_come_from_a_closed_list() {
        assert!(decision_notice(Some("approvata".into())).is_some());
        assert_eq!(decision_notice(Some("altro".into())), None);
        assert_eq!(decision_notice(None), None);
    }
}
