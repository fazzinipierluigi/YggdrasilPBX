//! Eventi in tempo reale (Fase 4, pezzo 3): un modello unico (busta e
//! catalogo, gli stessi dei webhook del pezzo 9) per il ciclo di vita delle
//! chiamate e lo stato degli interni, distribuito dal bus
//! ([`EventBus`]) alle connessioni WebSocket della v1.
//!
//! Nessun log di questo modulo riporta numeri o nomi: solo id dei canali,
//! `linkedid`, slug e codici.

pub mod bus;
pub mod calls;
pub mod catalog;
pub mod extensions;
pub mod model;
pub mod pipeline;
pub mod presence;
pub mod resolve;
pub mod ws;

pub use bus::EventBus;

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    /// Divisioni all'ultimo `-` ammesse fuori dalle funzioni di
    /// `yggdrasil_ari::calls`: (file sotto `yggdrasil-server/src`, funzione,
    /// motivo). Nessuna divide un nome di canale o di endpoint.
    const EXCEPTIONS: &[(&str, &str, &str)] = &[
        ("events/ws.rs", "seq_of", "id di un evento `<boot>-<seq>`"),
        (
            "cdr/collector.rs",
            "page_caller_key",
            "id di un telefono del paging `ygg-pm-{canale}-{n}`",
        ),
        (
            "cdr/collector.rs",
            "local_app_context",
            "context di un canale `Local`",
        ),
        (
            "cdr/collector.rs",
            "server_leg_slug",
            "context di un canale `Local`",
        ),
        (
            "cdr/collector.rs",
            "mobile_owner",
            "context di un canale `Local`",
        ),
        (
            "cdr/writer.rs",
            "c2c_tenant_of",
            "context di un canale `Local`",
        ),
    ];

    /// Funzioni di `yggdrasil-ari/src/calls.rs` che dividono canali ed
    /// endpoint (`split_endpoint` è l'aiuto comune di `tenant_of`,
    /// `endpoint_identifier` e `identifier_of`).
    const ARI_PARSERS: &[&str] = &["tenant_of", "split_endpoint", "endpoint_of"];

    fn sources(dir: &Path, out: &mut Vec<PathBuf>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                sources(&path, out);
            } else if path.extension().is_some_and(|e| e == "rs") {
                out.push(path);
            }
        }
    }

    /// Nome della funzione che contiene la riga `index`: l'ultima riga
    /// `fn nome(` (o `fn nome<`) che la precede.
    fn enclosing_fn(lines: &[&str], index: usize) -> String {
        lines[..=index]
            .iter()
            .rev()
            .find_map(|line| {
                let (_, rest) = line.split_once("fn ")?;
                let name: String = rest
                    .chars()
                    .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                    .collect();
                (!name.is_empty() && rest[name.len()..].starts_with(['(', '<'])).then_some(name)
            })
            .unwrap_or_default()
    }

    /// Spec 12 §10.2: ogni divisione all'ultimo `-` nei sorgenti del server e
    /// di `yggdrasil-ari` sta nelle funzioni di `yggdrasil_ari::calls` (da cui
    /// passa `device_of`) o nell'elenco delle eccezioni, con il motivo. Un
    /// parser nuovo dei nomi di canale fa fallire il test con l'elenco: un
    /// canale `PJSIP/acme-166.web-…` non deve mai diventare l'interno
    /// `166.web`.
    #[test]
    fn channel_parsers_inventory() {
        let needle = format!("rsplit_once({:?})", '-');
        let server = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let ari = Path::new(env!("CARGO_MANIFEST_DIR")).join("../yggdrasil-ari/src");
        let mut unexpected = Vec::new();
        let mut used = Vec::new();
        for (root, is_ari) in [(&server, false), (&ari, true)] {
            let mut files = Vec::new();
            sources(root, &mut files);
            files.sort();
            for path in files {
                let relative = path
                    .strip_prefix(root)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/");
                let text = std::fs::read_to_string(&path).unwrap();
                let lines: Vec<&str> = text.lines().collect();
                for (index, line) in lines.iter().enumerate() {
                    if !line.contains(&needle) || line.trim_start().starts_with("//") {
                        continue;
                    }
                    let function = enclosing_fn(&lines, index);
                    let allowed = if is_ari {
                        relative == "calls.rs" && ARI_PARSERS.contains(&function.as_str())
                    } else {
                        let found = EXCEPTIONS
                            .iter()
                            .find(|(file, name, _)| *file == relative && *name == function);
                        if let Some(exception) = found {
                            used.push(*exception);
                        }
                        found.is_some()
                    };
                    if !allowed {
                        let crate_name = if is_ari {
                            "yggdrasil-ari"
                        } else {
                            "yggdrasil-server"
                        };
                        unexpected.push(format!(
                            "{crate_name}/src/{relative}:{} ({function})",
                            index + 1
                        ));
                    }
                }
            }
        }
        assert!(
            unexpected.is_empty(),
            "divisioni all'ultimo `-` fuori da yggdrasil_ari::calls (passare da \
             endpoint_of/identifier_of/endpoint_identifier e device_of, o aggiungere \
             un'eccezione con il motivo): {unexpected:#?}"
        );
        // Ogni eccezione serve ancora.
        for exception in EXCEPTIONS {
            assert!(used.contains(exception), "eccezione inutile: {exception:?}");
        }
    }
}
