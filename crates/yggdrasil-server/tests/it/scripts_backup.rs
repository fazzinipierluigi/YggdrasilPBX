//! Backup e ripristino degli script: `scripts` incluso (configurazione del
//! tenant, codice e permessi), `flow_runs` escluso (dati di esercizio).

use yggdrasil_server::backup::catalog::{Classification, DbKind, classify};

#[test]
fn scripts_backed_up() {
    for name in [yggdrasil_heimdall::scripts::SCRIPTS_COLLECTION, "scripts"] {
        assert_eq!(
            classify(DbKind::Tenant, name),
            Classification::Included,
            "{name}"
        );
    }
    assert_eq!(
        classify(DbKind::Control, "scripts"),
        Classification::Unknown
    );
}
