//! Prova del client contro un Asterisk vero, a mano (`#[ignore]`): serve un
//! Asterisk con il `manager.conf` del supervisore in ascolto su
//! `YGGDRASIL_AMI_TEST_ADDR` (per esempio `127.0.0.1:5038`), con utente e
//! password in `YGGDRASIL_AMI_TEST_USER` e `YGGDRASIL_AMI_TEST_PASSWORD`.
//!
//! ```text
//! YGGDRASIL_AMI_TEST_ADDR=127.0.0.1:5038 YGGDRASIL_AMI_TEST_USER=… \
//!   YGGDRASIL_AMI_TEST_PASSWORD=… cargo test -p yggdrasil-ami \
//!   --test real_asterisk -- --ignored
//! ```

use yggdrasil_ami::{AmiClient, AmiError};

fn env(name: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| panic!("{name} non impostata"))
}

#[tokio::test]
#[ignore = "richiede un Asterisk vero (vedi l'intestazione)"]
async fn astdb_roundtrip_on_a_real_asterisk() {
    let addr = env("YGGDRASIL_AMI_TEST_ADDR");
    let client = AmiClient::new(
        &addr,
        env("YGGDRASIL_AMI_TEST_USER"),
        env("YGGDRASIL_AMI_TEST_PASSWORD"),
    );
    let hotdesk = "ygg/trial/hotdesk";
    let at = "ygg/trial/at";

    assert_eq!(client.db_get_tree(hotdesk).await.unwrap(), vec![]);
    assert_eq!(client.db_get(hotdesk, "200").await.unwrap(), None);

    client.db_put(hotdesk, "200", "100").await.unwrap();
    client.db_put(hotdesk, "201", "101").await.unwrap();
    client.db_put(at, "100", "200").await.unwrap();
    client.db_put(at, "102", "valore con spazi").await.unwrap();

    assert_eq!(
        client.db_get(hotdesk, "200").await.unwrap(),
        Some("100".to_string())
    );
    assert_eq!(
        client.db_get(at, "102").await.unwrap(),
        Some("valore con spazi".to_string())
    );
    assert_eq!(
        client.db_get_tree(hotdesk).await.unwrap(),
        vec![
            ("200".to_string(), "100".to_string()),
            ("201".to_string(), "101".to_string()),
        ]
    );

    assert!(client.db_del(hotdesk, "200").await.unwrap());
    assert!(!client.db_del(hotdesk, "200").await.unwrap());
    assert_eq!(client.db_get(hotdesk, "200").await.unwrap(), None);
    assert_eq!(
        client.db_get_tree(hotdesk).await.unwrap(),
        vec![("201".to_string(), "101".to_string())]
    );

    for (family, key) in [(hotdesk, "201"), (at, "100"), (at, "102")] {
        assert!(client.db_del(family, key).await.unwrap());
    }
    assert_eq!(client.db_get_tree("ygg/trial").await.unwrap(), vec![]);

    let wrong = AmiClient::new(&addr, env("YGGDRASIL_AMI_TEST_USER"), "sbagliata");
    assert!(matches!(
        wrong.db_get(hotdesk, "200").await,
        Err(AmiError::Unauthorized)
    ));
}
