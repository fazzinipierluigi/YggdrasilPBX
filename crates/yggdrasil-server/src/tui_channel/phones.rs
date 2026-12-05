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
//! diventano i tasti del dominio qui; il servizio li convalida come per la
//! REST. Gli errori per posizione del servizio (testo del dominio) non
//! escono: diventano `INVALID_KEYS` sul campo `keys`, e la TUI convalida
//! prima il tasto che modifica con i testi condivisi.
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
use crate::ui_manage::{also_allowed, app_state, require_platform};
use crate::ui_manage::{rejected_field, with_status};
use crate::ui_manage::{require_tenant, tenant_call};
use crate::ui_phones::{
    PHONES_ELENCO, PHONES_LETTURA, PHONES_SCRITTURA, phone_input, phones_fail as phones_error,
    platform_input, settings_input,
};
use serde::Serialize;
use serde_json::Value;
use yggdrasil_telephony::provisioning::{Key, KeyKind, ServiceCode};
use yggdrasil_tui::{ManageError, Op};
use yggdrasil_ui::phones as texts;
use yggdrasil_ui::server::{KeyRow, KeysForm, PhoneForm, SERVICE_UNAVAILABLE};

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

/// Riga del modulo dei tasti → tasto del dominio, con i testi condivisi
/// (campo `keys`). Posizione, linea, interno e slot li verifica il
/// servizio.
fn key_of(row: &KeyRow) -> Result<Key, ManageError> {
    let value = row.value.trim();
    let missing = || rejected_field("keys", texts::KEY_VALUE_MISSING);
    let kind = match row.kind.as_str() {
        "line" => KeyKind::Line {
            line: value.parse().map_err(|_| missing())?,
        },
        "blf" if !value.is_empty() => KeyKind::Blf {
            extension: value.to_string(),
        },
        "blf" => return Err(missing()),
        "park" => KeyKind::Park {
            slot: value.parse().map_err(|_| missing())?,
        },
        "speed_dial" => KeyKind::SpeedDial {
            number: texts::validate_speed_dial(value)
                .map_err(|message| rejected_field("keys", message))?,
        },
        "service" => KeyKind::Service {
            code: serde_json::from_value::<ServiceCode>(Value::String(value.to_string()))
                .map_err(|_| rejected_field("keys", texts::KEY_SERVICE_INVALID))?,
        },
        _ => return Err(rejected_field("keys", texts::KEY_KIND_INVALID)),
    };
    let label =
        texts::validate_key_label(&row.label).map_err(|message| rejected_field("keys", message))?;
    Ok(Key {
        module: row.module,
        index: row.index,
        kind,
        label,
    })
}

fn keys_of(rows: &[KeyRow]) -> Result<Vec<Key>, ManageError> {
    rows.iter().map(key_of).collect()
}

fn keys_input(form: KeysForm) -> Result<service::KeysInput, ManageError> {
    let mode = match form.mode.as_str() {
        "inherit" => service::KeysMode::Inherit,
        "custom" => service::KeysMode::Custom,
        _ => return Err(rejected_field("mode", texts::INVALID_KEYS_MODE)),
    };
    let keys = match mode {
        service::KeysMode::Inherit => None,
        service::KeysMode::Custom => Some(keys_of(&form.keys)?),
    };
    Ok(service::KeysInput { mode, keys })
}

/// Esito del servizio sui tasti: gli errori per posizione (testo del
/// dominio) diventano il riassunto condiviso; un modello dei tasti fuori
/// catalogo o DECT, o che non c'è, i testi dei modelli dei tasti.
fn keys_error(error: ServiceError, template: bool) -> ManageError {
    let status = error.status();
    match error {
        ServiceError::KeyErrors(_) => {
            with_status(status, ManageError::at("keys", texts::INVALID_KEYS))
        }
        ServiceError::Invalid { field: "model", .. } if template => with_status(
            status,
            ManageError::at("model", texts::INVALID_TEMPLATE_MODEL),
        ),
        ServiceError::NotFound if template => {
            with_status(status, ManageError::general(texts::TEMPLATE_MISSING))
        }
        other => phones_error(other),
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
            let input = keys_input(input)?;
            let view = service::set_keys(&state, &tenant, &user.user_id, &mac, input)
                .await
                .map_err(|error| keys_error(error, false))?;
            json(view)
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
            let keys = keys_of(&keys)?;
            let view = service::put_template(&state, &tenant, &user.user_id, &vendor, &model, keys)
                .await
                .map_err(|error| keys_error(error, true))?;
            json(view)
        }
        Op::PhoneTemplateDelete { vendor, model } => {
            let user = require_tenant(&t, PHONES_SCRITTURA).await?;
            let state = app_state()?;
            let tenant = tenant_context(&state, user.tenant);
            service::delete_template(&state, &tenant, &user.user_id, &vendor, &model)
                .await
                .map_err(|error| keys_error(error, true))?;
            Ok(Value::Null)
        }
        // Le altre operazioni non passano da qui.
        _ => Err(ManageError::general(SERVICE_UNAVAILABLE)),
    }
}
