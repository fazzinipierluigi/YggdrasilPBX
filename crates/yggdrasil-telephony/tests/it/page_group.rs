//! Gruppi di paging (Fase 2 pezzo 4, Task 4).

use crate::common;

use mongodb::Database;
use yggdrasil_db::{TenantSlug, apply_pending};
use yggdrasil_telephony::TELEPHONY_MIGRATIONS;
use yggdrasil_telephony::TelephonyError;
use yggdrasil_telephony::class_of_service::{create_class_of_service, delete_class_of_service};
use yggdrasil_telephony::extension::{create_extension, delete_extension};
use yggdrasil_telephony::page_group::{
    AutoAnswer, PageGroup, PageMode, create_page_group, delete_page_group, find_page_group,
    list_page_groups, update_page_group, validate_page_group,
};
use yggdrasil_telephony::references::{Ref, number_taken};

async fn tenant(mongo: &common::TestMongo) -> Database {
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());
    apply_pending(&db, &TELEPHONY_MIGRATIONS).await.unwrap();
    db
}

fn group(members: &[&str]) -> PageGroup {
    PageGroup::new(
        "magazzino",
        "600",
        members.iter().map(ToString::to_string).collect(),
    )
}

#[test]
fn auto_answer_headers_match_each_method() {
    let call_info = ("Call-Info", "answer-after=0");
    let auto_answer = ("Alert-Info", "auto answer");
    assert_eq!(AutoAnswer::Auto.headers(), vec![call_info, auto_answer]);
    assert_eq!(AutoAnswer::CallInfo.headers(), vec![call_info]);
    assert_eq!(AutoAnswer::AlertInfo.headers(), vec![auto_answer]);
    assert_eq!(
        AutoAnswer::Intercom.headers(),
        vec![("Alert-Info", "intercom")]
    );
    assert!(AutoAnswer::None.headers().is_empty());
}

#[test]
fn page_group_validation() {
    let ok = group(&["100", "101"]);
    assert_eq!(ok.mode, PageMode::OneWay);
    assert_eq!(ok.auto_answer, AutoAnswer::Auto);
    assert_eq!(ok.max_seconds, 120);
    assert!(ok.skip_busy);
    validate_page_group(&ok).unwrap();

    // Nessun membro, troppi membri, membro ripetuto o non valido.
    assert!(validate_page_group(&group(&[])).is_err());
    let many: Vec<String> = (0..101).map(|n| format!("1{n:03}")).collect();
    let refs: Vec<&str> = many.iter().map(String::as_str).collect();
    assert!(validate_page_group(&group(&refs)).is_err());
    assert!(validate_page_group(&group(&["100", "100"])).is_err());
    assert!(validate_page_group(&group(&["10 0"])).is_err());
    // Durata massima fuori limite, in entrambi i sensi.
    for seconds in [0, 9, 3601, u32::MAX] {
        let mut bad = group(&["100"]);
        bad.max_seconds = seconds;
        assert!(validate_page_group(&bad).is_err(), "{seconds}");
    }
    // Classe ripetuta o con nome non valido.
    let mut bad = group(&["100"]);
    bad.allowed_classes = vec!["a".to_string(), "a".to_string()];
    assert!(validate_page_group(&bad).is_err());
    let mut bad = group(&["100"]);
    bad.allowed_classes = vec!["a b".to_string()];
    assert!(validate_page_group(&bad).is_err());
}

#[tokio::test]
async fn page_group_uses_the_number_space() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    create_extension(&db, "100", "Mario", "acme").await.unwrap();
    create_extension(&db, "101", "Luigi", "acme").await.unwrap();

    // Membro inesistente.
    assert!(matches!(
        create_page_group(&db, &group(&["100", "999"])).await,
        Err(TelephonyError::NotFound(_))
    ));
    let created = create_page_group(&db, &group(&["100", "101"]))
        .await
        .unwrap();
    assert_eq!(
        number_taken(&db, "600").await.unwrap(),
        Some(Ref::PageGroup("magazzino".to_string()))
    );
    // Il numero non si dà più a un interno, né a un altro gruppo.
    assert!(matches!(
        create_extension(&db, "600", "Luigi", "acme").await,
        Err(TelephonyError::AlreadyExists)
    ));
    let mut other = group(&["100"]);
    other.name = "altro".to_string();
    assert!(matches!(
        create_page_group(&db, &other).await,
        Err(TelephonyError::AlreadyExists)
    ));
    // Nemmeno il nome si ripete.
    other.number = "601".to_string();
    other.name = "magazzino".to_string();
    assert!(matches!(
        create_page_group(&db, &other).await,
        Err(TelephonyError::AlreadyExists)
    ));
    // Un numero già di un interno è rifiutato.
    other.name = "altro".to_string();
    other.number = "100".to_string();
    assert!(matches!(
        create_page_group(&db, &other).await,
        Err(TelephonyError::AlreadyExists)
    ));

    // Lettura, elenco e aggiornamento senza scontrarsi con sé stesso.
    assert_eq!(
        find_page_group(&db, "magazzino").await.unwrap(),
        Some(created.clone())
    );
    assert_eq!(list_page_groups(&db).await.unwrap(), vec![created.clone()]);
    let mut changed = created.clone();
    changed.mode = PageMode::TwoWay;
    changed.members = vec!["101".to_string()];
    assert!(update_page_group(&db, &changed).await.unwrap());
    assert_eq!(
        find_page_group(&db, "magazzino")
            .await
            .unwrap()
            .unwrap()
            .mode,
        PageMode::TwoWay
    );
    changed.name = "inesistente".to_string();
    changed.number = "602".to_string();
    assert!(!update_page_group(&db, &changed).await.unwrap());

    // Un membro cancellato non blocca (come i ring group).
    assert!(delete_extension(&db, "101").await.unwrap());
    assert!(delete_page_group(&db, "magazzino").await.unwrap());
    assert!(!delete_page_group(&db, "magazzino").await.unwrap());
    assert_eq!(number_taken(&db, "600").await.unwrap(), None);
}

#[tokio::test]
async fn allowed_classes_must_exist_and_block_class_deletion() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    create_extension(&db, "100", "Mario", "acme").await.unwrap();
    let mut with_class = group(&["100"]);
    with_class.allowed_classes = vec!["ufficio".to_string()];
    assert!(matches!(
        create_page_group(&db, &with_class).await,
        Err(TelephonyError::NotFound(_))
    ));
    create_class_of_service(&db, "ufficio", None, &[])
        .await
        .unwrap();
    create_page_group(&db, &with_class).await.unwrap();
    match delete_class_of_service(&db, "ufficio").await {
        Err(TelephonyError::InUse(users)) => {
            assert_eq!(users, vec!["page_group magazzino".to_string()]);
        }
        other => panic!("atteso InUse, trovato {other:?}"),
    }
}
