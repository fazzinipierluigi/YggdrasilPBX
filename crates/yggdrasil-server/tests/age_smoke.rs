//! Prova preliminare del backup (Task 1): il crate `age` cifra e decifra in
//! streaming 1 MiB, con il destinatario X25519 della spec (§5.2) e con quello
//! ibrido post-quantistico `pq` (ML-KEM-768 + X25519) che la 0.13 indica come
//! sostituto. Il Task 2 sostituisce questo file con i test del modulo di
//! cifratura.

use std::io::{Read, Write};

use age::secrecy::ExposeSecret;

/// 1 MiB non uniforme.
fn un_mib() -> Vec<u8> {
    (0..1024 * 1024u32)
        .map(|i| (i.wrapping_mul(2_654_435_761) >> 24) as u8)
        .collect()
}

/// Cifra `chiaro` a pezzi da 64 KiB, per passare dallo stream.
fn cifra(destinatario: &dyn age::Recipient, chiaro: &[u8]) -> Vec<u8> {
    let cifratore =
        age::Encryptor::with_recipients(std::iter::once(destinatario)).expect("cifratore");
    let mut cifrato = Vec::new();
    let mut scrittore = cifratore.wrap_output(&mut cifrato).expect("stream");
    for pezzo in chiaro.chunks(64 * 1024) {
        scrittore.write_all(pezzo).expect("scrittura");
    }
    scrittore.finish().expect("chiusura dello stream");
    assert!(cifrato.starts_with(b"age-encryption.org/v1\n"));
    assert!(cifrato.len() > chiaro.len());
    cifrato
}

/// Decifra leggendo a pezzi da 64 KiB; `None` se nessuna identità apre il file.
fn decifra(identita: &[&dyn age::Identity], cifrato: &[u8]) -> Option<Vec<u8>> {
    let decifratore = age::Decryptor::new(cifrato).expect("intestazione");
    let mut lettore = decifratore.decrypt(identita.iter().copied()).ok()?;
    let mut decifrato = Vec::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = lettore.read(&mut buf).expect("lettura");
        if n == 0 {
            break;
        }
        decifrato.extend_from_slice(&buf[..n]);
    }
    Some(decifrato)
}

/// Con la 0.13 `x25519::Identity::generate` e `x25519::Recipient` sono
/// deprecati (servono la feature `legacy` e `#[allow(deprecated)]`).
#[test]
#[allow(deprecated)]
fn x25519_cifra_e_decifra_un_mib_in_streaming() {
    let identita = age::x25519::Identity::generate();
    let chiaro = un_mib();
    let cifrato = cifra(&identita.to_public(), &chiaro);

    // Una riga del file delle chiavi: si rilegge dalla stringa segreta.
    let riga = identita.to_string();
    let riletta: age::x25519::Identity = riga.expose_secret().parse().expect("identità");
    assert_eq!(decifra(&[&riletta], &cifrato).as_deref(), Some(&chiaro[..]));

    // Un'altra identità non apre il file; con tutte e due sì (si provano tutte).
    let estranea = age::x25519::Identity::generate();
    assert!(decifra(&[&estranea], &cifrato).is_none());
    assert!(decifra(&[&estranea, &riletta], &cifrato).is_some());
}

#[test]
fn pq_cifra_e_decifra_un_mib_in_streaming() {
    let identita = age::pq::Identity::generate();
    let chiaro = un_mib();
    let cifrato = cifra(&identita.to_public(), &chiaro);

    let riga = identita.to_string();
    assert!(riga.expose_secret().starts_with("AGE-SECRET-KEY-PQ-1"));
    let riletta: age::pq::Identity = riga.expose_secret().parse().expect("identità");
    assert_eq!(decifra(&[&riletta], &cifrato).as_deref(), Some(&chiaro[..]));

    let estranea = age::pq::Identity::generate();
    assert!(decifra(&[&estranea], &cifrato).is_none());
}
