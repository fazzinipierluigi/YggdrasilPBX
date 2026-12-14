//! Nomi dei context del dialplan dei tenant: codifica e decodifica in un
//! posto solo.
//!
//! Le forme generate sono `tenant-{slug}`, `tenant-{slug}-{tipo}_{nome}`
//! (`tenant-{slug}-sys_dleg`, `tenant-{slug}-rg_vendite`, …),
//! `tenant-{slug}-cnam` e `from-trunk-{slug}-{trunk}`. Lo slug può contenere
//! `-` ma non `_`; gli identificatori possono contenere `_` ma non `-`
//! (vedi `config_gen`). Un nome più lungo di [`MAX_CONTEXT_LEN`] diventa,
//! con [`context_name`], i suoi primi caratteri, `-` e 20 cifre esadecimali:
//! la decodifica toglie il suffisso e legge il pezzo prima, che contiene
//! ancora il tenant e il tipo (il nome può restare troncato).

/// Prefisso dei context di un tenant.
pub const TENANT_PREFIX: &str = "tenant-";
/// Prefisso dei context dei trunk in entrata.
pub const TRUNK_PREFIX: &str = "from-trunk-";

/// Lunghezza massima del nome di un context: Asterisk tronca i nomi più
/// lunghi (`AST_MAX_CONTEXT`), e due nomi con lo stesso inizio finirebbero
/// nello stesso context.
pub const MAX_CONTEXT_LEN: usize = 79;
/// Cifre esadecimali (di SHA-1) del suffisso dei nomi accorciati.
pub const CONTEXT_HASH_LEN: usize = 20;

/// `app` del context della gamba del server.
pub const DIAL_LEG_APP: &str = "sys_dleg";
/// `app` del context dello squillo del click-to-call.
pub const C2C_RING_APP: &str = "sys_c2cring";

/// Context `tenant-{slug}-sys_dleg` della gamba del server (spec §7.2).
pub fn dial_leg_context(slug: &str) -> String {
    format!("tenant-{slug}-{DIAL_LEG_APP}")
}

/// Context `tenant-{slug}-sys_c2cring` dello squillo del click-to-call
/// (exten = numero dell'interno), uno per tenant (spec §6.2).
pub fn c2c_ring_context(slug: &str) -> String {
    format!("tenant-{slug}-{C2C_RING_APP}")
}

/// Il nome del context, oppure, se supera [`MAX_CONTEXT_LEN`], i suoi primi
/// caratteri, `-` e un suffisso deterministico (SHA-1 del nome intero). I
/// primi 58 caratteri comprendono sempre `tenant-{slug}-sch_`, `…-in_` o
/// `from-trunk-{slug}-` (slug di al più 32 caratteri): il tenant e il tipo
/// restano nel nome. Un nome non accorciato non ha `-` dopo il tipo (gli
/// identificatori non lo ammettono), quindi un nome accorciato non coincide
/// mai con uno intero; due nomi accorciati diversi differiscono nel
/// suffisso, salvo una collisione di SHA-1 su 80 bit.
pub fn context_name(name: String) -> String {
    if name.len() <= MAX_CONTEXT_LEN {
        return name;
    }
    hashed_name(&name)
}

/// I primi caratteri di `name`, `-` e 20 cifre esadecimali dello SHA-1 di
/// `name`: [`MAX_CONTEXT_LEN`] caratteri in tutto.
pub(crate) fn hashed_name(name: &str) -> String {
    use sha1::{Digest, Sha1};
    let hash: String = Sha1::digest(name.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>()
        .chars()
        .take(CONTEXT_HASH_LEN)
        .collect();
    let prefix: String = name
        .chars()
        .take(MAX_CONTEXT_LEN - CONTEXT_HASH_LEN - 1)
        .collect();
    format!("{prefix}-{hash}")
}

/// Tenant di un context.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TenantRef<'a> {
    pub slug: &'a str,
}

/// Forma di un context decodificato.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContextKind<'a> {
    /// `tenant-{slug}`: il context degli interni del tenant.
    Tenant { slug: &'a str },
    /// `tenant-{slug}-{app}`: `app` è `{tipo}_{nome}` (`sys_dleg`,
    /// `rg_vendite`, `mob_101`, …) oppure `cnam`. Con `hashed` il nome è
    /// accorciato: `app` può essere troncato.
    App {
        slug: &'a str,
        app: &'a str,
        hashed: bool,
    },
    /// `from-trunk-{slug}-{trunk}`; con `hashed` il trunk può essere
    /// troncato.
    Trunk {
        slug: &'a str,
        trunk: &'a str,
        hashed: bool,
    },
}

impl<'a> ContextKind<'a> {
    /// Slug del tenant del context.
    pub fn slug(&self) -> &'a str {
        match *self {
            ContextKind::Tenant { slug }
            | ContextKind::App { slug, .. }
            | ContextKind::Trunk { slug, .. } => slug,
        }
    }

    /// `app` di un context `tenant-{slug}-{app}`, altrimenti `None`.
    pub fn app(&self) -> Option<&'a str> {
        match *self {
            ContextKind::App { app, .. } => Some(app),
            _ => None,
        }
    }
}

/// Tenant del context, se è uno dei context generati per un tenant.
pub fn tenant_of(context: &str) -> Option<TenantRef<'_>> {
    parse(context).map(|kind| TenantRef { slug: kind.slug() })
}

/// Decodifica un nome di context generato, anche accorciato con l'hash;
/// `None` per ogni altro nome.
pub fn parse(context: &str) -> Option<ContextKind<'_>> {
    if let Some(rest) = context.strip_prefix(TRUNK_PREFIX) {
        let (rest, hashed) = match strip_hash(rest) {
            Some(head) => (head, true),
            None => (rest, false),
        };
        let (slug, trunk) = rest.rsplit_once('-')?;
        return (!slug.is_empty() && !trunk.is_empty()).then_some(ContextKind::Trunk {
            slug,
            trunk,
            hashed,
        });
    }
    let rest = context.strip_prefix(TENANT_PREFIX)?;
    if let Some(head) = strip_hash(rest)
        && let Some((slug, app)) = split_app(head)
    {
        return Some(ContextKind::App {
            slug,
            app,
            hashed: true,
        });
    }
    if let Some((slug, app)) = split_app(rest) {
        return Some(ContextKind::App {
            slug,
            app,
            hashed: false,
        });
    }
    let valid =
        !rest.is_empty() && !rest.starts_with('-') && !rest.ends_with('-') && !rest.contains('_');
    valid.then_some(ContextKind::Tenant { slug: rest })
}

/// `{testa}-{20 cifre esadecimali}` → `testa`.
fn strip_hash(name: &str) -> Option<&str> {
    let (head, last) = name.rsplit_once('-')?;
    (last.len() == CONTEXT_HASH_LEN && last.bytes().all(|byte| byte.is_ascii_hexdigit()))
        .then_some(head)
}

/// `{slug}-{tipo}_{nome}` → (`slug`, `{tipo}_{nome}`), e `{slug}-cnam`. Lo
/// slug non contiene `_`: il primo `_` è quello del tipo.
fn split_app(rest: &str) -> Option<(&str, &str)> {
    let split = match rest.find('_') {
        Some(underscore) => rest[..underscore]
            .rfind('-')
            .map(|dash| (&rest[..dash], &rest[dash + 1..])),
        None => rest.strip_suffix("-cnam").map(|slug| (slug, "cnam")),
    };
    split.filter(|(slug, app)| !slug.is_empty() && !app.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Un nome di `n` caratteri per un identificatore.
    fn long(n: usize) -> String {
        "n".repeat(n)
    }

    /// Ogni generatore, con un nome corto e con uno lungo (accorciato con
    /// l'hash), si decodifica nel tenant e nel tipo da cui è nato.
    #[test]
    fn round_trip() {
        for slug in ["acme", "acme-due", "a234567890123456789012345678901b"] {
            assert_eq!(
                parse(&dial_leg_context(slug)),
                Some(ContextKind::App {
                    slug,
                    app: "sys_dleg",
                    hashed: false
                })
            );
            assert_eq!(
                parse(&c2c_ring_context(slug)),
                Some(ContextKind::App {
                    slug,
                    app: "sys_c2cring",
                    hashed: false
                })
            );
            assert_eq!(
                parse(&context_name(format!("tenant-{slug}"))),
                Some(ContextKind::Tenant { slug })
            );
            assert_eq!(
                parse(&format!("tenant-{slug}-cnam")),
                Some(ContextKind::App {
                    slug,
                    app: "cnam",
                    hashed: false
                })
            );
            for kind in ["rg", "fm", "sch", "in", "ivr", "q", "sys_cmd", "mob"] {
                let short = context_name(format!("tenant-{slug}-{kind}_m_1"));
                assert_eq!(
                    parse(&short),
                    Some(ContextKind::App {
                        slug,
                        app: &format!("{kind}_m_1"),
                        hashed: false
                    }),
                    "{short}"
                );
                assert_eq!(tenant_of(&short), Some(TenantRef { slug }));

                let name = format!("tenant-{slug}-{kind}_{}", long(70));
                let shortened = context_name(name.clone());
                assert_eq!(shortened.len(), MAX_CONTEXT_LEN, "{shortened}");
                let parsed = parse(&shortened);
                assert!(
                    matches!(
                        parsed,
                        Some(ContextKind::App { slug: s, app, hashed: true })
                            if s == slug && app.starts_with(&format!("{kind}_n")) && name.contains(app)
                    ),
                    "{shortened}: {parsed:?}"
                );
                assert_eq!(tenant_of(&shortened), Some(TenantRef { slug }));
            }

            let trunk = context_name(format!("from-trunk-{slug}-voip_1"));
            assert_eq!(
                parse(&trunk),
                Some(ContextKind::Trunk {
                    slug,
                    trunk: "voip_1",
                    hashed: false
                })
            );
            let shortened = context_name(format!("from-trunk-{slug}-{}", long(70)));
            assert_eq!(shortened.len(), MAX_CONTEXT_LEN);
            assert!(matches!(
                parse(&shortened),
                Some(ContextKind::Trunk { slug: parsed, hashed: true, .. }) if parsed == slug
            ));
        }
    }

    #[test]
    fn foreign_names_are_not_contexts() {
        for name in [
            "",
            "tenant-",
            "default",
            "from-trunk-",
            "from-trunk-acme",
            "tenant--rg_x",
            "tenant-acme-",
        ] {
            assert_eq!(parse(name), None, "{name}");
        }
        // Lo slug con `-` resta intero: `acme-due` non è un context di `acme`.
        assert_eq!(
            tenant_of("tenant-acme-due"),
            Some(TenantRef { slug: "acme-due" })
        );
    }
}
