use crate::error::AuthError;
use argon2::{
    Argon2,
    password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString, rand_core::OsRng},
};

const MIN_PASSWORD_LEN: usize = 8;

/// Hash fittizio usato per far costare a un login con utente sconosciuto lo
/// stesso tempo di una verifica reale (anti-enumerazione).
pub const DUMMY_PASSWORD_HASH: &str = "$argon2id$v=19$m=19456,t=2,p=1$Al25+p6PHu7rvG+tgf7xpg$qD5dngLO8KnHmUAPBB5yqF/pI5xwYnZ8VZdh7CVKA/I";

pub fn hash_password(plain: &str) -> Result<String, AuthError> {
    if plain.chars().count() < MIN_PASSWORD_LEN {
        return Err(AuthError::WeakPassword);
    }
    let salt = SaltString::generate(&mut OsRng);
    let hash = Argon2::default().hash_password(plain.as_bytes(), &salt)?;
    Ok(hash.to_string())
}

pub fn verify_password(plain: &str, hash: &str) -> Result<bool, AuthError> {
    let parsed = PasswordHash::new(hash)?;
    match Argon2::default().verify_password(plain.as_bytes(), &parsed) {
        Ok(()) => Ok(true),
        Err(argon2::password_hash::Error::Password) => Ok(false),
        Err(other) => Err(AuthError::Hash(other.to_string())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hash_then_verify_same_password_succeeds() {
        let hash = hash_password("correct horse battery").unwrap();
        assert!(verify_password("correct horse battery", &hash).unwrap());
    }

    #[test]
    fn verify_with_wrong_password_returns_false() {
        let hash = hash_password("correct horse battery").unwrap();
        assert!(!verify_password("wrong password", &hash).unwrap());
    }

    #[test]
    fn hash_password_rejects_short_password() {
        let result = hash_password("short");
        assert!(matches!(result, Err(crate::error::AuthError::WeakPassword)));
    }

    #[test]
    fn verify_password_with_garbage_hash_returns_error() {
        let result = verify_password("anything", "not-a-valid-phc-string");
        assert!(result.is_err());
    }

    #[test]
    fn hash_password_counts_characters_not_bytes() {
        // 7 caratteri, 14 byte UTF-8: sotto il minimo di 8 caratteri.
        let result = hash_password("àèìòùàè");
        assert!(matches!(result, Err(crate::error::AuthError::WeakPassword)));
    }

    #[test]
    fn hash_password_accepts_eight_multibyte_characters() {
        // 8 caratteri scalari, più di 8 byte UTF-8.
        let result = hash_password("àèìòùàèì");
        assert!(result.is_ok());
    }
}
