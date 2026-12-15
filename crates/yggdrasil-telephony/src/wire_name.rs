//! Nomi degli enum come li scrive serde: `as_str()` e `FromStr` scritti una
//! volta sola con [`wire_names!`], al posto delle copie a mano nel server.
//! Il test `as_str_matches_serde` di ogni enum confronta i nomi con serde.

/// Nome che nessuna variante dell'enum ha.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("valore sconosciuto: {0}")]
pub struct UnknownName(pub String);

/// `as_str()` (il nome serde della variante), `FromStr` (l'inverso) e
/// `WIRE_VARIANTS` (tutte le varianti, per il test di corrispondenza con
/// serde) di un enum senza dati.
macro_rules! wire_names {
    ($ty:ident { $($variant:ident => $name:literal),+ $(,)? }) => {
        impl $ty {
            /// Tutte le varianti, nell'ordine della dichiarazione.
            pub const WIRE_VARIANTS: &'static [$ty] = &[$($ty::$variant),+];

            /// Il nome della variante, lo stesso di serde.
            pub fn as_str(self) -> &'static str {
                match self {
                    $($ty::$variant => $name),+
                }
            }
        }

        impl std::str::FromStr for $ty {
            type Err = $crate::wire_name::UnknownName;

            fn from_str(text: &str) -> Result<Self, Self::Err> {
                match text {
                    $($name => Ok($ty::$variant),)+
                    other => Err($crate::wire_name::UnknownName(other.to_string())),
                }
            }
        }
    };
}

pub(crate) use wire_names;

/// Per i test: `as_str` coincide con serde e `FromStr` torna indietro, per
/// ogni variante.
#[cfg(test)]
pub(crate) fn assert_wire_names<T>(variants: &[T], as_str: fn(T) -> &'static str)
where
    T: Copy + std::fmt::Debug + PartialEq + serde::Serialize + std::str::FromStr,
    <T as std::str::FromStr>::Err: std::fmt::Debug,
{
    assert!(!variants.is_empty());
    for &variant in variants {
        let name = as_str(variant);
        assert_eq!(
            serde_json::to_value(variant).ok(),
            Some(serde_json::Value::String(name.to_string())),
            "{variant:?}"
        );
        assert_eq!(name.parse::<T>().ok(), Some(variant), "{variant:?}");
    }
    assert!("senza-nome".parse::<T>().is_err());
}

#[cfg(test)]
mod tests {
    mod vendor {
        use crate::provisioning::Vendor;

        #[test]
        fn as_str_matches_serde() {
            crate::wire_name::assert_wire_names(Vendor::WIRE_VARIANTS, Vendor::as_str);
        }
    }

    mod trunk_transport {
        use crate::sip_tls::TrunkTransport;

        #[test]
        fn as_str_matches_serde() {
            crate::wire_name::assert_wire_names(
                TrunkTransport::WIRE_VARIANTS,
                TrunkTransport::as_str,
            );
        }
    }

    mod transport {
        use crate::provisioning::Transport;

        #[test]
        fn as_str_matches_serde() {
            crate::wire_name::assert_wire_names(Transport::WIRE_VARIANTS, Transport::as_str);
        }
    }

    mod fetch_scheme {
        use crate::provisioning::FetchScheme;

        #[test]
        fn as_str_matches_serde() {
            crate::wire_name::assert_wire_names(FetchScheme::WIRE_VARIANTS, FetchScheme::as_str);
        }
    }

    mod prov_language {
        use crate::provisioning::ProvLanguage;

        #[test]
        fn as_str_matches_serde() {
            crate::wire_name::assert_wire_names(ProvLanguage::WIRE_VARIANTS, ProvLanguage::as_str);
        }
    }

    mod time_format {
        use crate::provisioning::TimeFormat;

        #[test]
        fn as_str_matches_serde() {
            crate::wire_name::assert_wire_names(TimeFormat::WIRE_VARIANTS, TimeFormat::as_str);
        }
    }

    mod ringtone {
        use crate::provisioning::Ringtone;

        #[test]
        fn as_str_matches_serde() {
            crate::wire_name::assert_wire_names(Ringtone::WIRE_VARIANTS, Ringtone::as_str);
        }
    }

    mod firmware_source {
        use crate::provisioning::FirmwareSource;

        #[test]
        fn as_str_matches_serde() {
            crate::wire_name::assert_wire_names(
                FirmwareSource::WIRE_VARIANTS,
                FirmwareSource::as_str,
            );
        }
    }

    mod firmware_status {
        use crate::provisioning::FirmwareStatus;

        #[test]
        fn as_str_matches_serde() {
            crate::wire_name::assert_wire_names(
                FirmwareStatus::WIRE_VARIANTS,
                FirmwareStatus::as_str,
            );
        }
    }

    mod service_code {
        use crate::provisioning::ServiceCode;

        #[test]
        fn as_str_matches_serde() {
            crate::wire_name::assert_wire_names(ServiceCode::WIRE_VARIANTS, ServiceCode::as_str);
        }
    }

    mod template_mode {
        use crate::provisioning::custom::TemplateMode;

        #[test]
        fn as_str_matches_serde() {
            crate::wire_name::assert_wire_names(TemplateMode::WIRE_VARIANTS, TemplateMode::as_str);
        }
    }

    mod zone {
        use crate::security::Zone;

        #[test]
        fn as_str_matches_serde() {
            crate::wire_name::assert_wire_names(Zone::WIRE_VARIANTS, Zone::as_str);
        }
    }

    mod access {
        use crate::security::Access;

        #[test]
        fn as_str_matches_serde() {
            crate::wire_name::assert_wire_names(Access::WIRE_VARIANTS, Access::as_str);
        }
    }

    mod rule_id {
        use crate::security::RuleId;

        #[test]
        fn as_str_matches_serde() {
            crate::wire_name::assert_wire_names(RuleId::WIRE_VARIANTS, RuleId::as_str);
        }
    }

    mod ban_rule {
        use crate::security::BanRule;

        #[test]
        fn as_str_matches_serde() {
            crate::wire_name::assert_wire_names(BanRule::WIRE_VARIANTS, BanRule::as_str);
        }
    }

    mod ban_scope {
        use crate::security::BanScope;

        #[test]
        fn as_str_matches_serde() {
            crate::wire_name::assert_wire_names(BanScope::WIRE_VARIANTS, BanScope::as_str);
        }
    }
}
