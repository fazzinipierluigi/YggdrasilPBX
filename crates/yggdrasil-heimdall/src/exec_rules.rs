//! Regole delle richieste `exec` (Fase 5, pezzo 4b, spec §16.1, piano P4-P8):
//! cartelle ammesse, cartelle vietate ai `read_paths`, cartelle del
//! caricatore e forma canonica della richiesta, di cui si calcola
//! `request_sha256`. Pure, senza database né file system.

use regex::{Regex, RegexBuilder};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use yggdrasil_wire::scripts::{ArgRule, ExecGrant};

/// Richieste `exec` al più per script.
pub const MAX_EXEC_REQUESTS: usize = 4;
/// Regole sugli argomenti al più per richiesta.
pub const MAX_ARG_RULES: usize = 16;
/// `literal` al più di tanti caratteri.
pub const MAX_LITERAL_CHARS: usize = 256;
/// `pattern` al più di tanti caratteri.
pub const MAX_PATTERN_CHARS: usize = 128;
/// Tetto del programma compilato di un `pattern` (P7).
pub const PATTERN_SIZE_LIMIT: usize = 64 * 1024;
/// Argomento effettivo al più di tanti byte.
pub const MAX_ARG_BYTES: usize = 1024;
/// `read_paths` al più per richiesta.
pub const MAX_READ_PATHS: usize = 8;
/// Percorso al più di tanti byte.
pub const MAX_PATH_BYTES: usize = 4096;
/// `reason` da 1 a tanti caratteri.
pub const MAX_REASON_CHARS: usize = 500;

/// Cartelle dei programmi: il percorso dev'essere un discendente stretto di
/// una di esse, confrontando per componenti (`/usr/binx` non è sotto
/// `/usr/bin`).
pub const PROGRAM_DIRS: &[&str] = &[
    "/usr/bin",
    "/usr/sbin",
    "/usr/local/bin",
    "/usr/local/sbin",
    "/bin",
    "/sbin",
    "/opt",
];

/// Cartelle vietate ai `read_paths`, né dentro né antenati (P6). Le prime
/// cinque sono tutte le cartelle con dati o segreti del servizio create da
/// `packaging/install.sh`:
/// - `/var/lib/yggdrasil` (righe 641-662): `vault/master.key`, `backups`,
///   `exports`, `firmware`, `versions/`, dati e spool di Asterisk (`asterisk`,
///   `asterisk-var`: registrazioni, segreteria);
/// - `/etc/yggdrasil` (riga 681): `config.toml`, `yggdrasil.env`, il
///   lanciatore OpenRC e la configurazione di Asterisk (`asterisk`, riga 688);
/// - `/var/log/yggdrasil` (riga 689): log del servizio, di sicurezza e di
///   Asterisk;
/// - `/run` (con `/run/yggdrasil`, `RuntimeDirectory` della unit:
///   `tui.sock`);
/// - `/srv/yggdrasil-import` (riga 693): file di importazione di ogni tenant
///   (contatti CSV, audio).
pub const FORBIDDEN_READ_DIRS: &[&str] = &[
    "/var/lib/yggdrasil",
    "/etc/yggdrasil",
    "/var/log/yggdrasil",
    "/run",
    "/srv/yggdrasil-import",
    "/proc",
    "/sys",
    "/dev",
    "/home",
    "/root",
    "/tmp",
    "/var/tmp",
];

/// Cartelle del caricatore (`PT_INTERP`): `ld-linux` e `ld-musl` stanno
/// sempre sotto una di queste, mai fra i programmi (P3).
pub const LOADER_DIRS: &[&str] = &["/lib", "/lib64", "/usr/lib", "/usr/lib64"];

/// La parte della richiesta che l'approvazione vincola: `reason` e `name`
/// non entrano. La serializzazione di serde senza spazi, con i campi in
/// quest'ordine, è il testo di cui `request_sha256` è l'impronta (P8).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CanonicalRequest {
    pub path: String,
    pub args: Vec<ArgRule>,
    pub read_paths: Vec<String>,
}

/// Una riga di errore di una richiesta: `path` è quello del campo
/// (`exec.0.args.1`), `message` un testo nostro.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuleIssue {
    pub path: String,
    pub message: &'static str,
}

fn issue(path: String, message: &'static str) -> RuleIssue {
    RuleIssue { path, message }
}

/// Percorso assoluto normalizzato: niente `.`, `..`, `//`, `/` finale né NUL,
/// al più 4096 byte. `/` solo è normale.
pub fn normal_abs_path(p: &str) -> bool {
    if p.len() > MAX_PATH_BYTES || !p.starts_with('/') || p.contains('\0') {
        return false;
    }
    if p == "/" {
        return true;
    }
    p[1..]
        .split('/')
        .all(|part| !part.is_empty() && part != "." && part != "..")
}

/// `p` è un discendente stretto di `dir`, confrontando per componenti
/// (`/usr/binx/p` non è sotto `/usr/bin`).
pub fn under(dir: &str, p: &str) -> bool {
    let prefix = if dir == "/" {
        "/".to_string()
    } else {
        format!("{dir}/")
    };
    p.len() > prefix.len() && p.starts_with(&prefix)
}

/// Un `read_path` ammesso: né dentro né antenato (né uguale) di una cartella
/// vietata (P6).
pub fn read_path_allowed(p: &str) -> bool {
    FORBIDDEN_READ_DIRS
        .iter()
        .all(|dir| p != *dir && !under(dir, p) && !under(p, dir))
}

fn program_path_allowed(p: &str) -> bool {
    PROGRAM_DIRS.iter().any(|dir| under(dir, p))
}

fn valid_identifier(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 64
        && value.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn build_pattern(pattern: &str) -> Result<Regex, regex::Error> {
    // Il testo da solo dev'essere un'espressione completa: senza questo,
    // parentesi sbilanciate (`x)|(y`, `x)(?m)(y`) uscirebbero dal gruppo
    // di ancoraggio.
    RegexBuilder::new(pattern)
        .size_limit(PATTERN_SIZE_LIMIT)
        .build()?;
    RegexBuilder::new(&format!("^(?:{pattern})$"))
        .size_limit(PATTERN_SIZE_LIMIT)
        .build()
}

fn arg_rule_issue(rule: &ArgRule) -> Option<&'static str> {
    match rule {
        ArgRule::Literal(text) => {
            if text.chars().count() > MAX_LITERAL_CHARS {
                Some("letterale troppo lungo: al più 256 caratteri")
            } else if text.contains('\0') {
                Some("il letterale non può contenere NUL")
            } else {
                None
            }
        }
        ArgRule::Pattern(text) => {
            if text.chars().count() > MAX_PATTERN_CHARS {
                Some("espressione troppo lunga: al più 128 caratteri")
            } else if build_pattern(text).is_err() {
                Some("espressione non valida o troppo grande")
            } else {
                None
            }
        }
    }
}

/// Valida la forma delle richieste di uno script; le righe portano il
/// percorso del campo. Lista vuota: tutto in regola.
pub fn validate_requests(exec: &[ExecGrant]) -> Vec<RuleIssue> {
    let mut rows = Vec::new();
    if exec.len() > MAX_EXEC_REQUESTS {
        rows.push(issue("exec".to_string(), "al più 4 richieste per script"));
    }
    let mut names = HashSet::new();
    for (index, grant) in exec.iter().enumerate() {
        let base = format!("exec.{index}");
        if !valid_identifier(&grant.name) {
            rows.push(issue(
                format!("{base}.name"),
                "nome non valido: da 1 a 64 caratteri fra lettere ASCII, cifre e «_»",
            ));
        } else if !names.insert(grant.name.as_str()) {
            rows.push(issue(format!("{base}.name"), "nome ripetuto"));
        }
        let reason = grant.reason.chars().count();
        if reason == 0 || reason > MAX_REASON_CHARS {
            rows.push(issue(
                format!("{base}.reason"),
                "il motivo è lungo da 1 a 500 caratteri",
            ));
        } else if grant.reason.chars().any(char::is_control) {
            rows.push(issue(
                format!("{base}.reason"),
                "il motivo non può contenere a capo, tabulazioni o altri caratteri di controllo",
            ));
        }
        if !normal_abs_path(&grant.path) {
            rows.push(issue(
                format!("{base}.path"),
                "percorso non valido: assoluto, normalizzato, al più 4096 byte",
            ));
        } else if !program_path_allowed(&grant.path) {
            rows.push(issue(
                format!("{base}.path"),
                "il programma deve stare sotto una cartella ammessa",
            ));
        }
        if grant.args.len() > MAX_ARG_RULES {
            rows.push(issue(
                format!("{base}.args"),
                "al più 16 regole sugli argomenti",
            ));
        }
        for (position, rule) in grant.args.iter().enumerate() {
            if let Some(message) = arg_rule_issue(rule) {
                rows.push(issue(format!("{base}.args.{position}"), message));
            }
        }
        if grant.read_paths.len() > MAX_READ_PATHS {
            rows.push(issue(
                format!("{base}.read_paths"),
                "al più 8 percorsi di lettura",
            ));
        }
        for (position, path) in grant.read_paths.iter().enumerate() {
            let at = format!("{base}.read_paths.{position}");
            if !normal_abs_path(path) {
                rows.push(issue(
                    at,
                    "percorso non valido: assoluto, normalizzato, al più 4096 byte",
                ));
            } else if !read_path_allowed(path) {
                rows.push(issue(at, "percorso di lettura non ammesso"));
            }
        }
    }
    rows
}

enum CompiledRule {
    Literal(String),
    Pattern(Regex),
}

/// Le regole sugli argomenti compilate (P7).
pub struct CompiledArgs {
    rules: Vec<CompiledRule>,
}

/// Perché le regole non si compilano.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompileError {
    /// Più di 16 regole.
    TooMany,
    /// La regola con questo indice non è valida o è fuori limite.
    Rule(usize),
}

/// Compila le regole.
pub fn compile_rules(args: &[ArgRule]) -> Result<CompiledArgs, CompileError> {
    if args.len() > MAX_ARG_RULES {
        return Err(CompileError::TooMany);
    }
    let mut rules = Vec::with_capacity(args.len());
    for (index, rule) in args.iter().enumerate() {
        if arg_rule_issue(rule).is_some() {
            return Err(CompileError::Rule(index));
        }
        rules.push(match rule {
            ArgRule::Literal(text) => CompiledRule::Literal(text.clone()),
            ArgRule::Pattern(text) => {
                CompiledRule::Pattern(build_pattern(text).map_err(|_| CompileError::Rule(index))?)
            }
        });
    }
    Ok(CompiledArgs { rules })
}

impl CompiledArgs {
    /// Arità esatta; ogni argomento ≤ 1024 byte e senza NUL; `literal` a
    /// byte esatti, `pattern` sull'intero argomento.
    pub fn matches(&self, args: &[String]) -> bool {
        args.len() == self.rules.len()
            && args.iter().zip(&self.rules).all(|(arg, rule)| {
                arg.len() <= MAX_ARG_BYTES
                    && !arg.contains('\0')
                    && match rule {
                        CompiledRule::Literal(text) => text == arg,
                        CompiledRule::Pattern(regex) => regex.is_match(arg),
                    }
            })
    }
}

/// SHA-256 esadecimale della forma canonica della richiesta (P8).
pub fn request_sha256(req: &ExecGrant) -> String {
    let canonical = CanonicalRequest {
        path: req.path.clone(),
        args: req.args.clone(),
        read_paths: req.read_paths.clone(),
    };
    // La serializzazione di stringhe e liste non può fallire; in ogni caso
    // il testo non è mai vuoto, così non si calcola l'impronta di niente.
    let text = serde_json::to_string(&canonical).unwrap_or_else(|_| format!("{canonical:?}"));
    Sha256::digest(text.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grant() -> ExecGrant {
        ExecGrant {
            name: "apri".to_string(),
            path: "/usr/local/bin/apri-varco".to_string(),
            args: vec![
                ArgRule::Literal("--varco".to_string()),
                ArgRule::Pattern("[0-9]{1,3}".to_string()),
            ],
            read_paths: vec!["/etc/apri-varco.conf".to_string()],
            reason: "Apre il varco del cancello.".to_string(),
        }
    }

    fn rows(grant: ExecGrant) -> Vec<RuleIssue> {
        validate_requests(&[grant])
    }

    fn paths(rows: &[RuleIssue]) -> Vec<&str> {
        rows.iter().map(|row| row.path.as_str()).collect()
    }

    fn pattern(text: &str) -> CompiledArgs {
        compile_rules(&[ArgRule::Pattern(text.to_string())]).unwrap()
    }

    fn one(arg: &str) -> Vec<String> {
        vec![arg.to_string()]
    }

    #[test]
    fn valid_request_accepted() {
        assert!(rows(grant()).is_empty());
    }

    #[test]
    fn path_rules() {
        let long = format!("/usr/bin/{}", "a".repeat(4097 - 9));
        assert_eq!(long.len(), 4097);
        for bad in [
            "usr/bin/p",
            "/usr/bin/./p",
            "/usr/bin/../bin/p",
            "/usr//bin/p",
            "/usr/bin/p/",
            "/usr/bin/p\0",
            long.as_str(),
        ] {
            let mut request = grant();
            request.path = bad.to_string();
            assert_eq!(paths(&rows(request)), ["exec.0.path"], "{bad:?}");
        }
    }

    #[test]
    fn program_dir_is_component_prefix() {
        for bad in ["/usr/binx/p", "/opt", "/usr/bin", "/tmp/p", "/etc/p"] {
            let mut request = grant();
            request.path = bad.to_string();
            assert_eq!(paths(&rows(request)), ["exec.0.path"], "{bad}");
        }
        for good in ["/opt/x/p", "/usr/local/sbin/p", "/bin/p"] {
            let mut request = grant();
            request.path = good.to_string();
            assert!(rows(request).is_empty(), "{good}");
        }
    }

    #[test]
    fn read_path_ancestor_of_forbidden_rejected() {
        for bad in [
            "/",
            "/etc",
            "/var",
            "/var/lib",
            "/etc/yggdrasil/x",
            "/home/a",
            "/tmp",
            "/srv",
            "/srv/yggdrasil-import",
            "/srv/yggdrasil-import/acme/contatti.csv",
            "/var/lib/yggdrasil/backups",
            "/etc/yggdrasil/asterisk",
            "/var/log/yggdrasil/asterisk.log",
            "/run/yggdrasil/tui.sock",
        ] {
            assert!(!read_path_allowed(bad), "{bad}");
            let mut request = grant();
            request.read_paths = vec![bad.to_string()];
            assert_eq!(paths(&rows(request)), ["exec.0.read_paths.0"], "{bad}");
        }
        for good in [
            "/etc/apri-varco.conf",
            "/opt/app/conf",
            "/srv/altro",
            "/srv/yggdrasil-importx",
        ] {
            assert!(read_path_allowed(good), "{good}");
        }
    }

    #[test]
    fn arg_rule_limits() {
        let mut request = grant();
        request.args = vec![ArgRule::Literal("x".to_string()); 17];
        assert_eq!(paths(&rows(request)), ["exec.0.args"]);

        let mut request = grant();
        request.args = vec![ArgRule::Literal("x".repeat(257))];
        assert_eq!(paths(&rows(request)), ["exec.0.args.0"]);

        let mut request = grant();
        request.args = vec![ArgRule::Pattern("a".repeat(129))];
        assert_eq!(paths(&rows(request)), ["exec.0.args.0"]);

        let mut request = grant();
        request.args = vec![
            ArgRule::Literal("ok".to_string()),
            ArgRule::Pattern("(".to_string()),
        ];
        assert_eq!(paths(&rows(request)), ["exec.0.args.1"]);
        assert_eq!(
            compile_rules(&[
                ArgRule::Literal("ok".to_string()),
                ArgRule::Pattern("(".to_string())
            ])
            .err(),
            Some(CompileError::Rule(1))
        );

        let mut request = grant();
        request.args = vec![ArgRule::Pattern("(\\pL{20}){10}".to_string())];
        assert_eq!(paths(&rows(request)), ["exec.0.args.0"]);
        assert_eq!(
            compile_rules(&[ArgRule::Pattern("(\\pL{20}){10}".to_string())]).err(),
            Some(CompileError::Rule(0))
        );
    }

    #[test]
    fn reason_rejects_control_characters() {
        for bad in [
            "due\nrighe",
            "tab\tqui",
            "cr\rqui",
            "nul\u{0}",
            "esc\u{1b}x",
        ] {
            let mut other = grant();
            other.reason = bad.to_string();
            assert_eq!(
                paths(&validate_requests(&[other])),
                ["exec.0.reason"],
                "{bad:?}"
            );
        }
        let mut fine = grant();
        fine.reason = "Apre il varco, è utile.".to_string();
        assert!(validate_requests(&[fine]).is_empty());
    }

    #[test]
    fn names_unique_and_reason_length() {
        let mut other = grant();
        other.reason = String::new();
        let found = validate_requests(&[grant(), other.clone()]);
        assert_eq!(paths(&found), ["exec.1.name", "exec.1.reason"]);
        other.name = "altra".to_string();
        other.reason = "r".repeat(501);
        assert_eq!(
            paths(&validate_requests(&[grant(), other])),
            ["exec.1.reason"]
        );
        let many: Vec<ExecGrant> = (0..5)
            .map(|index| ExecGrant {
                name: format!("n{index}"),
                ..grant()
            })
            .collect();
        assert_eq!(paths(&validate_requests(&many)), ["exec"]);
    }

    #[test]
    fn pattern_alternation_is_fully_anchored() {
        let rules = pattern("a|b");
        assert!(rules.matches(&one("a")));
        assert!(rules.matches(&one("b")));
        assert!(!rules.matches(&one("xb")));
        assert!(!rules.matches(&one("ax")));
    }

    #[test]
    fn pattern_newline_not_accepted() {
        let rules = pattern("[0-9]+");
        assert!(rules.matches(&one("1")));
        assert!(!rules.matches(&one("1\n")));
    }

    #[test]
    fn inline_flags_cannot_unanchor() {
        let rules = pattern("(?m)[0-9]+");
        assert!(rules.matches(&one("12")));
        assert!(!rules.matches(&one("1\n2")));
        assert!(!rules.matches(&one("1\n")));
    }

    #[test]
    fn unbalanced_parentheses_rejected() {
        for bad in ["x)|(y", "x)(?m)(y", "a)|(.*"] {
            let mut request = grant();
            request.args = vec![ArgRule::Pattern(bad.to_string())];
            assert_eq!(paths(&rows(request)), ["exec.0.args.0"], "{bad}");
            assert_eq!(
                compile_rules(&[ArgRule::Pattern(bad.to_string())]).err(),
                Some(CompileError::Rule(0)),
                "{bad}"
            );
        }
        let valid = pattern("(a|b)[0-9]+");
        assert!(valid.matches(&one("a12")));
        assert!(!valid.matches(&one("xa12")));
        assert!(!valid.matches(&one("a12\n")));
    }

    #[test]
    fn too_many_rules_is_its_own_error() {
        let rules = vec![ArgRule::Literal("x".to_string()); 17];
        assert_eq!(compile_rules(&rules).err(), Some(CompileError::TooMany));
    }

    #[test]
    fn literal_is_exact() {
        let rules = compile_rules(&[ArgRule::Literal("--varco".to_string())]).unwrap();
        assert!(rules.matches(&one("--varco")));
        assert!(!rules.matches(&one("--varco ")));
        assert!(!rules.matches(&one("--VARCO")));
    }

    #[test]
    fn arity_exact() {
        let rules = compile_rules(&[
            ArgRule::Literal("a".to_string()),
            ArgRule::Pattern("b".to_string()),
        ])
        .unwrap();
        assert!(rules.matches(&["a".to_string(), "b".to_string()]));
        assert!(!rules.matches(&one("a")));
        assert!(!rules.matches(&["a".to_string(), "b".to_string(), "c".to_string()]));
        assert!(compile_rules(&[]).unwrap().matches(&[]));
        assert!(!compile_rules(&[]).unwrap().matches(&one("a")));
    }

    #[test]
    fn arg_over_1024_bytes_or_nul_rejected() {
        let rules = pattern("a+");
        assert!(rules.matches(&one(&"a".repeat(1024))));
        assert!(!rules.matches(&one(&"a".repeat(1025))));
        let any = pattern(".*");
        assert!(!any.matches(&one("a\0b")));
    }

    #[test]
    fn request_sha256_is_pinned() {
        let text = r#"{"path":"/usr/local/bin/apri-varco","args":[{"literal":"--varco"},{"pattern":"[0-9]{1,3}"}],"read_paths":["/etc/apri-varco.conf"]}"#;
        let expected: String = Sha256::digest(text.as_bytes())
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        assert_eq!(request_sha256(&grant()), expected);

        let mut other = grant();
        other.reason = "Un altro motivo.".to_string();
        other.name = "altro".to_string();
        assert_eq!(request_sha256(&other), expected);

        let mut two = grant();
        two.read_paths = vec!["/opt/a".to_string(), "/opt/b".to_string()];
        let mut swapped = two.clone();
        swapped.read_paths.reverse();
        assert_ne!(request_sha256(&two), request_sha256(&swapped));
    }
}
