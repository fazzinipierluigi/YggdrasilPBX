//! Collezione `scripts` su un MongoDB del pool di test (spec degli script,
//! §13, §21): CRUD con `code_sha256` e `revision`, nome unico, limite di
//! 200 script, migrazione 2.

use mongodb::Database;
use mongodb::bson::oid::ObjectId;
use mongodb::bson::{Document, doc};
use yggdrasil_db::{MongoContext, TenantSlug, apply_pending, rollback_to};
use yggdrasil_heimdall::HEIMDALL_MIGRATIONS;
use yggdrasil_heimdall::limits::MAX_SCRIPTS_PER_TENANT;
use yggdrasil_heimdall::scripts::{
    SCRIPTS_COLLECTION, SCRIPTS_NAME_INDEX, ScriptDraft, ScriptsError, count_scripts,
    create_script, delete_script, find_script, find_script_by_name, list_script_heads,
    list_scripts, update_script, update_script_from,
};
use yggdrasil_wire::scripts::{CredentialGrant, CredentialMode, Language, NetworkGrant, Scheme};

struct Fixture {
    db: Database,
    // Dopo il client: il lucchetto dell'istanza si libera per ultimo.
    _ctx: MongoContext,
    _lease: yggdrasil_testkit::MongoLease,
}

async fn fixture() -> Fixture {
    let lease = yggdrasil_testkit::mongo().await;
    let ctx = MongoContext::connect(lease.uri()).await.unwrap();
    let db = ctx.tenant(&TenantSlug::parse("acme").unwrap());
    Fixture {
        db,
        _ctx: ctx,
        _lease: lease,
    }
}

async fn index_names(db: &Database) -> Vec<String> {
    db.collection::<Document>(SCRIPTS_COLLECTION)
        .list_index_names()
        .await
        .unwrap_or_default()
}

/// La migrazione 2 crea l'indice unico `name_1` (due script con lo stesso
/// nome non si scrivono); `down` lo toglie e si può ripetere.
#[tokio::test]
async fn migration_2_up_down() {
    let fixture = fixture().await;
    let db = &fixture.db;
    let applied = apply_pending(db, &HEIMDALL_MIGRATIONS).await.unwrap();
    assert_eq!(applied, vec![1, 2]);
    assert!(
        index_names(db)
            .await
            .contains(&SCRIPTS_NAME_INDEX.to_string())
    );

    let scripts = db.collection::<Document>(SCRIPTS_COLLECTION);
    scripts.insert_one(doc! { "name": "crm" }).await.unwrap();
    assert!(scripts.insert_one(doc! { "name": "crm" }).await.is_err());

    rollback_to(db, &HEIMDALL_MIGRATIONS, 1).await.unwrap();
    assert!(
        !index_names(db)
            .await
            .contains(&SCRIPTS_NAME_INDEX.to_string())
    );
    scripts.insert_one(doc! { "name": "crm" }).await.unwrap();
    scripts.delete_many(doc! {}).await.unwrap();

    rollback_to(db, &HEIMDALL_MIGRATIONS, 1).await.unwrap();
    assert_eq!(
        apply_pending(db, &HEIMDALL_MIGRATIONS).await.unwrap(),
        vec![2]
    );
    assert!(
        index_names(db)
            .await
            .contains(&SCRIPTS_NAME_INDEX.to_string())
    );
}

async fn migrated() -> Fixture {
    let fixture = fixture().await;
    apply_pending(&fixture.db, &HEIMDALL_MIGRATIONS)
        .await
        .unwrap();
    fixture
}

fn draft(name: &str, code: &str) -> ScriptDraft {
    ScriptDraft {
        name: name.into(),
        description: String::new(),
        language: Language::Javascript,
        code: code.into(),
        network: vec![],
        credentials: vec![],
        exec: vec![],
        databases: vec![],
        unchecked: false,
    }
}

/// SHA-256 di `abc` (FIPS 180-2, esempio B.1) e di `abcd`.
const SHA_ABC: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
const SHA_ABCD: &str = "88d4266fd4e6338d13b845fcf289579d209c897823b9217da3e161936f031589";

/// Creazione con revisione 1 e impronta dei byte esatti; la revisione sale
/// solo quando cambia `code`; cancellazione.
#[tokio::test]
async fn crud_revision_and_sha() {
    let fixture = migrated().await;
    let db = &fixture.db;
    let created = create_script(db, &draft("crm", "abc"), "mario")
        .await
        .unwrap();
    assert_eq!(created.revision, 1);
    assert_eq!(created.code_sha256, SHA_ABC);
    assert_eq!(created.updated_by, "mario");
    assert_eq!(created.created_at, created.updated_at);
    assert_eq!(
        find_script(db, &created.id).await.unwrap(),
        Some(created.clone())
    );

    // descrizione e permessi: stessa revisione, stessa impronta
    let mut change = draft("crm", "abc");
    change.description = "CRM dei clienti".into();
    change.network = vec![NetworkGrant {
        host: "crm.example.com".into(),
        scheme: Scheme::Https,
        port: None,
    }];
    let updated = update_script(db, &created.id, &change, "luigi")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(updated.revision, 1);
    assert_eq!(updated.code_sha256, SHA_ABC);
    assert_eq!(updated.description, "CRM dei clienti");
    assert_eq!(updated.network.len(), 1);
    assert_eq!(updated.updated_by, "luigi");
    assert_eq!(updated.created_at, created.created_at);

    // il codice cambia: revisione 2, impronta nuova; poi un cambio di soli
    // a capo finali è un cambio di codice (byte esatti)
    change.code = "abcd".into();
    let updated = update_script(db, &created.id, &change, "luigi")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(updated.revision, 2);
    assert_eq!(updated.code_sha256, SHA_ABCD);
    change.code = "abcd\n".into();
    let updated = update_script(db, &created.id, &change, "luigi")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(updated.revision, 3);
    assert_ne!(updated.code_sha256, SHA_ABCD);
    assert_eq!(find_script(db, &created.id).await.unwrap(), Some(updated));

    // uno script che non c'è
    assert_eq!(
        update_script(db, &ObjectId::new(), &change, "luigi")
            .await
            .unwrap(),
        None
    );
    assert!(delete_script(db, &created.id).await.unwrap());
    assert!(!delete_script(db, &created.id).await.unwrap());
    assert_eq!(find_script(db, &created.id).await.unwrap(), None);
}

/// Il nome è unico nel tenant e si può cambiare (i passi citano l'`id`).
/// Le teste senza `code`, per nome, con il filtro dato.
#[tokio::test]
async fn heads_without_code_filtered() {
    let fixture = migrated().await;
    let db = &fixture.db;
    let mut with_secret = draft("zeta", "codice segreto");
    with_secret.credentials = vec![CredentialGrant {
        name: "crm".into(),
        secret_id: "s1".into(),
        mode: CredentialMode::Bearer,
        hosts: vec![],
    }];
    let zeta = create_script(db, &with_secret, "mario").await.unwrap();
    create_script(db, &draft("alfa", "altro"), "mario")
        .await
        .unwrap();
    let names: Vec<String> = list_script_heads(db, doc! {})
        .await
        .unwrap()
        .into_iter()
        .map(|head| head.name)
        .collect();
    assert_eq!(names, ["alfa", "zeta"]);
    let cited = list_script_heads(db, doc! { "credentials.secret_id": "s1" })
        .await
        .unwrap();
    assert_eq!(cited.len(), 1);
    assert_eq!(cited[0].id, zeta.id);
    assert_eq!(cited[0].revision, 1);
    assert_eq!(cited[0].credentials, with_secret.credentials);
    assert!(!format!("{:?}", cited[0]).contains("segreto"));
}

#[tokio::test]
async fn name_unique_and_renamable() {
    let fixture = migrated().await;
    let db = &fixture.db;
    let crm = create_script(db, &draft("crm", "a"), "mario")
        .await
        .unwrap();
    assert!(matches!(
        create_script(db, &draft("crm", "b"), "mario").await,
        Err(ScriptsError::NameTaken)
    ));
    let other = create_script(db, &draft("bozza", "b"), "mario")
        .await
        .unwrap();
    assert!(matches!(
        update_script(db, &other.id, &draft("crm", "b"), "mario").await,
        Err(ScriptsError::NameTaken)
    ));
    let renamed = update_script(db, &other.id, &draft("erp", "b"), "mario")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(renamed.id, other.id);
    assert_eq!(renamed.revision, 1);
    assert_eq!(find_script_by_name(db, "bozza").await.unwrap(), None);
    assert_eq!(
        find_script_by_name(db, "erp").await.unwrap().map(|s| s.id),
        Some(other.id)
    );
    let names: Vec<String> = list_scripts(db)
        .await
        .unwrap()
        .into_iter()
        .map(|s| s.name)
        .collect();
    assert_eq!(names, ["crm", "erp"]);
    assert_eq!(count_scripts(db).await.unwrap(), 2);
    // `Debug` dell'errore e dello script senza codice
    assert!(!format!("{crm:?}").contains("\"a\""));
}

/// Al più 200 script per tenant: il 201° è `Limit`.
#[tokio::test]
async fn limit_200() {
    let fixture = migrated().await;
    let db = &fixture.db;
    for index in 0..MAX_SCRIPTS_PER_TENANT {
        create_script(db, &draft(&format!("s{index}"), "x"), "mario")
            .await
            .unwrap();
    }
    assert_eq!(
        count_scripts(db).await.unwrap(),
        MAX_SCRIPTS_PER_TENANT as u64
    );
    assert!(matches!(
        create_script(db, &draft("oltre", "x"), "mario").await,
        Err(ScriptsError::Limit)
    ));
    assert_eq!(
        count_scripts(db).await.unwrap(),
        MAX_SCRIPTS_PER_TENANT as u64
    );
}

/// Due modifiche dalla stessa lettura: la seconda non vale (`Modified`),
/// quindi due codici diversi non hanno mai la stessa revisione.
#[tokio::test]
async fn stale_update_is_modified() {
    let fixture = migrated().await;
    let db = &fixture.db;
    let read = create_script(db, &draft("crm", "abc"), "mario")
        .await
        .unwrap();
    let first = update_script_from(db, &read, &draft("crm", "abcd"), "mario")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(first.revision, 2);
    assert!(matches!(
        update_script_from(db, &read, &draft("crm", "abcde"), "luigi").await,
        Err(ScriptsError::Modified)
    ));
    assert_eq!(
        find_script(db, &read.id).await.unwrap(),
        Some(first.clone())
    );
    // Anche un cambio senza codice parte dall'ultima lettura.
    let mut renamed = draft("erp", "abcd");
    renamed.description = "x".into();
    assert!(matches!(
        update_script_from(db, &read, &renamed, "luigi").await,
        Err(ScriptsError::Modified)
    ));
    let again = update_script_from(db, &first, &renamed, "luigi")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(again.revision, 2);
    assert!(delete_script(db, &read.id).await.unwrap());
    assert_eq!(
        update_script_from(db, &again, &renamed, "luigi")
            .await
            .unwrap(),
        None
    );
}
