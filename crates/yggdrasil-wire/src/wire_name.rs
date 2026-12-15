//! Nomi degli enum come li scrive serde: `as_str()` e `FromStr` scritti una
//! volta sola con [`wire_names!`](crate::wire_names), per gli enum di questo
//! crate e di `yggdrasil-telephony`.

use std::fmt;

/// Nome che nessuna variante dell'enum ha.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnknownName(pub String);

impl fmt::Display for UnknownName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "valore sconosciuto: {}", self.0)
    }
}

impl std::error::Error for UnknownName {}

/// `as_str()` (il nome serde della variante), `FromStr` (l'inverso) e
/// `WIRE_VARIANTS` (tutte le varianti, per il test di corrispondenza con
/// serde) di un enum senza dati.
#[macro_export]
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

#[cfg(test)]
mod tests {
    use super::UnknownName;

    #[test]
    fn unknown_name_says_the_value() {
        assert_eq!(UnknownName("x".into()).to_string(), "valore sconosciuto: x");
    }
}
