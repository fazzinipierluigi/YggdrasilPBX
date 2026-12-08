use crate::common;

use std::time::{Duration, Instant};
use yggdrasil_db::MongoContext;

#[tokio::test]
async fn ping_succeeds_against_a_running_mongo() {
    let mongo = common::start().await;

    mongo
        .ctx
        .ping(Duration::from_secs(5))
        .await
        .expect("il ping deve riuscire con MongoDB raggiungibile");
}

#[tokio::test]
async fn ping_fails_within_the_timeout_against_a_closed_port() {
    // Il driver si collega solo alla prima operazione: la connect riesce.
    let ctx = MongoContext::connect("mongodb://127.0.0.1:1/")
        .await
        .expect("la creazione del client non contatta il server");

    let started = Instant::now();
    let outcome = ctx.ping(Duration::from_secs(1)).await;

    assert!(
        outcome.is_err(),
        "il ping verso una porta chiusa deve fallire"
    );
    assert!(
        started.elapsed() < Duration::from_secs(3),
        "il ping deve fallire entro 3 s (impiegato {:?})",
        started.elapsed()
    );
}
