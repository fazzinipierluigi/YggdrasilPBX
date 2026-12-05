//! Telefoni e provisioning sul canale locale (Fase 3, pezzo 1).
//!
//! Chiamano direttamente il servizio condiviso (`services::phones`), lo
//! stesso della REST: nessuna seconda logica. I permessi sono quelli delle
//! rotte REST, controllati sulla sessione del canale:
//!
//! - elenco: `Phones: Elenco`;
//! - dettaglio (con l'anteprima mascherata), impostazioni, sconosciuti:
//!   `Phones: Lettura`;
//! - creazione, modifica, cancellazione, salvataggio delle impostazioni,
//!   rotazione del token, cancellazione di uno sconosciuto: `Phones:
//!   Scrittura`;
//! - catalogo dei modelli (pezzo 2): `Phones: Elenco`; tasti del telefono e
//!   modelli dei tasti: `Phones: Lettura` per leggerli, `Phones: Scrittura`
//!   per salvarli o cancellarli.
//!
//! I tasti arrivano come le righe del modulo condiviso (`KeyRow`, testo) e
//! si salvano con le stesse funzioni del pannello web
//! (`crate::ui_phones::save_phone_keys`, `save_template`): stessa
//! conversione e stessi errori per posizione (testi dell'elenco chiuso, mai
//! quelli del dominio), che qui diventano un errore del campo `keys`
//! («Tasto N: messaggio», separati da `; `).
//!
//! La password SIP non esce mai di qui; il token solo nell'URL di chi ha
//! `Phones: Scrittura` (senza, il servizio lo maschera). Gli errori del
//! servizio diventano i testi condivisi di `yggdrasil_ui::phones`: il testo
//! del dominio non esce mai. Permessi, convalida dei moduli ed errori sono
//! quelli del pannello web (`crate::ui_phones`), in un punto solo. Dalla TUI non c'è IP: l'audit di piattaforma
//! parte con `ip: None`.

use crate::services::ServiceError;
use crate::services::phones as service;
use crate::services::security::PlatformCtx;
use crate::tenant::TenantContext;
use crate::ui_manage::with_status;
use crate::ui_manage::{also_allowed, app_state, require_platform};
use crate::ui_manage::{require_tenant, tenant_call};
use crate::ui_phones::{
    PHONES_ELENCO, PHONES_LETTURA, PHONES_SCRITTURA, key_errors_error, phone_input,
    phones_fail as phones_error, platform_input, save_phone_keys, save_template, settings_input,
};
use serde::Serialize;
use serde_json::Value;
use yggdrasil_tui::{ManageError, Op};
use yggdrasil_ui::phones as texts;
use yggdrasil_ui::server::{KeyErrorRow, PhoneForm, SERVICE_UNAVAILABLE};

fn json<T: Serialize>(value: T) -> Result<Value, ManageError> {
    serde_json::to_value(value).map_err(|_| {
        tracing::error!("risposta dei telefoni non serializzabile");
        ManageError::general(SERVICE_UNAVAILABLE)
    })
}

fn json_of<T: Serialize>(result: Result<T, ServiceError>) -> Result<Value, ManageError> {
    json(result.map_err(phones_error)?)
}

fn tenant_context(
    state: &crate::tenant::AppState,
    slug: yggdrasil_db::TenantSlug,
) -> TenantContext {
    TenantContext {
        db: state.mongo.tenant(&slug),
        slug,
    }
}

/// Dettaglio del telefono con l'anteprima mascherata.
async fn detail(
    state: &crate::tenant::AppState,
    tenant: &TenantContext,
    mac: &str,
) -> Result<Value, ManageError> {
    let detail = service::get(state, tenant, mac)
        .await
        .map_err(phones_error)?;
    let preview = service::preview(state, tenant, mac)
        .await
        .map_err(phones_error)?;
    let mut value = json(detail)?;
    if let Some(object) = value.as_object_mut() {
        object.insert("preview".to_string(), Value::String(preview));
    }
    Ok(value)
}

/// Esito di un salvataggio dei tasti: la vista del servizio, o gli errori
/// per posizione del pannello web come un solo errore del campo `keys`.
fn saved<T: Serialize>(
    result: Result<Result<T, Vec<KeyErrorRow>>, ManageError>,
) -> Result<Value, ManageError> {
    match result? {
        Ok(view) => json(view),
        Err(rows) => Err(key_errors_error(&rows)),
    }
}

/// Esegue una `Op` dei telefoni o del provisioning con il servizio condiviso.
pub(super) async fn run(op: Op, t: String) -> Result<Value, ManageError> {
    match op {
        Op::PhonesList => {
            let (state, tenant) = tenant_call(&t, PHONES_ELENCO).await?;
            json_of(service::list(&state, &tenant).await)
        }
        Op::PhoneGet { mac } => {
            let (state, tenant) = tenant_call(&t, PHONES_LETTURA).await?;
            detail(&state, &tenant, &mac).await
        }
        Op::PhoneCreate { input } => {
            let user = require_tenant(&t, PHONES_SCRITTURA).await?;
            let state = app_state()?;
            let tenant = tenant_context(&state, user.tenant);
            let input = phone_input(input)?;
            json_of(service::create(&state, &tenant, &user.user_id, input).await)
        }
        Op::PhoneUpdate { mac, input } => {
            let user = require_tenant(&t, PHONES_SCRITTURA).await?;
            let state = app_state()?;
            let tenant = tenant_context(&state, user.tenant);
            // Il MAC è quello del telefono modificato, non del modulo.
            let input = phone_input(PhoneForm {
                mac: mac.clone(),
                ..input
            })?;
            json_of(service::update(&state, &tenant, &user.user_id, &mac, input).await)
        }
        Op::PhoneDelete { mac } => {
            let user = require_tenant(&t, PHONES_SCRITTURA).await?;
            let state = app_state()?;
            let tenant = tenant_context(&state, user.tenant);
            json_of(service::delete(&state, &tenant, &user.user_id, &mac).await)
        }
        Op::ProvisioningGet => {
            let (state, tenant) = tenant_call(&t, PHONES_LETTURA).await?;
            // Senza `Scrittura` il servizio maschera il token nell'URL.
            let can_write = also_allowed(&state, &t, PHONES_SCRITTURA).await;
            json_of(service::settings(&state, &tenant, can_write).await)
        }
        Op::ProvisioningSet { input } => {
            let user = require_tenant(&t, PHONES_SCRITTURA).await?;
            let state = app_state()?;
            let tenant = tenant_context(&state, user.tenant);
            let input = settings_input(input)?;
            json_of(service::save_settings(&state, &tenant, &user.user_id, input).await)
        }
        Op::ProvisioningRotate { immediate } => {
            let user = require_tenant(&t, PHONES_SCRITTURA).await?;
            let state = app_state()?;
            let tenant = tenant_context(&state, user.tenant);
            json_of(service::rotate(&state, &tenant, &user.user_id, immediate).await)
        }
        Op::ProvisioningUnknownList => {
            let (state, tenant) = tenant_call(&t, PHONES_LETTURA).await?;
            json_of(service::unknown(&state, &tenant).await)
        }
        Op::ProvisioningUnknownDelete { mac } => {
            let user = require_tenant(&t, PHONES_SCRITTURA).await?;
            let state = app_state()?;
            let tenant = tenant_context(&state, user.tenant);
            json_of(service::delete_unknown(&state, &tenant, &user.user_id, &mac).await)
        }
        Op::PlatformProvisioningGet => {
            require_platform().await?;
            let state = app_state()?;
            json_of(service::platform(&state).await)
        }
        Op::PlatformProvisioningSet { input } => {
            let admin = require_platform().await?;
            let state = app_state()?;
            let ctx = PlatformCtx { admin, ip: None };
            json_of(service::save_platform(&state, &ctx, platform_input(input)?).await)
        }
        Op::PhoneModels => {
            tenant_call(&t, PHONES_ELENCO).await?;
            json(service::models())
        }
        Op::PhoneKeysGet { mac } => {
            let (state, tenant) = tenant_call(&t, PHONES_LETTURA).await?;
            json_of(service::keys(&state, &tenant, &mac).await)
        }
        Op::PhoneKeysSet { mac, input } => {
            let user = require_tenant(&t, PHONES_SCRITTURA).await?;
            let state = app_state()?;
            let tenant = tenant_context(&state, user.tenant);
            // La vista del servizio, con `skipped`: i tasti del modello che
            // la copia (`p`) non ha portato, come nell'avviso del web.
            match save_phone_keys(&state, &tenant, &user.user_id, &mac, input).await? {
                Ok(saved) => {
                    let mut value = json(saved.view)?;
                    if let Some(object) = value.as_object_mut() {
                        object.insert("skipped".to_string(), json(saved.skipped)?);
                    }
                    Ok(value)
                }
                Err(rows) => Err(key_errors_error(&rows)),
            }
        }
        Op::PhoneTemplatesList => {
            let (state, tenant) = tenant_call(&t, PHONES_LETTURA).await?;
            json_of(service::templates(&state, &tenant).await)
        }
        Op::PhoneTemplateGet { vendor, model } => {
            let (state, tenant) = tenant_call(&t, PHONES_LETTURA).await?;
            json_of(service::template(&state, &tenant, &vendor, &model).await)
        }
        Op::PhoneTemplateSet {
            vendor,
            model,
            keys,
        } => {
            let user = require_tenant(&t, PHONES_SCRITTURA).await?;
            let state = app_state()?;
            let tenant = tenant_context(&state, user.tenant);
            saved(save_template(&state, &tenant, &user.user_id, &vendor, &model, &keys).await)
        }
        Op::PhoneTemplateDelete { vendor, model } => {
            let user = require_tenant(&t, PHONES_SCRITTURA).await?;
            let state = app_state()?;
            let tenant = tenant_context(&state, user.tenant);
            match service::delete_template(&state, &tenant, &user.user_id, &vendor, &model).await {
                Ok(()) => Ok(Value::Null),
                Err(ServiceError::NotFound) => Err(with_status(
                    ServiceError::NotFound.status(),
                    ManageError::general(texts::TEMPLATE_MISSING),
                )),
                Err(error) => Err(phones_error(error)),
            }
        }
        // Le altre operazioni non passano da qui.
        _ => Err(ManageError::general(SERVICE_UNAVAILABLE)),
    }
}
