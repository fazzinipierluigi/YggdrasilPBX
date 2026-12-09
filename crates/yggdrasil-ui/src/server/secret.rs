//! Testo segreto negli argomenti delle server function.
//!
//! `#[server]` genera per ogni funzione una struttura degli argomenti con
//! `Debug` derivato: un `String` con una password finirebbe in chiaro in ogni
//! `{:?}`. [`SecretString`] si serializza come una stringa normale (stesso
//! formato sul filo e nei form) ma nel `Debug` scrive solo `<nascosta>`.

use serde::{Deserialize, Serialize};
use std::fmt;

/// Stringa segreta (password): trasparente per serde, nascosta nel `Debug`.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct SecretString(String);

impl SecretString {
    /// Il valore, per passarlo a chi lo verifica o lo salva.
    pub fn expose(&self) -> &str {
        &self.0
    }

    /// Il valore, consumando il contenitore.
    pub fn into_inner(self) -> String {
        self.0
    }
}

impl From<String> for SecretString {
    fn from(value: String) -> Self {
        Self(value)
    }
}

impl From<&str> for SecretString {
    fn from(value: &str) -> Self {
        Self(value.to_string())
    }
}

impl fmt::Debug for SecretString {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("<nascosta>")
    }
}
