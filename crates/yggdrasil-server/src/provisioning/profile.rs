//! Profilo del telefono per i generatori, uno solo per la rotta pubblica
//! (`http.rs`) e per l'anteprima e il dettaglio (`services::phones`): linee,
//! tasti risolti e impostazioni effettive (spec §7.6 e §8, Ruling 3 del piano).

use mongodb::Database;
use yggdrasil_telephony::TelephonyError;
use yggdrasil_telephony::extension::find_extension;
use yggdrasil_telephony::provisioning::{
    Account, DeviceKind, Key, KeyWarning, LineAccount, ModelInfo, Phone, PhoneProfile,
    ProvisioningSettings, effective_settings, get_template, key_context, resolve_keys,
};
use yggdrasil_telephony::settings::get_settings;

/// Porta SIP dei telefoni: fissa.
pub const SIP_PORT: u16 = 5060;

/// Da dove vengono i tasti del telefono.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeysOrigin {
    /// Il modello dei tasti del tenant per quel modello di telefono.
    Template,
    /// I tasti propri del telefono.
    Custom,
    /// Nessun tasto gestito: il file non ne scrive.
    None,
}

/// Profilo pronto per i generatori e gli avvisi della risoluzione dei tasti.
#[derive(Clone)]
pub struct BuiltProfile {
    pub profile: PhoneProfile,
    pub warnings: Vec<KeyWarning>,
    pub keys_origin: KeysOrigin,
}

// Delega a `PhoneProfile`, che non mostra password né token.
impl std::fmt::Debug for BuiltProfile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BuiltProfile")
            .field("profile", &self.profile)
            .field("warnings", &self.warnings)
            .field("keys_origin", &self.keys_origin)
            .finish()
    }
}

/// Tasti salvati del telefono: i suoi se ne ha (anche vuoti), altrimenti il
/// modello del tenant per il suo modello (solo per i telefoni fissi).
pub async fn saved_keys(
    db: &Database,
    phone: &Phone,
    model: &'static ModelInfo,
) -> Result<(Option<Vec<Key>>, KeysOrigin), TelephonyError> {
    if let Some(keys) = &phone.keys {
        return Ok((Some(keys.clone()), KeysOrigin::Custom));
    }
    if model.kind == DeviceKind::DectBase {
        return Ok((None, KeysOrigin::None));
    }
    Ok(match get_template(db, phone.vendor, model.model).await? {
        Some(template) => (Some(template.keys), KeysOrigin::Template),
        None => (None, KeysOrigin::None),
    })
}

/// Profilo del telefono:
/// - linee: la linea 1 dall'interno, poi le linee in più; un interno che
///   non c'è più lascia la sua linea senza account (come nel pezzo 1);
/// - tasti: quelli del telefono, o il modello del tenant, risolti con i dati
///   del tenant e le linee configurate; i riferimenti orfani diventano avvisi;
/// - impostazioni: override del telefono, poi tenant, poi predefinito.
pub async fn build_profile(
    db: &Database,
    phone: &Phone,
    model: &'static ModelInfo,
    sip_host: &str,
    url: String,
    prov: &ProvisioningSettings,
) -> Result<BuiltProfile, TelephonyError> {
    let mut lines: Vec<(u8, &str)> = phone
        .extension
        .as_deref()
        .map(|number| (1, number))
        .into_iter()
        .chain(
            phone
                .extra_lines
                .iter()
                .map(|extra| (extra.line, extra.extension.as_str())),
        )
        .collect();
    lines.sort_by_key(|(line, _)| *line);
    let mut accounts = Vec::with_capacity(lines.len());
    for (line, number) in lines {
        if let Some(extension) = find_extension(db, number).await? {
            accounts.push(LineAccount {
                line,
                account: Account {
                    number: extension.number,
                    display_name: extension.display_name,
                    sip_username: extension.sip_username,
                    sip_password: extension.sip_password,
                },
                transport: phone.transport,
            });
        }
    }

    let (saved, keys_origin) = saved_keys(db, phone, model).await?;
    let (keys, warnings) = match saved {
        Some(saved) => {
            let ctx = key_context(db).await?;
            let configured: Vec<u8> = accounts.iter().map(|a| a.line).collect();
            let (keys, warnings) =
                resolve_keys(model, phone.expansion_modules, &saved, &configured, &ctx);
            (Some(keys), warnings)
        }
        None => (None, Vec::new()),
    };

    let timezone = get_settings(db).await?.timezone;
    Ok(BuiltProfile {
        profile: PhoneProfile {
            mac: phone.mac.clone(),
            model,
            accounts,
            sip_host: sip_host.to_string(),
            sip_port: SIP_PORT,
            provisioning_url: url,
            settings: effective_settings(&timezone, prov, &phone.overrides),
            resync_min: prov.resync_min,
            keys,
            expansion_modules: phone.expansion_modules,
            firmware: None,
        },
        warnings,
        keys_origin,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use yggdrasil_telephony::provisioning::{
        EffectiveSettings, Mac, ProvLanguage, Ringtone, Transport, Vendor, find_model,
    };

    #[test]
    fn built_profile_debug_hides_secrets() {
        let password = "Segreta-Linea-2-xyz";
        let token = "Zq3vN8kT1xWp6yR2mB5cH9dF4gJ7sL0a";
        let built = BuiltProfile {
            profile: PhoneProfile {
                mac: Mac::parse("805ec0aa1601").unwrap(),
                model: find_model(Vendor::Yealink, "T54W").unwrap(),
                accounts: vec![LineAccount {
                    line: 2,
                    account: Account {
                        number: "102".into(),
                        display_name: "Anna".into(),
                        sip_username: "acme-102".into(),
                        sip_password: password.into(),
                    },
                    transport: Transport::Udp,
                }],
                sip_host: "sip.example.it".into(),
                sip_port: SIP_PORT,
                provisioning_url: format!("https://pbx.example.it/_prov/{token}/"),
                settings: EffectiveSettings {
                    language: ProvLanguage::It,
                    timezone: "Europe/Rome".into(),
                    time_format: None,
                    ringtone: Ringtone::Default,
                },
                resync_min: 60,
                keys: None,
                expansion_modules: 0,
                firmware: None,
            },
            warnings: Vec::new(),
            keys_origin: KeysOrigin::None,
        };
        for text in [format!("{built:?}"), format!("{built:#?}")] {
            assert!(!text.contains(password), "{text}");
            assert!(!text.contains(token), "{text}");
            assert!(text.contains("acme-102"), "{text}");
        }
    }
}
