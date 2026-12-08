//! MongoDB di test: un'istanza vuota del pool persistente
//! (`packaging/dev/mongo-pool.sh`) o, senza pool, un container proprio.
//! Vedi il crate `yggdrasil-testkit`.

use yggdrasil_db::MongoContext;
use yggdrasil_testkit::MongoLease;

pub struct TestMongo {
    // Il modulo è condiviso anche dai binari di test separati (`[[test]]`),
    // che possono usare solo `uri` o solo `ctx`.
    #[allow(dead_code)]
    pub ctx: MongoContext,
    /// URI dell'istanza, per chi ha bisogno di un `mongodb::Client` o di
    /// passarla a un processo figlio.
    #[allow(dead_code)]
    pub uri: String,
    // Ultimo campo: il lucchetto dell'istanza si libera dopo la chiusura del
    // client (i campi si distruggono nell'ordine di dichiarazione).
    _lease: MongoLease,
}

pub async fn start() -> TestMongo {
    let lease = yggdrasil_testkit::mongo().await;
    let uri = lease.uri().to_owned();
    let ctx = MongoContext::connect(&uri)
        .await
        .expect("connessione al MongoDB di test");
    TestMongo {
        ctx,
        uri,
        _lease: lease,
    }
}

// Usata solo da end_to_end_auth (router in-process via `oneshot`).
#[allow(dead_code)]
pub fn test_cookie_key() -> axum_extra::extract::cookie::Key {
    axum_extra::extract::cookie::Key::generate()
}
