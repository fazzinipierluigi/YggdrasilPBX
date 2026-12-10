//! Chiamate attive osservate via ARI (`AppState.active_calls`, pubblicato da
//! `yggdrasil_ari::run_events`): l'istantanea del tenant e della
//! piattaforma, condivisa da API, pannello e TUI.
//!
//! Il tenant di un canale si ricava a ogni lettura con
//! [`yggdrasil_ari::tenant_of`] e l'elenco aggiornato di TUTTI i tenant
//! registrati, qualunque stato (un tenant sospeso può avere ancora chiamate
//! in corso, che la piattaforma deve vedere con il loro tenant).
//!
//! Censura (spec della Fase 4, pezzo 2, §11.4): senza `PersonalData:
//! Lettura` un `caller` o un `connected` con 7 o più cifre (numero esterno)
//! esce mascherato con `mask_number`, come nello storico. La piattaforma
//! vede i numeri completi.

use super::ServiceError;
use super::page::{Page, PageRequest};
use crate::tenant::{AppState, TenantContext};
use yggdrasil_ari::{ActiveCall, ActiveCalls, tenant_of};
use yggdrasil_telephony::cdr::number::{mask_number, normalize};

/// Cifre dalle quali `caller` o `connected` è un numero esterno.
const EXTERNAL_DIGITS: usize = 7;

/// I canali noti, oppure `None` con ARI non raggiungibile. Copia: il
/// riferimento del `watch` non attraversa gli `await`.
pub fn known_calls(state: &AppState) -> Option<Vec<ActiveCall>> {
    match state.active_calls.borrow().clone() {
        ActiveCalls::Known(calls) => Some(calls),
        ActiveCalls::Unavailable => None,
    }
}

/// Slug di tutti i tenant registrati, qualunque stato.
pub async fn all_slugs(state: &AppState) -> Result<Vec<String>, ServiceError> {
    yggdrasil_db::list_tenant_slugs(&state.mongo)
        .await
        .map_err(ServiceError::internal)
}

/// Canali del tenant `tenant`: quelli il cui tenant, secondo
/// [`tenant_of`] sugli slug di tutti i tenant `slugs`, è esattamente
/// `tenant`. La stessa regola per API, pannello e TUI.
pub fn calls_of_tenant(calls: Vec<ActiveCall>, slugs: &[String], tenant: &str) -> Vec<ActiveCall> {
    calls
        .into_iter()
        .filter(|call| tenant_of(&call.name, slugs).as_deref() == Some(tenant))
        .collect()
}

/// Ogni canale con il suo tenant ([`tenant_of`] sugli slug di tutti i
/// tenant `slugs`; `None` se non riconoscibile), per la piattaforma.
pub fn calls_with_tenants(
    calls: Vec<ActiveCall>,
    slugs: &[String],
) -> Vec<(ActiveCall, Option<String>)> {
    calls
        .into_iter()
        .map(|call| {
            let tenant = tenant_of(&call.name, slugs);
            (call, tenant)
        })
        .collect()
}

/// Il valore mascherato se ha almeno [`EXTERNAL_DIGITS`] cifre (numero
/// esterno); interni e nomi restano come sono.
pub(crate) fn masked(value: String, country: &str) -> String {
    if value.chars().filter(char::is_ascii_digit).count() >= EXTERNAL_DIGITS {
        mask_number(&normalize(&value, country))
    } else {
        value
    }
}

/// Il canale come lo vede chi non ha `PersonalData: Lettura`: `caller` e
/// `connected` esterni mascherati con il Paese predefinito `country`, il
/// resto invariato.
pub fn mask_call(mut call: ActiveCall, country: &str) -> ActiveCall {
    call.caller = masked(call.caller, country);
    call.connected = masked(call.connected, country);
    call
}

/// Canali del tenant, censurati se `numbers_visible` è falso (`PersonalData:
/// Lettura` del chiamante); `None` con ARI non raggiungibile.
pub async fn tenant_calls(
    state: &AppState,
    tenant: &TenantContext,
    numbers_visible: bool,
) -> Result<Option<Vec<ActiveCall>>, ServiceError> {
    let Some(calls) = known_calls(state) else {
        return Ok(None);
    };
    let slugs = all_slugs(state).await?;
    let own = calls_of_tenant(calls, &slugs, tenant.slug.as_str());
    if numbers_visible || own.is_empty() {
        return Ok(Some(own));
    }
    let country = super::cdr::settings_get(state, tenant)
        .await?
        .default_country;
    Ok(Some(
        own.into_iter()
            .map(|call| mask_call(call, &country))
            .collect(),
    ))
}

/// Tutti i canali, ciascuno con il suo tenant, senza censura; `None` con
/// ARI non raggiungibile.
pub async fn platform_calls(
    state: &AppState,
) -> Result<Option<Vec<(ActiveCall, Option<String>)>>, ServiceError> {
    let Some(calls) = known_calls(state) else {
        return Ok(None);
    };
    let slugs = all_slugs(state).await?;
    Ok(Some(calls_with_tenants(calls, &slugs)))
}

/// Pagina di un'istantanea ordinata per `channel_id` (la chiave di
/// `channel`): al più `page.limit` voci dopo `page.after`. Le chiamate
/// cambiano fra una pagina e l'altra: il cursore dice solo da dove
/// riprendere nell'istantanea successiva.
pub fn page_by_channel<T>(
    mut items: Vec<T>,
    channel: impl Fn(&T) -> &str,
    page: &PageRequest,
) -> Page<T> {
    items.sort_by(|a, b| channel(a).cmp(channel(b)));
    if let Some(after) = page.after.as_deref() {
        items.retain(|item| channel(item) > after);
    }
    let limit = usize::try_from(page.limit.max(1)).unwrap_or(usize::MAX);
    let more = items.len() > limit;
    items.truncate(limit);
    let next_after = if more {
        items.last().map(|item| channel(item).to_string())
    } else {
        None
    };
    Page { items, next_after }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(caller: &str, connected: &str) -> ActiveCall {
        ActiveCall {
            channel_id: "1697530000.1".to_string(),
            name: "PJSIP/acme-sede-00000001".to_string(),
            endpoint: "acme-sede".to_string(),
            caller: caller.to_string(),
            connected: connected.to_string(),
            state: "Up".to_string(),
            since_unix: 1_697_530_000,
        }
    }

    fn storico(raw: &str) -> String {
        mask_number(&normalize(raw, "IT"))
    }

    #[test]
    fn masks_external_numbers() {
        let masked = mask_call(call("+39 333 1234567", "0612345678"), "IT");
        assert_eq!(masked.caller, storico("+39 333 1234567"));
        assert_eq!(masked.connected, storico("0612345678"));
        assert_ne!(masked.caller, "+39 333 1234567");
        assert!(!masked.caller.contains("1234567"), "{}", masked.caller);
        assert!(
            !masked.connected.contains("12345678"),
            "{}",
            masked.connected
        );
        // Il resto del canale non cambia.
        let original = call("+39 333 1234567", "0612345678");
        assert_eq!(masked.channel_id, original.channel_id);
        assert_eq!(masked.name, original.name);
        assert_eq!(masked.endpoint, original.endpoint);
        assert_eq!(masked.state, original.state);
        assert_eq!(masked.since_unix, original.since_unix);
    }

    #[test]
    fn keeps_extensions_and_names() {
        assert_eq!(
            mask_call(call("101", "Mario Rossi"), "IT"),
            call("101", "Mario Rossi")
        );
        assert_eq!(
            mask_call(call("Mario Rossi", "101"), "IT"),
            call("Mario Rossi", "101")
        );
        assert_eq!(mask_call(call("", "123456"), "IT"), call("", "123456"));
    }

    #[test]
    fn pages_follow_channel_id() {
        let mut calls: Vec<ActiveCall> = ["1.3", "1.1", "1.2"]
            .into_iter()
            .map(|id| ActiveCall {
                channel_id: id.to_string(),
                ..call("101", "102")
            })
            .collect();
        calls.push(ActiveCall {
            channel_id: "1.4".to_string(),
            ..call("101", "102")
        });
        fn id(call: &ActiveCall) -> &str {
            &call.channel_id
        }
        let first = page_by_channel(
            calls.clone(),
            id,
            &PageRequest {
                limit: 2,
                after: None,
            },
        );
        let ids: Vec<&str> = first.items.iter().map(id).collect();
        assert_eq!(ids, vec!["1.1", "1.2"]);
        assert_eq!(first.next_after.as_deref(), Some("1.2"));
        let last = page_by_channel(
            calls,
            id,
            &PageRequest {
                limit: 2,
                after: first.next_after,
            },
        );
        let ids: Vec<&str> = last.items.iter().map(id).collect();
        assert_eq!(ids, vec!["1.3", "1.4"]);
        assert_eq!(last.next_after, None);
    }

    #[test]
    fn visible_keeps_everything() {
        // Con `numbers_visible` il servizio non passa da `mask_call`: i
        // canali escono come da `calls_of_tenant`.
        let calls = vec![call("+39 333 1234567", "0612345678")];
        let slugs = vec!["acme".to_string()];
        let own = calls_of_tenant(calls.clone(), &slugs, "acme");
        assert_eq!(own, calls);
        assert_eq!(own[0].caller, "+39 333 1234567");
        assert_eq!(own[0].connected, "0612345678");
    }
}
