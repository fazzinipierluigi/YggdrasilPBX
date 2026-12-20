//! Audit delle scritture sui database degli script (§21 della spec dei
//! database): una voce **prima** di ogni scrittura, con il soggetto
//! `<nome script> db <permesso> <motore> <host>:<porta>/<database>
//! <operazione> <verbo> sha <12 esadecimali> da <origine>`. Mai il testo
//! SQL, i filtri, i parametri, l'utente né la password: il verbo e
//! l'impronta bastano a ritrovare l'enunciato nel registro della corsa.

use futures::future::BoxFuture;
use mongodb::Database;
use sha2::{Digest, Sha256};

/// Azione dell'audit di una scrittura.
pub const DB_WRITE_ACTION: &str = "script.db_write";

/// Caratteri del verbo, al più.
const MAX_VERB_CHARS: usize = 16;

/// Dove va la voce d'audit di una scrittura: l'audit del tenant in
/// produzione, un registro di prova nei test. `Err` = voce non scritta: la
/// scrittura non parte (`DbError("audit")`).
pub trait DbAuditSink: Send + Sync {
    fn record<'a>(
        &'a self,
        tenant: &'a str,
        user: &'a str,
        subject: &'a str,
    ) -> BoxFuture<'a, Result<(), ()>>;
}

/// L'audit del tenant (`services::audit::record`, collezione dell'audit
/// del database del tenant).
pub struct TenantDbAudit {
    pub db: Database,
}

impl DbAuditSink for TenantDbAudit {
    fn record<'a>(
        &'a self,
        tenant: &'a str,
        user: &'a str,
        subject: &'a str,
    ) -> BoxFuture<'a, Result<(), ()>> {
        Box::pin(async move {
            crate::services::audit::record(&self.db, user, DB_WRITE_ACTION, subject)
                .await
                .map_err(|_| {
                    tracing::warn!(
                        tenant,
                        "script: voce d'audit della scrittura sul database non scritta"
                    );
                })
        })
    }
}

/// Il testo dopo spazi e commenti iniziali (`-- …` fino a fine riga,
/// `/* … */`) e parentesi aperte.
fn skip_leading(mut sql: &str) -> &str {
    loop {
        let trimmed = sql.trim_start_matches(|c: char| c.is_whitespace() || c == '(');
        if let Some(rest) = trimmed.strip_prefix("--") {
            sql = rest.split_once('\n').map_or("", |(_, after)| after);
        } else if let Some(rest) = trimmed.strip_prefix("/*") {
            sql = rest.split_once("*/").map_or("", |(_, after)| after);
        } else {
            return trimmed;
        }
    }
}

/// Prima parola dell'SQL in maiuscolo: solo lettere ASCII, al più 16
/// (`INSERT`, `UPDATE`, `CALL`, …); `?` se non comincia con una lettera.
pub fn verb(sql: &str) -> String {
    let word: String = skip_leading(sql)
        .chars()
        .take_while(char::is_ascii_alphabetic)
        .take(MAX_VERB_CHARS)
        .collect::<String>()
        .to_ascii_uppercase();
    if word.is_empty() {
        "?".to_string()
    } else {
        word
    }
}

/// I verbi degli enunciati di `batch`, uniti da `+`.
pub fn batch_verb<'a>(sqls: impl IntoIterator<Item = &'a str>) -> String {
    sqls.into_iter().map(verb).collect::<Vec<_>>().join("+")
}

/// Impronta del testo: i primi 12 caratteri esadecimali del suo SHA-256.
pub fn fingerprint(text: &str) -> String {
    let digest = Sha256::digest(text.as_bytes());
    digest
        .iter()
        .take(6)
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// Impronta di `batch`: gli enunciati uniti da un a capo.
pub fn batch_fingerprint<'a>(sqls: impl IntoIterator<Item = &'a str>) -> String {
    fingerprint(&sqls.into_iter().collect::<Vec<_>>().join("\n"))
}

/// Dove scrive l'operazione: motore, host, porta e database della stringa
/// (visibili a chi legge l'audit, Ruling 8: non sono credenziali).
#[derive(Debug, Clone, Copy)]
pub struct AuditTarget<'a> {
    pub engine: &'a str,
    pub host: &'a str,
    pub port: u16,
    pub database: &'a str,
}

/// La scrittura: operazione, verbo e impronta.
#[derive(Debug, Clone, Copy)]
pub struct AuditWrite<'a> {
    pub op: &'a str,
    pub verb: &'a str,
    pub sha: &'a str,
}

/// Il soggetto della voce (§21.2). Un IPv6 va fra parentesi quadre.
pub fn subject(
    script_name: &str,
    grant: &str,
    target: AuditTarget<'_>,
    write: AuditWrite<'_>,
    origin: &str,
) -> String {
    let host = if target.host.contains(':') {
        format!("[{}]", target.host)
    } else {
        target.host.to_string()
    };
    format!(
        "{script_name} db {grant} {engine} {host}:{port}/{database} {op} {verb} sha {sha} da {origin}",
        engine = target.engine,
        port = target.port,
        database = target.database,
        op = write.op,
        verb = write.verb,
        sha = write.sha,
    )
}

/// L'utente della voce: `script:<id dello script>`.
pub fn user(script_id: &str) -> String {
    format!("script:{script_id}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn audit_verb_and_fingerprint() {
        assert_eq!(verb("insert into t values (1)"), "INSERT");
        assert_eq!(verb("  \n\tUpdate t set a = 1"), "UPDATE");
        assert_eq!(verb("-- commento\n/* altro */ delete from t"), "DELETE");
        assert_eq!(verb("(select 1)"), "SELECT");
        assert_eq!(verb("call proc()"), "CALL");
        assert_eq!(
            verb("with x as (select 1) insert into t select * from x"),
            "WITH"
        );
        // Solo lettere, al più 16.
        assert_eq!(verb("abcdefghijklmnopqrstuvwxyz"), "ABCDEFGHIJKLMNOP");
        assert_eq!(verb("insert2 into"), "INSERT");
        assert_eq!(verb("èxyz"), "?");
        assert_eq!(verb(""), "?");
        assert_eq!(verb("/* senza fine"), "?");
        assert_eq!(
            batch_verb([
                "insert into a values (1)",
                "update b set c = 2",
                "delete from d"
            ]),
            "INSERT+UPDATE+DELETE"
        );
        let sha = fingerprint("INSERT INTO t VALUES ($1)");
        assert_eq!(sha.len(), 12);
        assert!(
            sha.bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        );
        assert_eq!(sha, fingerprint("INSERT INTO t VALUES ($1)"));
        assert_ne!(sha, fingerprint("INSERT INTO t VALUES ($2)"));
        // SHA-256 di "abc": ba7816bf8f01cfea…
        assert_eq!(fingerprint("abc"), "ba7816bf8f01");
        assert_eq!(batch_fingerprint(["a", "b"]), fingerprint("a\nb"));
    }

    #[test]
    fn audit_subject_shape() {
        let text = subject(
            "chiamate in ingresso",
            "crm",
            AuditTarget {
                engine: "postgres",
                host: "db.example.com",
                port: 5432,
                database: "crm",
            },
            AuditWrite {
                op: "execute",
                verb: "INSERT",
                sha: "0123456789ab",
            },
            "actuator benvenuto run 6760a1b2c3d4e5f607182930",
        );
        assert_eq!(
            text,
            "chiamate in ingresso db crm postgres db.example.com:5432/crm execute INSERT \
             sha 0123456789ab da actuator benvenuto run 6760a1b2c3d4e5f607182930"
        );
        let v6 = subject(
            "s",
            "g",
            AuditTarget {
                engine: "postgres",
                host: "fd00::5",
                port: 5432,
                database: "",
            },
            AuditWrite {
                op: "batch",
                verb: "INSERT+UPDATE",
                sha: "ffffffffffff",
            },
            "dynamic_route r run 1",
        );
        assert_eq!(
            v6,
            "s db g postgres [fd00::5]:5432/ batch INSERT+UPDATE sha ffffffffffff da dynamic_route r run 1"
        );
        assert_eq!(
            user("6760a1b2c3d4e5f607182930"),
            "script:6760a1b2c3d4e5f607182930"
        );
    }
}
