//! Filtro segretaria nell'applicazione `yggdrasil-services` (spec §5).
//! Argomenti di `Stasis()` scritti dal dialplan (`config_gen_services.rs`):
//! `filter,{slug},{interno}`, solo se il filtro è attivo e la chiamata non è
//! già passata dal filtro. Il dialplan scrive anche [`FILTER_CALLER_VAR`]
//! (chi chiama, già normalizzato) e [`FILTER_INTERNAL_VAR`] (`1` se è un
//! interno del tenant).
//!
//! La sessione decide e rimanda subito la chiamata al dialplan con
//! `continue`, senza restare in Stasis: squilli e conversazione sono un
//! `Dial` nativo. Il context è `tenant-{slug}-sf_{interno}`:
//! - `pass` se chi chiama passa ([`filter_decision`]) o se il filtro non
//!   c'è più (cancellato dopo la generazione) o l'interno non esiste;
//! - `screen` se non passa e almeno una segretaria esiste ancora;
//! - `exit` se non passa e nessuna segretaria esiste: l'uscita «nessuna
//!   risposta».
//!
//! Il tenant viene solo dagli argomenti. Qualunque cosa non vada (argomenti
//! o variabili illeggibili, MongoDB, `continue` rifiutato) manda il canale al
//! ramo di riserva. Nessun log riporta numeri.

use super::{ServicesAri, Session, tenant_db, to_fallback};
use mongodb::Database;
use yggdrasil_telephony::config_gen::{
    FILTER_CALLER_VAR, FILTER_EXIT_EXTEN, FILTER_INTERNAL_VAR, FILTER_PASS_EXTEN,
    FILTER_SCREEN_EXTEN, filter_context,
};
use yggdrasil_telephony::extension::find_extension;
use yggdrasil_telephony::secretary_filter::{FilterDecision, filter_decision, find_filter};

/// Dove manda la chiamata la decisione del filtro.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Next {
    Pass,
    Screen,
    Exit,
}

impl Next {
    fn exten(self) -> &'static str {
        match self {
            Next::Pass => FILTER_PASS_EXTEN,
            Next::Screen => FILTER_SCREEN_EXTEN,
            Next::Exit => FILTER_EXIT_EXTEN,
        }
    }
}

/// Chi chiama come lo confronta il filtro: solo i caratteri di un interno o
/// di un numero (cifre, lettere, `_` e `+`), come li scrive il dialplan.
fn normalize(caller: &str) -> String {
    caller
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '+'))
        .collect()
}

/// Un interno scritto negli argomenti: lo stesso insieme di caratteri del
/// dominio, per non comporre un context da un testo qualunque.
fn is_identifier(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 64
        && value.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Sessione del filtro (vedi il commento del modulo).
pub async fn filter(session: Session, args: &[String]) {
    let ari = session.ari.clone();
    let channel = session.channel.clone();
    let next = match args {
        [_, slug, extension] if is_identifier(extension) => decide(&session, slug, extension)
            .await
            .map(|next| (filter_context(slug, extension), next)),
        _ => None,
    };
    let Some((context, next)) = next else {
        tracing::warn!("filtro segretaria: decisione impossibile; ramo di riserva");
        to_fallback(ari.as_ref(), &channel).await;
        return;
    };
    if let Err(error) = ari
        .continue_in_dialplan(&channel, &context, next.exten(), 1)
        .await
    {
        tracing::warn!(
            "filtro segretaria: continue non riuscito: {}; ramo di riserva",
            error.without_url()
        );
        to_fallback(ari.as_ref(), &channel).await;
    }
}

/// `None` se non si può decidere (si va alla riserva).
async fn decide(session: &Session, slug: &str, extension: &str) -> Option<Next> {
    let (_, db) = tenant_db(&session.context, slug).await?;
    let ari = session.ari.as_ref();
    let caller = variable(ari, &session.channel, FILTER_CALLER_VAR).await?;
    let internal = variable(ari, &session.channel, FILTER_INTERNAL_VAR).await?;
    next(&db, extension, &normalize(&caller), internal.trim() == "1").await
}

async fn variable(ari: &dyn ServicesAri, channel: &str, name: &str) -> Option<String> {
    match ari.get_variable(channel, name).await {
        Ok(value) => Some(value.unwrap_or_default()),
        Err(error) => {
            tracing::warn!(
                "filtro segretaria: variabile non letta: {}",
                error.without_url()
            );
            None
        }
    }
}

/// La decisione per `caller`; `None` se MongoDB non risponde.
async fn next(db: &Database, extension: &str, caller: &str, internal: bool) -> Option<Next> {
    let found = async {
        let filter = find_filter(db, extension).await?;
        let known = find_extension(db, extension).await?.is_some();
        Ok::<_, yggdrasil_telephony::TelephonyError>((filter, known))
    }
    .await;
    let (filter, known) = match found {
        Ok(found) => found,
        Err(error) => {
            tracing::warn!("filtro segretaria: filtro non letto: {error}");
            return None;
        }
    };
    // Un filtro senza interno, o senza più filtro, è ignorato.
    let Some(filter) = filter.filter(|_| known) else {
        return Some(Next::Pass);
    };
    if filter_decision(&filter, caller, internal) == FilterDecision::Pass {
        return Some(Next::Pass);
    }
    for secretary in &filter.secretaries {
        match find_extension(db, secretary).await {
            Ok(Some(_)) => return Some(Next::Screen),
            Ok(None) => {}
            Err(error) => {
                tracing::warn!("filtro segretaria: segretaria non letta: {error}");
                return None;
            }
        }
    }
    Some(Next::Exit)
}
