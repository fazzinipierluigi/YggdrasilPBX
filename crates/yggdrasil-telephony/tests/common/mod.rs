use testcontainers_modules::{
    mongo::Mongo,
    testcontainers::{ContainerAsync, runners::AsyncRunner},
};
use yggdrasil_db::MongoContext;

pub struct TestMongo {
    _container: ContainerAsync<Mongo>,
    pub ctx: MongoContext,
    /// URI del container, per chi ha bisogno di un `mongodb::Client`.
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
