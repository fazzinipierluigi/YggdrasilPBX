//! Testi e regole pure degli script (Fase 5, pezzo 4a, spec
//! `2026-12-17-phase5-muspell-js-design.md` §12, §13, §19, §23), condivisi
//! fra il pannello web, la TUI e il server: la libreria in breve, l'avviso
//! dell'isolamento, i messaggi dell'elenco chiuso e la costruzione del
//! passo `script` dell'editor comune. Nessuna dipendenza dal server, quindi
//! si compila anche per il browser.
//!
//! Il valore di una credenziale non è mai qui: un permesso di credenziale
//! porta solo l'identificatore del segreto.

use yggdrasil_wire::destination::Destination;
use yggdrasil_wire::flow::{DEFAULT_SCRIPT_TIMEOUT_S, ScriptDestination, ScriptStep, Step};
use yggdrasil_wire::scripts::{Language, Scheme};

// ------------------------------------------------------------ titoli ----

/// Voce della barra e titolo della pagina.
pub const TITLE: &str = "Script";
pub const DESCRIPTION: &str = "Codice JavaScript o Python eseguito in isolamento dai passi Script di attuatori e instradamenti dinamici, con permessi di rete e credenziali.";
/// Titolo della pagina di uno script nuovo.
pub const NEW_SCRIPT: &str = "Nuovo script";
pub const NEW_DESCRIPTION: &str =
    "Nome, codice e permessi. Lo script non gira finché un passo Script non lo usa.";

// ---------------------------------------------------------- elenco ----

pub const COL_NAME: &str = "Nome";
pub const COL_LANGUAGE: &str = "Linguaggio";
pub const COL_GRANTS: &str = "Permessi";
pub const COL_USED_BY: &str = "Uso";
pub const LANGUAGE_JAVASCRIPT: &str = "JavaScript";
pub const LANGUAGE_PYTHON: &str = "Python";
/// Etichetta del campo e della riga del linguaggio.
pub const LANGUAGE_LABEL: &str = "Linguaggio";
pub const LANGUAGE_HINT: &str =
    "Si sceglie alla creazione e poi non si cambia: per l'altro linguaggio crea un nuovo script.";
pub const EMPTY_TITLE: &str = "Nessuno script";
pub const EMPTY_DESCRIPTION: &str = "Uno script legge le variabili della chiamata, interroga i servizi ammessi dai suoi permessi e restituisce variabili o una destinazione a un passo Script.";
pub const DELETE_DESCRIPTION: &str =
    "Lo script sparisce. Se un attuatore o un instradamento lo usa, l'eliminazione è rifiutata.";

/// Il nome del linguaggio come lo legge chi usa il pannello.
pub const fn language_name(language: Language) -> &'static str {
    match language {
        Language::Javascript => LANGUAGE_JAVASCRIPT,
        Language::Python => LANGUAGE_PYTHON,
    }
}

/// Il codice del linguaggio (valore del campo e dell'API).
pub const fn language_code(language: Language) -> &'static str {
    match language {
        Language::Javascript => "javascript",
        Language::Python => "python",
    }
}

/// Il linguaggio di un codice (`javascript`, `python`); `None` per altro.
pub fn language_of(code: &str) -> Option<Language> {
    match code {
        "javascript" => Some(Language::Javascript),
        "python" => Some(Language::Python),
        _ => None,
    }
}

/// Le due scelte del campo «Linguaggio»: codice ed etichetta.
pub fn language_options() -> Vec<(String, String)> {
    [Language::Javascript, Language::Python]
        .into_iter()
        .map(|language| {
            (
                language_code(language).to_string(),
                language_name(language).to_string(),
            )
        })
        .collect()
}

/// `Badge` dei permessi di rete.
pub fn network_badge(count: u32) -> String {
    format!("Rete {count}")
}

/// `Badge` dei permessi di credenziale.
pub fn credentials_badge(count: u32) -> String {
    format!("Credenziali {count}")
}

/// `Badge` dei programmi (pezzo 4b).
pub fn programs_badge(count: u32) -> String {
    format!("Programmi {count}")
}

/// `Badge` dei permessi di database (pezzo 6).
pub fn databases_badge(count: u32) -> String {
    format!("Database {count}")
}

/// `Badge` di chi usa lo script.
pub fn used_by_badge(count: u32) -> String {
    format!("Usato da {count}")
}

// ---------------------------------------------------------- schede ----

pub const TAB_CODE: &str = "Codice";
pub const TAB_GRANTS: &str = "Permessi";
pub const TAB_USAGE: &str = "Uso";
/// Schede della pagina: valore dell'URL (`?scheda=…`) ed etichetta.
pub const TABS: [(&str, &str); 3] = [
    ("codice", TAB_CODE),
    ("permessi", TAB_GRANTS),
    ("uso", TAB_USAGE),
];

// ------------------------------------------------------------ codice ----

pub const FIELD_NAME: &str = "Nome";
pub const FIELD_NAME_HINT: &str = "Lettere ASCII, cifre e _, da 1 a 64 caratteri, diverso da new. Si può cambiare: i passi citano lo script per identificatore.";
pub const FIELD_DESCRIPTION: &str = "Descrizione (facoltativa)";
pub const FIELD_CODE: &str = "Codice";
pub const FIELD_CODE_HINT: &str = "Definisci una funzione main(vars): riceve le variabili della chiamata e restituisce { vars, destination } oppure niente.";
/// `console.log` non esiste negli script (§12.2).
pub const CONSOLE_NOTE: &str = "console.log non esiste: per scrivere nel registro usa log.info o log.warn. La verifica controlla solo la sintassi.";
/// `print`, `open` e `input` non esistono in Python (§11.4).
pub const PYTHON_NOTE: &str = "print, open e input non esistono: per scrivere nel registro usa log.info o log.warn. La verifica controlla solo la sintassi: un import non ammesso fallisce quando lo script gira.";
pub const CHECK: &str = "Verifica";
pub const CHECK_OK_TITLE: &str = "Il codice si compila";
pub const CHECK_OK: &str = "Nessun errore di sintassi. La verifica non esegue il codice.";
pub const CHECK_FAILED_TITLE: &str = "Il codice non si compila";
pub const SAVE: &str = "Salva";

/// Byte del codice, con il massimo (§13.1).
pub fn code_bytes_label(bytes: usize) -> String {
    format!("{bytes} byte su 65536")
}

/// Il modello di un codice nuovo, per linguaggio (P11).
pub const fn template(language: Language) -> &'static str {
    match language {
        Language::Javascript => TEMPLATE_JAVASCRIPT,
        Language::Python => TEMPLATE_PYTHON,
    }
}

pub const TEMPLATE_JAVASCRIPT: &str = r#"function main(vars) {
  const r = http.request({
    url: "https://crm.example.com/clienti/" + encodeURIComponent(vars["caller.number"]),
    credential: "crm",
  });
  if (r.status !== 200) {
    log.warn("CRM: " + r.status);
    return;
  }
  const c = r.json();
  const scadute = c.fatture.filter((f) => f.scaduta && f.giorni > 30).length;
  if (scadute > 2 && !c.premium) {
    return { vars: { moroso: "si" }, destination: "amministrazione" };
  }
  return { vars: { moroso: "no" } };
}
"#;

/// Il modello Python: l'esempio della §12.1 con la funzione d'appoggio
/// `quote` scritta nello script (la libreria non ha `urllib`).
pub const TEMPLATE_PYTHON: &str = r#"def quote(text):
    safe = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_.~"
    return "".join(
        c if c in safe else "".join("%%%02X" % b for b in c.encode("utf-8"))
        for c in text
    )


def main(vars):
    r = http.request(
        "https://crm.example.com/clienti/" + quote(vars["caller.number"]),
        credential="crm",
    )
    if r.status != 200:
        log.warn("CRM: %d" % r.status)
        return None
    c = r.json()
    scadute = len([f for f in c["fatture"] if f["scaduta"] and f["giorni"] > 30])
    if scadute > 2 and not c["premium"]:
        return {"vars": {"moroso": "si"}, "destination": "amministrazione"}
    return {"vars": {"moroso": "no"}}
"#;

/// Il campo del codice, per linguaggio.
pub const fn code_hint(language: Language) -> &'static str {
    match language {
        Language::Javascript => FIELD_CODE_HINT,
        Language::Python => FIELD_CODE_HINT_PYTHON,
    }
}
pub const FIELD_CODE_HINT_PYTHON: &str = "Definisci una funzione main(vars): riceve un dict di sola lettura con le variabili della chiamata e restituisce {\"vars\": …, \"destination\": …} oppure None.";

/// Il dialogo del cambio di linguaggio con del codice già scritto (P11).
pub const SWITCH_TITLE: &str = "Cambiare linguaggio?";
pub const SWITCH_REPLACE: &str = "Sostituisci";
pub const SWITCH_KEEP: &str = "Tieni il codice";

/// La domanda del dialogo, con il linguaggio scelto.
pub fn switch_description(target: Language) -> String {
    let name = language_name(target);
    format!(
        "Il codice scritto resta: non è codice {name}. «{SWITCH_REPLACE}» lo cancella e mette il modello {name}; «{SWITCH_KEEP}» cambia solo il linguaggio."
    )
}

/// Titolo del riquadro della libreria.
pub const LIBRARY_TITLE: &str = "Libreria";
pub const LIBRARY_DESCRIPTION: &str =
    "Gli unici oggetti globali degli script, oltre al linguaggio standard.";
/// La §12 in breve, una voce per riga.
pub const LIBRARY: [&str; 6] = [
    "main(vars): vars è un oggetto congelato con le variabili della sequenza, tutte testo (vars[\"caller.number\"]).",
    "Valore restituito: niente, oppure { vars: { … }, destination: \"chiave\" }; le variabili solo fra quelle dichiarate nel passo, ognuna al più 4 KiB.",
    "http.request({ method, url, headers, body, credential, timeout_ms }): sincrona, solo verso gli host dei permessi di rete; restituisce { status, headers, body, json() }.",
    "credential: il nome di un permesso di credenziale; il valore non è mai leggibile dallo script.",
    "log.info(testo), log.warn(testo): righe del registro delle esecuzioni, al più 50 da 500 caratteri.",
    "Niente fetch, require, process né console. Un errore di http.request è un'eccezione HttpError con code.",
];

/// La libreria di Python in breve (§12.2), una voce per riga.
pub const PYTHON_LIBRARY: [&str; 6] = [
    "main(vars): vars è un dict di sola lettura con le variabili della sequenza, tutte testo (vars[\"caller.number\"]). Può essere async def, ma senza ciclo di eventi: non si può attendere nulla.",
    "Valore restituito: None, oppure {\"vars\": {…}, \"destination\": \"chiave\"}; le variabili solo fra quelle dichiarate nel passo, ognuna al più 4 KiB. I valori diventano testo: bool in true o false, None in vuoto, numeri in decimale, dict e list in JSON.",
    "http.request(url, method=\"GET\", headers=None, body=None, credential=None, timeout_ms=None): sincrona, solo verso gli host dei permessi di rete; restituisce un oggetto con status, headers, body e json().",
    "credential: il nome di un permesso di credenziale; il valore non è mai leggibile dallo script.",
    "log.info(testo), log.warn(testo): righe del registro delle esecuzioni, al più 50 da 500 caratteri.",
    "Un errore di http.request è un'eccezione HttpError con code.",
];

/// La libreria di `exec.run` per Python (§12.2).
pub const PYTHON_EXEC_LIBRARY: [&str; 4] = [
    "exec.run(nome, argomenti, stdin=\"\"): lancia un programma richiesto e approvato; nome e argomenti (una lista di testi) devono rispettare la richiesta. Restituisce un oggetto con exit, signal, stdout, stderr, timed_out e truncated.",
    "ExecError.code: not_granted (nome non richiesto), pending, refused, revoked (stato dell'approvazione), args (argomenti non conformi), exec_missing (programma sparito o non eseguibile), limit (troppe chiamate), timeout, sandbox.",
    "Una regola «Espressione» deve coincidere con tutto l'argomento: a|b vale come (a|b). \\d ammette anche le cifre non latine: per sole cifre latine usa [0-9].",
    "stdin al più 16 KiB; stdout e stderr si troncano (truncated) e tornano solo allo script.",
];

/// I moduli che uno script Python può importare (§13.1).
pub const PYTHON_MODULES: [&str; 14] = [
    "json",
    "re",
    "datetime",
    "time",
    "math",
    "base64",
    "binascii",
    "hashlib",
    "string",
    "struct",
    "collections",
    "functools",
    "itertools",
    "operator",
];

/// Titolo del riquadro dei limiti di Python (§23.2).
pub const PYTHON_LIMITS_TITLE: &str = "Limiti di Python";

/// I limiti dichiarati di Python (§23.2), una voce per riga.
pub fn python_limits() -> Vec<String> {
    vec![
        "Python 3.14 (RustPython 0.6.0), un processo isolato per passo.".to_string(),
        format!(
            "Niente estensioni C, niente pip, niente moduli fuori dall'elenco: {}. Un altro import fallisce quando lo script gira, non alla verifica.",
            PYTHON_MODULES.join(", ")
        ),
        "Niente print, open, input: per scrivere nel registro c'è log.info.".to_string(),
        "Niente file, rete diretta, thread, processi, time.sleep; l'ora è in UTC (usa le variabili now.* per quella del tenant).".to_string(),
        "exec è la libreria dei programmi approvati, non il builtin di Python.".to_string(),
        "Memoria 64 MiB, tempo quello del passo.".to_string(),
    ]
}

// -------------------------------------------------------------- permessi ----

pub const NETWORK_TITLE: &str = "Rete";
pub const NETWORK_DESCRIPTION: &str = "Host che lo script può raggiungere: schema, host e porta devono coincidere esattamente. Niente caratteri jolly; http vale solo verso le reti interne ammesse.";
pub const FIELD_SCHEME: &str = "Schema";
pub const FIELD_HOST: &str = "Host";
pub const FIELD_HOST_HINT: &str = "Nome DNS in minuscolo o indirizzo IP.";
pub const FIELD_PORT: &str = "Porta";
pub const FIELD_PORT_HINT: &str = "Vuota: 443 per https, 80 per http, 5432 per PostgreSQL, 3306 per MySQL/MariaDB, 1433 per SQL Server, 27017 per MongoDB.";
/// Schemi della rete: valore del JSON ed etichetta. I quattro motori di
/// database (pezzo 6) valgono solo per i permessi di database; MariaDB usa
/// `mysql`.
pub const SCHEMES: [(&str, &str); 6] = [
    ("https", "https"),
    ("http", "http"),
    ("postgres", "PostgreSQL"),
    ("mysql", "MySQL/MariaDB"),
    ("mssql", "SQL Server"),
    ("mongodb", "MongoDB"),
];

/// La porta proposta per uno schema (segnaposto del campo «Porta»).
pub fn scheme_port(scheme: Scheme) -> String {
    scheme.default_port().to_string()
}

/// Il nome di un motore di database (`postgres`, `mysql`, `mssql`,
/// `mongodb`) come lo legge chi usa il pannello; un altro resta com'è.
pub fn engine_name(engine: &str) -> String {
    match engine {
        "postgres" => "PostgreSQL",
        "mysql" => "MySQL/MariaDB",
        "mssql" => "SQL Server",
        "mongodb" => "MongoDB",
        other => return other.to_string(),
    }
    .to_string()
}
pub const ADD_HOST: &str = "Aggiungi host";
pub const REMOVE_ROW: &str = "Togli";
pub const NO_HOSTS: &str = "Nessun host: lo script non raggiunge la rete.";
/// Un host citato da una credenziale o da un database, senza `Vault:
/// Scrittura`.
pub const HOST_LOCKED: &str = "citato da una credenziale o da un database";

pub const CREDENTIALS_TITLE: &str = "Credenziali";
pub const CREDENTIALS_DESCRIPTION: &str = "Segreti del portafoglio che lo script usa per nome in http.request: il valore va solo nelle richieste verso gli host scelti e lo script non lo legge mai.";
pub const FIELD_CREDENTIAL_NAME: &str = "Nome nello script";
pub const FIELD_SECRET: &str = "Credenziale del portafoglio";
pub const FIELD_SECRET_ID: &str = "Identificatore della credenziale";
pub const FIELD_MODE: &str = "Modalità";
pub const FIELD_HEADER_NAME: &str = "Nome dell'intestazione";
pub const FIELD_PARAM: &str = "Nome del parametro";
pub const FIELD_CREDENTIAL_HOSTS: &str = "Host ammessi";
pub const ADD_CREDENTIAL: &str = "Aggiungi credenziale";
pub const NO_CREDENTIALS: &str = "Nessuna credenziale.";
pub const NO_NETWORK_FOR_HOSTS: &str = "Aggiungi prima un host nella rete.";
/// Le credenziali senza `Vault: Scrittura` (§13.3).
pub const CREDENTIALS_READ_ONLY: &str = "Per cambiare le credenziali, o lo schema, l'host e la porta degli host che citano, serve il permesso «Credenziali: Scrittura»: qui si possono solo guardare.";
/// Modalità di una credenziale: codice ed etichetta.
pub const MODES: [(&str, &str); 4] = [
    ("bearer", "Bearer (Authorization)"),
    ("basic", "Basic (utente e password)"),
    ("header", "Intestazione"),
    ("query", "Parametro dell'URL"),
];

// Database (pezzo 6, spec dei database §13.2, §26).
pub const DATABASES_TITLE: &str = "Database";
pub const DATABASES_DESCRIPTION: &str = "Database che lo script usa per nome con la libreria db. La stringa di connessione è un segreto del portafoglio di tipo Database: lo script non la legge mai. Ogni host della stringa deve stare fra gli host scelti, e nella rete con lo schema del suo motore.";
pub const FIELD_DATABASE_NAME: &str = "Nome nello script";
pub const FIELD_DATABASE_NAME_HINT: &str = "Il primo argomento di db.query, db.find e delle altre funzioni: lettere ASCII, cifre e _, unico fra i database dello script.";
pub const FIELD_DATABASE_SECRET: &str = "Stringa di connessione del portafoglio";
pub const FIELD_DATABASE_SECRET_ID: &str = "Identificatore del segreto";
pub const CHOOSE_DATABASE_SECRET: &str = "Scegli un segreto di tipo Database";
pub const NO_DATABASE_SECRETS: &str =
    "Il portafoglio non ha segreti di tipo Database: crealo prima fra le credenziali.";
pub const FIELD_DATABASE_HOSTS: &str = "Host del database";
pub const NO_DATABASE_NETWORK: &str = "Aggiungi prima nella rete un host con lo schema del database (PostgreSQL, MySQL/MariaDB, SQL Server o MongoDB).";
pub const ADD_DATABASE: &str = "Aggiungi database";
pub const NO_DATABASES: &str = "Nessun database.";
/// Il consiglio per MongoDB (§13.4).
pub const REPLICA_SET_HINT: &str = "MongoDB con un replica set: elenca tutti i membri del replica set, nella rete e fra gli host. Un membro non elencato non si raggiunge.";
pub const DATABASES_LIMITS_HINT: &str = "Al più 4 database per script e 10 host per database. Usa un utente del database con i soli permessi che servono: il centralino non sostituisce i permessi del database.";
/// I database senza `Vault: Scrittura` (§13.3).
pub const DATABASES_READ_ONLY: &str = "Per cambiare i database, o lo schema, l'host e la porta degli host che citano, serve il permesso «Credenziali: Scrittura»: qui si possono solo guardare.";
pub const DATABASE_PROBLEMS_TITLE: &str = "Database da controllare";

/// Un permesso di database in sola lettura: nome, segreto e host.
pub fn database_text(name: &str, secret: &str, hosts: &[String]) -> String {
    format!("{name}: segreto {secret}, host {}", hosts.join(", "))
}

pub const PROGRAMS_TITLE: &str = "Programmi";
pub const PROGRAMS_DESCRIPTION: &str = "Programmi che lo script può lanciare con exec.run. Ogni richiesta aspetta l'approvazione della piattaforma e vale solo con questo codice e questi argomenti: se li cambi, torna in attesa.";
pub const FIELD_PROGRAM_NAME: &str = "Nome nello script";
pub const FIELD_PROGRAM_NAME_HINT: &str =
    "Il nome che exec.run riceve: lettere ASCII, cifre e _, unico nello script.";
pub const FIELD_PROGRAM_PATH: &str = "Percorso del programma";
pub const FIELD_PROGRAM_PATH_HINT: &str = "Assoluto, sotto /usr/bin, /usr/sbin, /usr/local/bin, /usr/local/sbin, /bin, /sbin od /opt; di proprietà di root e non scrivibile da altri.";
pub const FIELD_PROGRAM_ARGS: &str = "Argomenti";
pub const FIELD_PROGRAM_ARGS_HINT: &str = "Una regola per argomento, in ordine: lo script deve passarne esattamente tanti. «Testo fisso» confronta l'argomento intero; «Espressione» è una regex che deve coincidere con tutto l'argomento.";
pub const FIELD_ARG_KIND: &str = "Tipo";
pub const FIELD_ARG_VALUE: &str = "Valore";
pub const ARG_KINDS: [(&str, &str); 2] = [("literal", "Testo fisso"), ("pattern", "Espressione")];
pub const ADD_ARG: &str = "Aggiungi argomento";
pub const NO_ARGS: &str = "Nessun argomento: lo script lancia il programma senza argomenti.";
pub const FIELD_READ_PATHS: &str = "File che il programma può leggere";
pub const FIELD_READ_PATHS_HINT: &str = "Percorsi assoluti in sola lettura, oltre alle librerie di sistema. Mai cartelle del centralino, /home, /root, /tmp né /run.";
pub const FIELD_READ_PATH: &str = "Percorso";
pub const ADD_READ_PATH: &str = "Aggiungi percorso";
pub const FIELD_PROGRAM_REASON: &str = "Motivo";
pub const FIELD_PROGRAM_REASON_HINT: &str =
    "La piattaforma lo legge per decidere: perché serve il programma e che cosa fa.";
pub const ADD_PROGRAM: &str = "Aggiungi programma";
pub const NO_PROGRAMS: &str = "Nessun programma: lo script non lancia nulla.";
/// Dei programmi non validi nel loro insieme.
pub const INVALID_PROGRAMS: &str = "Le richieste di programmi non sono valide: al più 4, con nomi diversi, percorsi sotto le cartelle ammesse e regole degli argomenti corrette";
/// La riga è stata modificata e non ancora salvata.
pub const PROGRAM_EDITED: &str = "Modificata: da salvare, poi serve una nuova approvazione";
pub const PLATFORM_NOTE: &str = "Nota della piattaforma";

/// Lo stato di una richiesta `exec` visto dal tenant.
pub fn grant_status_label(status: yggdrasil_wire::scripts::GrantStatus) -> &'static str {
    use yggdrasil_wire::scripts::GrantStatus;
    match status {
        GrantStatus::Pending => "In attesa della piattaforma",
        GrantStatus::Approved => "Approvato",
        GrantStatus::Refused => "Rifiutato",
        GrantStatus::Revoked => "Revocato",
    }
}

/// La libreria di `exec.run` (§16.4), una voce per riga: la chiamata, il
/// risultato, i codici di `ExecError` e la nota sulle espressioni (P7).
pub const EXEC_LIBRARY: [&str; 4] = [
    "exec.run(nome, argomenti, { stdin }): lancia un programma richiesto e approvato; nome e argomenti (testi) devono rispettare la richiesta. Restituisce { exit, signal, stdout, stderr, timed_out, truncated }.",
    "ExecError.code: not_granted (nome non richiesto), pending, refused, revoked (stato dell'approvazione), args (argomenti non conformi), exec_missing (programma sparito o non eseguibile), limit (troppe chiamate), timeout, sandbox.",
    "Una regola «Espressione» deve coincidere con tutto l'argomento: a|b vale come (a|b). \\d ammette anche le cifre non latine: per sole cifre latine usa [0-9].",
    "stdin al più 16 KiB; stdout e stderr si troncano (truncated) e tornano solo allo script.",
];
/// Titolo della parte `db` del riquadro della libreria (pezzo 6, §16).
pub const DB_LIBRARY_TITLE: &str = "Database (db)";

/// La libreria `db` di JavaScript in breve (§16.2, §16.3, §20.1).
pub const DB_LIBRARY: [&str; 5] = [
    "db.query(nome, sql, params, { max_rows, timeout_ms }): lettura; restituisce { columns: [{ name, type }], rows: [{ colonna: valore }], truncated }. max_rows vale 100 se manca, al più 1000.",
    "db.execute(nome, sql, params, { timeout_ms }) restituisce { affected }; db.batch(nome, [{ sql, params }], { timeout_ms }) esegue fino a 16 enunciati in una transazione e restituisce { affected: [n, …] }.",
    "MongoDB: db.find(nome, collezione, filtro, { projection, sort, skip, limit, timeout_ms }), db.count(nome, collezione, filtro), db.insert(nome, collezione, documenti), db.update(nome, collezione, filtro, modifica, { many, upsert }), db.delete(nome, collezione, filtro, { many }); filtri e documenti in Extended JSON.",
    "nome: il nome di un permesso di database; la stringa di connessione non è mai leggibile dallo script.",
    "DbError.code: not_granted, invalid_request, limit, timeout, blocked, insecure, tls, network, auth, read_only, database, unsupported_type, too_large, secret_unavailable, invalid_secret, audit; DbError.index dice l'enunciato fallito di db.batch.",
];

/// La libreria `db` di Python in breve (§16.2-§16.4).
pub const PYTHON_DB_LIBRARY: [&str; 5] = [
    "db.query(nome, sql, params=None, *, max_rows=None, timeout_ms=None): lettura; restituisce un oggetto di sola lettura con columns, rows (dict) e truncated. max_rows vale 100 se manca, al più 1000.",
    "db.execute(nome, sql, params=None, *, timeout_ms=None) restituisce affected; db.batch(nome, statements, *, timeout_ms=None) esegue fino a 16 enunciati in una transazione.",
    "MongoDB: db.find(nome, collezione, filtro, projection=None, sort=None, skip=None, limit=None, timeout_ms=None), db.count, db.insert, db.update(nome, collezione, filtro, modifica, many=False, upsert=False), db.delete(nome, collezione, filtro, many=False); le opzioni sono argomenti per nome, filtri e documenti in Extended JSON.",
    "nome: il nome di un permesso di database; la stringa di connessione non è mai leggibile dallo script.",
    "DbError.code: not_granted, invalid_request, limit, timeout, blocked, insecure, tls, network, auth, read_only, database, unsupported_type, too_large, secret_unavailable, invalid_secret, audit; DbError.index dice l'enunciato fallito di db.batch.",
];

/// L'esempio della §16.2 in JavaScript.
pub const DB_EXAMPLE_JAVASCRIPT: &str = r#"function main(vars) {
  const r = db.query("crm",
    "SELECT id, nome, scaduto FROM clienti WHERE telefono = $1",
    [vars["caller.number"]], { max_rows: 1 });
  if (r.rows.length === 0) return { vars: { cliente: "no" } };
  const c = r.rows[0];
  db.execute("crm", "INSERT INTO chiamate (cliente_id, ora) VALUES ($1, now())", [c.id]);
  return { vars: { cliente: c.nome, moroso: c.scaduto ? "si" : "no" } };
}"#;

/// L'esempio della §16.2 in Python.
pub const DB_EXAMPLE_PYTHON: &str = r#"def main(vars):
    r = db.query("crm",
                 "SELECT id, nome, scaduto FROM clienti WHERE telefono = $1",
                 [vars["caller.number"]], max_rows=1)
    if not r.rows:
        return {"vars": {"cliente": "no"}}
    c = r.rows[0]
    db.execute("crm", "INSERT INTO chiamate (cliente_id, ora) VALUES ($1, now())", [c["id"]])
    return {"vars": {"cliente": c["nome"], "moroso": "si" if c["scaduto"] else "no"}}"#;

/// I segnaposto dei parametri, per motore (§16.2, Ruling 10).
pub const DB_PLACEHOLDERS: &str = "Segnaposto dei parametri, nella sintassi del motore: $1, $2 per PostgreSQL; ? per MySQL/MariaDB; @P1, @P2 per SQL Server. MongoDB usa filtri JSON, senza SQL.";
/// `query` non scrive (§18.1).
pub const DB_QUERY_READ_ONLY: &str = "query non scrive: gira in una transazione di sola lettura (in SQL Server annullata sempre, e solo gli effetti fuori transazione restano). Per scrivere usa execute o batch, che vanno nell'audit.";
/// Niente interpolazione (§16.2).
pub const DB_NO_INTERPOLATION: &str = "Niente interpolazione: usa i parametri. Non comporre l'SQL concatenando testo: ogni valore va in params.";

/// Titolo della tabella dei tipi (§17).
pub const DB_TYPES_TITLE: &str = "Tipi dei valori";
/// La tabella della §17.1 in breve: tipo nel database, valore che riceve lo
/// script e `columns[].type`.
pub const DB_TYPES: [&str; 15] = [
    "NULL → null (il tipo della colonna)",
    "boolean, bit → true o false (bool); tinyint(1) di MySQL resta un intero",
    "intero fino a ±(2⁵³−1) → numero; oltre → testo decimale (int)",
    "real, double, float → numero; NaN e ±Infinity → testo (float)",
    "numeric, decimal, money → testo decimale esatto, per esempio 12.30 (decimal)",
    "testo, char, enum, xml → testo (text)",
    "uuid, uniqueidentifier → testo minuscolo con trattini (uuid)",
    "date → YYYY-MM-DD (date); time → HH:MM:SS[.ffffff] (time)",
    "timestamp, datetime, datetime2 → YYYY-MM-DDTHH:MM:SS[.ffffff] (datetime)",
    "timestamptz, datetimeoffset, TIMESTAMP di MySQL → RFC 3339 in UTC con Z (datetime_tz)",
    "json, jsonb, JSON di MySQL → il valore JSON già letto (json)",
    "bytea, blob, binary, varbinary → base64 (binary)",
    "array di PostgreSQL → lista dei valori (array)",
    "altri tipi → il testo del server, oppure DbError unsupported_type con il nome della colonna (other)",
    "MongoDB → Extended JSON v2 rilassato ($oid, $date, $numberDecimal, $numberLong): la stessa forma si rimanda nei filtri",
];
pub const DB_TYPES_NOTE: &str = "Gli interi grandi arrivano come testo per non perdere precisione. La sessione è in UTC: l'ora del tenant è nelle variabili now.*.";

pub const OTHER_GRANTS: &str = "API del centralino e file: non disponibile in Fase 5.";

// ---------------------------------------------------------------- uso ----

pub const USAGE_TITLE: &str = "Chi usa lo script";
pub const NO_USERS: &str = "Nessun attuatore o instradamento dinamico usa questo script.";

/// Chi usa uno script (riferimenti del dominio, `"actuator <numero>
/// <nome>"`, `"dynamic_route <nome>"`): etichetta e collegamento alla sua
/// pagina, se il tipo è noto.
pub fn user_link(tenant: &str, raw: &str) -> (String, Option<String>) {
    let label = crate::dynamic_routes::in_use_label(raw);
    let href = match raw.split_once(' ') {
        Some(("actuator", rest)) => {
            let number = rest.split(' ').next().unwrap_or(rest);
            Some(format!("/{tenant}/admin/actuators/{number}"))
        }
        Some(("dynamic_route", name)) => Some(format!("/{tenant}/admin/dynamic-routes/{name}")),
        _ => None,
    };
    (label, href)
}

// ------------------------------------------------------------ isolamento ----

/// Titolo dell'avviso dell'isolamento (§10.6), non chiudibile.
pub const SANDBOX_TITLE: &str = "Gli script non possono girare su questo server";
pub const SANDBOX_TEXT: &str = "Il kernel non offre l'isolamento richiesto (Landlock e seccomp): ogni passo Script fallisce con «sandbox» e la verifica del codice non parte. Gli script si possono comunque scrivere e salvare.";
/// Il motivo dato dall'ultima sonda.
pub fn sandbox_reason(reason: &str) -> String {
    format!("Motivo: {reason}")
}

/// Titolo delle segnalazioni del dettaglio.
pub const PROBLEMS_TITLE: &str = "Da controllare";

/// Una segnalazione del dettaglio (§13.1) in italiano, senza valori.
pub fn problem_label(code: &str) -> String {
    match code.split_once(':') {
        Some(("secret_missing", name)) => {
            format!("La credenziale «{name}» non c'è più nel portafoglio o non si può decifrare.")
        }
        Some(("host_without_network", name)) => {
            format!("La credenziale «{name}» cita un host che non è fra i permessi di rete.")
        }
        Some(("db_secret_missing", name)) => format!(
            "Il database «{name}»: la stringa di connessione non c'è più nel portafoglio o non si può decifrare."
        ),
        Some(("db_secret_invalid", name)) => format!(
            "Il database «{name}»: la stringa di connessione non è valida o il segreto non è di tipo Database."
        ),
        Some(("db_host_not_granted", name)) => format!(
            "Il database «{name}»: un host della stringa di connessione non è fra gli host del permesso."
        ),
        _ => match code {
            "sandbox_unavailable" => {
                "Lo script non è stato verificato: l'isolamento non è disponibile.".to_string()
            }
            "not_checked" => {
                "Lo script non è stato verificato: troppi script in esecuzione al salvataggio."
                    .to_string()
            }
            other => other.to_string(),
        },
    }
}

/// La segnalazione riguarda un permesso di database (`db_…`).
pub fn is_database_problem(code: &str) -> bool {
    code.starts_with("db_")
}

/// Una riga d'errore dei permessi (`network.1.host`) in italiano: «Rete,
/// riga 2 (host): …».
pub fn grant_issue_label(path: &str, message: &str) -> String {
    let mut parts = path.split('.');
    let section = match parts.next() {
        Some("network") => NETWORK_TITLE,
        Some("credentials") => CREDENTIALS_TITLE,
        Some("exec") => PROGRAMS_TITLE,
        Some("databases") => DATABASES_TITLE,
        _ => return message.to_string(),
    };
    let row = parts
        .next()
        .and_then(|index| index.parse::<usize>().ok())
        .map(|index| format!(", riga {}", index + 1))
        .unwrap_or_default();
    let field = parts.collect::<Vec<_>>().join(".");
    let field = if field.is_empty() {
        String::new()
    } else {
        format!(" ({field})")
    };
    format!("{section}{row}{field}: {message}")
}

pub const ROWS_TITLE: &str = "Alcuni permessi non sono validi";

// ------------------------------------------------------------- passo ----

/// Etichetta del tipo di passo.
pub const STEP_LABEL: &str = "Script";
pub const FIELD_STEP_SCRIPT: &str = "Script";
pub const FIELD_STEP_SCRIPT_HINT: &str = "Il codice e i permessi si leggono al momento del passo.";
pub const CHOOSE_SCRIPT: &str = "Scegli uno script";
pub const FIELD_STEP_TIMEOUT: &str = "Tempo massimo (secondi)";
pub const FIELD_STEP_TIMEOUT_HINT: &str =
    "Da 1 a 30; vuoto: 5. Comprende l'avvio dello script e le richieste di rete.";
pub const FIELD_STEP_OUTPUTS: &str = "Variabili che lo script può assegnare";
pub const FIELD_STEP_OUTPUTS_HINT: &str =
    "Una per riga: minuscole, cifre e _, che comincia con una lettera (al più 16).";
pub const FIELD_STEP_DESTINATIONS: &str = "Destinazioni che lo script può scegliere";
pub const FIELD_STEP_DESTINATIONS_HINT: &str =
    "Lo script restituisce la chiave: la sequenza finisce lì e la chiamata va alla destinazione.";
pub const FIELD_DESTINATION_KEY: &str = "Chiave";
pub const ADD_DESTINATION: &str = "Aggiungi destinazione";
pub const FIELD_STEP_ON_ERROR: &str = "Gestisci gli errori";
pub const ON_ERROR_DROP_TITLE: &str = "Il ramo degli errori si perde al salvataggio";
/// La domanda della TUI prima di togliere il ramo.
pub const ON_ERROR_DROP_CONFIRM: &str = "Spegnere «Gestisci gli errori»?";

/// L'avviso quando «Gestisci gli errori» è spento ma il ramo ha passi:
/// salvando si perdono. `None` se il ramo è vuoto.
pub fn on_error_drop_warning(steps: usize) -> Option<String> {
    match steps {
        0 => None,
        1 => Some(
            "«In caso di errore» ha 1 passo: salvando con «Gestisci gli errori» spento si perde. Riaccendilo per tenerlo."
                .to_string(),
        ),
        n => Some(format!(
            "«In caso di errore» ha {n} passi: salvando con «Gestisci gli errori» spento si perdono. Riaccendilo per tenerli."
        )),
    }
}

pub const FIELD_STEP_ON_ERROR_HINT: &str = "Acceso: un errore dello script esegue i passi di «In caso di errore» (anche nessuno) e la sequenza prosegue. Spento: l'errore chiude la sequenza.";

/// Le righe di un campo «una per riga», senza vuote.
fn lines(text: &str) -> Vec<String> {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_string)
        .collect()
}

/// Le variabili restituite, una per riga.
pub fn format_outputs(outputs: &[String]) -> String {
    outputs.join("\n")
}

/// Il passo `script` dai campi dell'editor. `handle_errors` spento: nessun
/// gestore (`on_error` assente, mai `[]`); acceso: il gestore esistente o,
/// se non c'era, uno vuoto (l'errore si ignora e la sequenza prosegue).
pub fn script_step(
    script_id: &str,
    timeout: &str,
    outputs: &str,
    destinations: Vec<(String, Destination)>,
    handle_errors: bool,
    on_error: Option<Vec<Step>>,
) -> Result<Step, String> {
    let script_id = script_id.trim();
    if script_id.is_empty() {
        return Err("Scegli lo script da eseguire".to_string());
    }
    let timeout = timeout.trim();
    let timeout_s = if timeout.is_empty() {
        DEFAULT_SCRIPT_TIMEOUT_S
    } else {
        timeout
            .parse::<u32>()
            .map_err(|_| "Tempo massimo: scrivi un numero di secondi".to_string())?
    };
    let destinations = destinations
        .into_iter()
        .map(|(key, destination)| {
            let key = key.trim().to_string();
            if key.is_empty() {
                return Err("Ogni destinazione vuole una chiave".to_string());
            }
            Ok(ScriptDestination { key, destination })
        })
        .collect::<Result<Vec<_>, String>>()?;
    Ok(Step::Script(ScriptStep {
        script_id: script_id.to_string(),
        timeout_s,
        outputs: lines(outputs),
        destinations,
        on_error: handle_errors.then(|| on_error.unwrap_or_default()),
    }))
}

// ---------------------------------------------------------- registro ----

/// La voce `script` di un passo eseguito: «Script crm, revisione 3».
pub fn run_script_label(name: &str, revision: u32) -> String {
    format!("Script {name}, revisione {revision}")
}

/// Il linguaggio della voce `script` di un passo (testo dell'API).
pub fn run_language_label(code: &str) -> &'static str {
    match language_of(code) {
        Some(language) => language_name(language),
        None => LANGUAGE_JAVASCRIPT,
    }
}

pub const RUN_HTTP: &str = "Richieste";
pub const RUN_LOGS: &str = "Righe di log";
pub const RUN_LOGS_HIDDEN: &str =
    "Righe di log e messaggi nascosti a chi non ha «Dati personali: Lettura».";
pub const RUN_SCRIPT_ERROR: &str = "Errore dello script";
/// Le operazioni sui database di un passo (pezzo 6, §22).
pub const RUN_DB: &str = "Operazioni sui database";
pub const COL_DB_GRANT: &str = "Database";
pub const COL_DB_OPERATION: &str = "Operazione";
pub const COL_DB_RESULT: &str = "Esito";
pub const COL_DB_DURATION: &str = "Durata";
pub const COL_DB_TEXT: &str = "Testo";
pub const RUN_DB_HIDDEN: &str =
    "Testo SQL, filtri e messaggi del database nascosti a chi non ha «Dati personali: Lettura».";

/// L'esito di un'operazione `db` del registro, senza valori: righe,
/// righe toccate o conteggio, troncamento, byte ed errore.
pub fn db_result_label(row: &yggdrasil_wire::actuators::ScriptDbRow) -> String {
    let mut parts = Vec::new();
    if let Some(rows) = row.rows {
        parts.push(format!("{rows} righe"));
    }
    if let Some(affected) = row.affected {
        parts.push(format!("{affected} toccate"));
    }
    if let Some(count) = row.count {
        parts.push(format!("conteggio {count}"));
    }
    if row.truncated {
        parts.push("troncato".to_string());
    }
    if row.bytes > 0 {
        parts.push(format!("{} byte", row.bytes));
    }
    if let Some(code) = &row.error {
        parts.push(format!("errore {code}"));
    }
    if parts.is_empty() {
        "riuscita".to_string()
    } else {
        parts.join(", ")
    }
}

/// Il tipo dell'errore di uno script in italiano.
pub fn error_kind_label(kind: &str) -> String {
    match kind {
        "exception" => "Eccezione",
        "memory" => "Memoria esaurita",
        "interrupted" => "Tempo scaduto",
        "invalid_result" => "Valore restituito non valido",
        "sandbox" => "Isolamento non disponibile",
        "syntax" => "Errore di sintassi",
        other => return other.to_string(),
    }
    .to_string()
}

// -------------------------------------------------------------- errori ----

pub const NOT_FOUND: &str = "Script non trovato";
pub const INVALID_LANGUAGE: &str = "Linguaggio non valido: scegli JavaScript o Python.";
pub const INVALID_NAME: &str =
    "Nome non valido: lettere ASCII, cifre e _, da 1 a 64 caratteri, diverso da new";
pub const INVALID_DESCRIPTION: &str = crate::actuators::INVALID_DESCRIPTION;
pub const DUPLICATE_NAME: &str = "Esiste già uno script con questo nome.";
pub const LIMIT_REACHED: &str = "Al massimo 200 script per tenant.";
/// Lo script è usato da un passo: l'elenco arriva nelle voci `users`.
pub const IN_USE: &str = "Lo script è usato da altri elementi: toglilo prima da lì.";
/// Permessi di database non validi nel loro insieme (§13.4).
pub const INVALID_DATABASES: &str = "I permessi di database non sono validi: al più 4, con nomi diversi, un segreto di tipo Database e da 1 a 10 host presi dalla rete";
/// Permessi non validi nel loro insieme (troppi, modalità «read»).
pub const INVALID_GRANTS: &str = "I permessi non sono validi: al più 10 host e 10 credenziali; le credenziali si usano solo come intestazione, «basic» o parametro";
/// Credenziali o host citati cambiati senza `Vault: Scrittura` (§13.3).
pub const VAULT_WRITE_REQUIRED: &str = "Per cambiare le credenziali e i database, o gli host che citano, serve il permesso «Credenziali: Scrittura».";
/// Verifica senza isolamento (503 `sandbox_unavailable`).
pub const SANDBOX_UNAVAILABLE: &str =
    "La verifica non è possibile: gli script non possono girare su questo server.";
/// Verifica con il limitatore pieno.
pub const CHECK_BUSY: &str = "Troppi script in esecuzione: riprova la verifica fra poco.";
/// Lo script è cambiato fra la lettura e la scrittura.
pub const MODIFIED: &str = "Lo script è cambiato nel frattempo: ricarica la pagina e riprova.";

/// Messaggi dell'elenco chiuso di questa pagina (la descrizione è quella
/// degli attuatori, già nell'elenco).
pub const MESSAGES: &[&str] = &[
    NOT_FOUND,
    INVALID_LANGUAGE,
    INVALID_NAME,
    DUPLICATE_NAME,
    LIMIT_REACHED,
    IN_USE,
    INVALID_GRANTS,
    INVALID_PROGRAMS,
    INVALID_DATABASES,
    VAULT_WRITE_REQUIRED,
    SANDBOX_UNAVAILABLE,
    CHECK_BUSY,
    MODIFIED,
];

#[cfg(test)]
mod tests {
    use super::*;
    use yggdrasil_wire::destination::DestinationKind;

    #[test]
    fn on_error_drop_warned_only_with_steps() {
        assert_eq!(on_error_drop_warning(0), None);
        assert!(on_error_drop_warning(1).unwrap().contains("1 passo:"));
        assert!(on_error_drop_warning(3).unwrap().contains("3 passi:"));
    }

    #[test]
    fn script_step_never_sends_an_empty_handler_for_none() {
        let step = script_step(" 6761 ", "", "a\n\n b ", Vec::new(), false, None).unwrap();
        let Step::Script(script) = &step else {
            panic!("{step:?}")
        };
        assert_eq!(script.script_id, "6761");
        assert_eq!(script.timeout_s, DEFAULT_SCRIPT_TIMEOUT_S);
        assert_eq!(script.outputs, ["a", "b"]);
        assert_eq!(script.on_error, None);
        let json = serde_json::to_value(&step).unwrap();
        assert!(json.get("on_error").is_none(), "{json}");
        // Spento anche con un gestore esistente: lo toglie.
        let step = script_step("x", "3", "", Vec::new(), false, Some(vec![Step::Hangup])).unwrap();
        assert!(
            serde_json::to_value(&step)
                .unwrap()
                .get("on_error")
                .is_none()
        );
        // Acceso: il gestore esistente, o uno vuoto.
        let step = script_step("x", "3", "", Vec::new(), true, Some(vec![Step::Hangup])).unwrap();
        let Step::Script(script) = step else { panic!() };
        assert_eq!(script.on_error, Some(vec![Step::Hangup]));
        let step = script_step("x", "3", "", Vec::new(), true, None).unwrap();
        assert_eq!(
            serde_json::to_value(&step).unwrap()["on_error"],
            serde_json::json!([])
        );
    }

    #[test]
    fn script_step_rejects_missing_fields() {
        assert!(script_step(" ", "", "", Vec::new(), false, None).is_err());
        assert!(script_step("x", "tre", "", Vec::new(), false, None).is_err());
        let hangup = Destination::new(DestinationKind::Hangup, "");
        assert!(script_step("x", "", "", vec![(" ".into(), hangup.clone())], false, None).is_err());
        let step = script_step("x", "", "", vec![("fine".into(), hangup)], false, None).unwrap();
        let Step::Script(script) = step else { panic!() };
        assert_eq!(script.destinations[0].key, "fine");
    }

    #[test]
    fn languages_have_names_templates_and_codes() {
        for language in [Language::Javascript, Language::Python] {
            assert_eq!(language_of(language_code(language)), Some(language));
            assert!(!template(language).is_empty());
            assert!(!code_hint(language).is_empty());
        }
        assert_eq!(language_of("bash"), None);
        assert_eq!(language_name(Language::Python), "Python");
        assert_eq!(language_options().len(), 2);
        assert_eq!(language_options()[0].0, "javascript");
        assert_eq!(run_language_label("python"), "Python");
        assert_eq!(run_language_label("ignoto"), "JavaScript");
        assert!(template(Language::Javascript).contains("function main(vars)"));
        assert!(template(Language::Python).contains("def main(vars):"));
        assert!(!template(Language::Python).contains("urllib"));
        let limits = python_limits().join("\n");
        assert!(limits.contains("RustPython 0.6.0"));
        assert!(limits.contains("Niente estensioni C"));
        assert!(limits.contains("log.info"));
        assert!(limits.contains("UTC"));
        for module in PYTHON_MODULES {
            assert!(limits.contains(module), "{module}");
        }
    }

    #[test]
    fn labels_read_in_italian() {
        assert_eq!(
            grant_issue_label("network.1.host", "host vuoto"),
            "Rete, riga 2 (host): host vuoto"
        );
        assert_eq!(
            grant_issue_label("credentials.0.hosts.1", "host ripetuto"),
            "Credenziali, riga 1 (hosts.1): host ripetuto"
        );
        assert_eq!(grant_issue_label("altro", "x"), "x");
        assert_eq!(
            problem_label("secret_missing:crm"),
            "La credenziale «crm» non c'è più nel portafoglio o non si può decifrare."
        );
        assert_eq!(problem_label("ignoto"), "ignoto");
        assert_eq!(
            user_link("acme", "actuator 600 cancello"),
            (
                "Attuatore 600 cancello".to_string(),
                Some("/acme/admin/actuators/600".to_string())
            )
        );
        assert_eq!(
            user_link("acme", "dynamic_route moroso").1.as_deref(),
            Some("/acme/admin/dynamic-routes/moroso")
        );
        assert_eq!(run_script_label("crm", 3), "Script crm, revisione 3");
        assert_eq!(
            grant_issue_label("databases.0.hosts", "host non coperto"),
            "Database, riga 1 (hosts): host non coperto"
        );
        assert!(is_database_problem("db_secret_invalid:crm"));
        assert!(!is_database_problem("secret_missing:crm"));
        assert_eq!(engine_name("mssql"), "SQL Server");
        assert_eq!(engine_name("altro"), "altro");
        assert_eq!(databases_badge(3), "Database 3");
        assert_eq!(code_bytes_label(12), "12 byte su 65536");
    }
}
