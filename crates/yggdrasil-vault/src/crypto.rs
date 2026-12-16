//! Cifratura dei segreti (spec §9): XChaCha20-Poly1305 con una chiave per
//! tenant derivata dalla chiave maestra con HKDF-SHA256 e un nonce casuale di
//! 24 byte a ogni cifratura. L'AAD lega il testo cifrato al tenant, al
//! segreto e alla versione della chiave.

use crate::error::VaultError;
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{Key, XChaCha20Poly1305, XNonce};
use hkdf::Hkdf;
use rand::RngCore;
use rand::rngs::OsRng;
use sha2::Sha256;
use zeroize::Zeroizing;

/// Lunghezza in byte della chiave maestra e di quella del tenant.
pub const KEY_LEN: usize = 32;

/// Lunghezza in byte del nonce di XChaCha20-Poly1305.
pub const NONCE_LEN: usize = 24;

/// Versione del formato del valore cifrato (`value.v`).
pub const FORMAT_VERSION: u32 = 1;

/// Versione della chiave maestra (`value.key_version`).
pub const KEY_VERSION: u32 = 1;

/// Chiave maestra del portafoglio: 32 byte azzerati alla distruzione, mai in
/// un `Debug`, in un log o in una risposta.
#[derive(Clone)]
pub struct MasterKey(Zeroizing<[u8; KEY_LEN]>);

impl MasterKey {
    /// 32 byte casuali dal generatore del sistema operativo.
    pub fn generate() -> MasterKey {
        let mut bytes = Zeroizing::new([0u8; KEY_LEN]);
        OsRng.fill_bytes(bytes.as_mut());
        MasterKey(bytes)
    }

    pub fn from_bytes(bytes: [u8; KEY_LEN]) -> MasterKey {
        MasterKey(Zeroizing::new(bytes))
    }

    /// I byte della chiave, per scriverla nel file e confrontarla.
    pub fn as_bytes(&self) -> &[u8; KEY_LEN] {
        &self.0
    }
}

impl std::fmt::Debug for MasterKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("MasterKey(***)")
    }
}

/// Valore cifrato: lo stesso contenuto di `value` nel documento del segreto.
#[derive(Clone, PartialEq, Eq)]
pub struct Sealed {
    pub v: u32,
    pub key_version: u32,
    pub nonce: [u8; NONCE_LEN],
    pub ciphertext: Vec<u8>,
}

impl std::fmt::Debug for Sealed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Sealed")
            .field("v", &self.v)
            .field("key_version", &self.key_version)
            .finish_non_exhaustive()
    }
}

/// Chiave del tenant: HKDF-SHA256 della chiave maestra, salt vuoto,
/// `info = "yggdrasil-vault/v1/" + slug`.
pub fn tenant_key(master: &MasterKey, slug: &str) -> Zeroizing<[u8; KEY_LEN]> {
    let mut okm = Zeroizing::new([0u8; KEY_LEN]);
    let info = format!("yggdrasil-vault/v1/{slug}");
    // `expand` fallisce solo se l'uscita supera 255 volte l'hash: con 32 byte
    // no, e in quel caso la chiave resta di zeri, che non decifra nulla.
    let expanded =
        Hkdf::<Sha256>::new(None, master.as_bytes()).expand(info.as_bytes(), okm.as_mut());
    debug_assert!(expanded.is_ok(), "HKDF: lunghezza d'uscita non valida");
    okm
}

/// `slug \0 id \0 key_version` (decimale).
fn aad(slug: &str, id: &str, key_version: u32) -> Vec<u8> {
    let mut out = Vec::with_capacity(slug.len() + id.len() + 8);
    out.extend_from_slice(slug.as_bytes());
    out.push(0);
    out.extend_from_slice(id.as_bytes());
    out.push(0);
    out.extend_from_slice(key_version.to_string().as_bytes());
    out
}

fn cipher(master: &MasterKey, slug: &str) -> XChaCha20Poly1305 {
    let key = tenant_key(master, slug);
    XChaCha20Poly1305::new(Key::from_slice(key.as_ref()))
}

/// Cifra `plaintext` per il segreto `id` del tenant `slug`, con un nonce
/// nuovo a ogni chiamata. Fallisce con [`VaultError::Crypto`] solo se la
/// cifratura stessa fallisce (testo di ~256 GB: mai con i limiti dei valori).
pub fn seal(
    master: &MasterKey,
    slug: &str,
    id: &str,
    plaintext: &[u8],
) -> Result<Sealed, VaultError> {
    let mut nonce = [0u8; NONCE_LEN];
    OsRng.fill_bytes(&mut nonce);
    let ciphertext = cipher(master, slug)
        .encrypt(
            XNonce::from_slice(&nonce),
            Payload {
                msg: plaintext,
                aad: &aad(slug, id, KEY_VERSION),
            },
        )
        .map_err(|_| VaultError::Crypto)?;
    Ok(Sealed {
        v: FORMAT_VERSION,
        key_version: KEY_VERSION,
        nonce,
        ciphertext,
    })
}

/// Decifra il valore. Una versione del formato o della chiave sconosciuta,
/// una chiave diversa, un altro tenant o un altro segreto, dati manomessi:
/// sempre [`VaultError::Undecryptable`].
pub fn open(
    master: &MasterKey,
    slug: &str,
    id: &str,
    sealed: &Sealed,
) -> Result<Zeroizing<Vec<u8>>, VaultError> {
    if sealed.v != FORMAT_VERSION || sealed.key_version != KEY_VERSION {
        return Err(VaultError::Undecryptable);
    }
    cipher(master, slug)
        .decrypt(
            XNonce::from_slice(&sealed.nonce),
            Payload {
                msg: &sealed.ciphertext,
                aad: &aad(slug, id, sealed.key_version),
            },
        )
        .map(Zeroizing::new)
        .map_err(|_| VaultError::Undecryptable)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::VaultError;

    fn master() -> MasterKey {
        MasterKey::from_bytes([7u8; KEY_LEN])
    }

    #[test]
    fn seal_open_roundtrip() {
        let sealed = seal(&master(), "acme", "id1", b"segreto-di-prova").unwrap();
        assert_eq!((sealed.v, sealed.key_version), (1, 1));
        let plain = open(&master(), "acme", "id1", &sealed).unwrap();
        assert_eq!(plain.as_slice(), b"segreto-di-prova");
    }

    #[test]
    fn nonce_changes_every_seal() {
        let a = seal(&master(), "acme", "id1", b"x").unwrap();
        let b = seal(&master(), "acme", "id1", b"x").unwrap();
        assert_ne!(a.nonce, b.nonce);
        assert_ne!(a.ciphertext, b.ciphertext);
    }

    #[test]
    fn ciphertext_bound_to_tenant_and_id() {
        let sealed = seal(&master(), "acme", "id1", b"x").unwrap();
        assert!(matches!(
            open(&master(), "beta", "id1", &sealed),
            Err(VaultError::Undecryptable)
        ));
        assert!(matches!(
            open(&master(), "acme", "id2", &sealed),
            Err(VaultError::Undecryptable)
        ));
        let other = MasterKey::from_bytes([8u8; KEY_LEN]);
        assert!(matches!(
            open(&other, "acme", "id1", &sealed),
            Err(VaultError::Undecryptable)
        ));
    }

    #[test]
    fn tampered_ciphertext_is_undecryptable() {
        let mut sealed = seal(&master(), "acme", "id1", b"x").unwrap();
        sealed.ciphertext[0] ^= 1;
        assert!(matches!(
            open(&master(), "acme", "id1", &sealed),
            Err(VaultError::Undecryptable)
        ));
    }

    #[test]
    fn unknown_versions_are_undecryptable() {
        let sealed = seal(&master(), "acme", "id1", b"x").unwrap();
        let mut other_format = Sealed {
            v: 2,
            key_version: sealed.key_version,
            nonce: sealed.nonce,
            ciphertext: sealed.ciphertext.clone(),
        };
        assert!(matches!(
            open(&master(), "acme", "id1", &other_format),
            Err(VaultError::Undecryptable)
        ));
        other_format.v = 1;
        other_format.key_version = 2;
        assert!(matches!(
            open(&master(), "acme", "id1", &other_format),
            Err(VaultError::Undecryptable)
        ));
    }

    #[test]
    fn tenant_keys_differ() {
        let a = tenant_key(&master(), "acme");
        let b = tenant_key(&master(), "beta");
        assert_ne!(*a, *b);
        assert_eq!(*a, *tenant_key(&master(), "acme"));
        assert_ne!(*a, [7u8; KEY_LEN]);
    }

    /// HKDF-SHA256, salt vuoto, info `yggdrasil-vault/v1/<slug>`: la chiave
    /// del tenant non cambia mai fra versioni del programma.
    #[test]
    fn tenant_key_is_hkdf_sha256_of_the_documented_info() {
        use hkdf::Hkdf;
        use sha2::Sha256;
        let mut expected = [0u8; KEY_LEN];
        Hkdf::<Sha256>::new(None, &[7u8; KEY_LEN])
            .expand(b"yggdrasil-vault/v1/acme", &mut expected)
            .unwrap();
        assert_eq!(*tenant_key(&master(), "acme"), expected);
    }

    #[test]
    fn generated_keys_differ() {
        assert_ne!(
            MasterKey::generate().as_bytes(),
            MasterKey::generate().as_bytes()
        );
    }
}
