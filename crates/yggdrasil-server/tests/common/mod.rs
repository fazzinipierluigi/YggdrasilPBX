use testcontainers_modules::{
    mongo::Mongo,
    testcontainers::{ContainerAsync, runners::AsyncRunner},
};
use yggdrasil_db::MongoContext;

pub struct TestMongo {
    _container: ContainerAsync<Mongo>,
    // Ogni file in tests/ è compilato come binario separato con la sua
    // copia di questo modulo condiviso: un campo/funzione usato da alcuni
    // binari (es. end_to_end_auth.rs legge `ctx`, logging_sighup.rs legge
    // solo `uri`) e non da altri genererebbe altrimenti un falso positivo
    // di dead_code in quei binari che non lo toccano — da qui gli allow
    // espliciti invece di sopprimere il lint per l'intero modulo.
    #[allow(dead_code)]
    pub ctx: MongoContext,
    #[allow(dead_code)]
    pub uri: String,
}

pub async fn start() -> TestMongo {
    let container = Mongo::default()
        .start()
        .await
        .expect("avvio container MongoDB per i test");
    let host = container
        .get_host()
        .await
        .expect("host del container MongoDB");
    let port = container
        .get_host_port_ipv4(27017)
        .await
        .expect("porta del container MongoDB");
    let uri = format!("mongodb://{host}:{port}/");
    let ctx = MongoContext::connect(&uri)
        .await
        .expect("connessione al MongoDB di test");

    TestMongo {
        _container: container,
        ctx,
        uri,
    }
}

// Usata solo dal test end_to_end_auth.rs (router in-process via `oneshot`);
// gli altri binari di test in questo modulo condiviso non la chiamano, da
// qui l'allow esplicito (vedi il commento su `TestMongo`).
#[allow(dead_code)]
pub fn test_cookie_key() -> axum_extra::extract::cookie::Key {
    axum_extra::extract::cookie::Key::generate()
}
