//! Servizio dei ruoli del tenant (Fase 4, pezzo 1, Task 2) con MongoDB:
//! regole di concessione di spec §6.2 e campi di §8 sulle firme di
//! `services::roles`.

use crate::users_service::{actor, add_role, add_user, fixture, platform};

use yggdrasil_acl::Role;
use yggdrasil_acl::{GrantEntry, Level, Module};
use yggdrasil_server::services::ServiceError;
use yggdrasil_server::services::roles::{self, NewRole, RolePatch};
use yggdrasil_server::services::users::PageRequest;

fn grant(module: Module, level: Level) -> GrantEntry {
    GrantEntry { module, level }
}

fn new_role(slug: &str, grants: Vec<GrantEntry>) -> NewRole {
    NewRole {
        slug: slug.to_string(),
        name: format!("Nome {slug}"),
        description: None,
        priority: None,
        grants,
    }
}

#[tokio::test]
async fn create_role_above_own_is_forbidden() {
    let fx = fixture().await;
    let admin = add_user(&fx, "admin", &["tenant-admin"]).await;
    let admin = actor(&fx, &admin).await;
    assert_eq!(
        roles::create_role(
            &fx.state,
            &fx.tenant,
            &admin,
            new_role("privacy", vec![grant(Module::PersonalData, Level::Lettura)]),
        )
        .await,
        Err(ServiceError::Forbidden)
    );
    assert_eq!(
        roles::get_role(&fx.state, &fx.tenant, "privacy").await,
        Err(ServiceError::NotFound)
    );
    // La piattaforma non crea ruoli del tenant.
    assert_eq!(
        roles::create_role(
            &fx.state,
            &fx.tenant,
            &platform(),
            new_role("centralino", vec![]),
        )
        .await,
        Err(ServiceError::Forbidden)
    );
    let view = roles::create_role(
        &fx.state,
        &fx.tenant,
        &admin,
        new_role(
            "centralino",
            vec![
                grant(Module::Extensions, Level::Lettura),
                grant(Module::PersonalData, Level::Nessuno),
            ],
        ),
    )
    .await
    .unwrap();
    assert_eq!(view.priority, 10);
    assert!(!view.is_system);
    assert_eq!(view.users, 0);
    assert_eq!(view.grants.len(), Module::ALL.len());
    assert_eq!(
        view.grants.iter().map(|g| g.module).collect::<Vec<_>>(),
        Module::ALL.to_vec()
    );
    assert!(
        view.grants
            .contains(&grant(Module::Extensions, Level::Lettura))
    );
    assert!(view.grants.contains(&grant(Module::Users, Level::Nessuno)));
}

#[tokio::test]
async fn edit_role_checks_old_and_new_grants() {
    let fx = fixture().await;
    // Ruolo più forte dell'amministratore, scritto fuori dalle sue regole.
    add_role(
        &fx,
        "registrazioni",
        10,
        &[(Module::CallRecordings, Level::Scrittura)],
    )
    .await;
    let admin = add_user(&fx, "admin", &["tenant-admin"]).await;
    let admin = actor(&fx, &admin).await;
    assert_eq!(
        roles::update_role(
            &fx.state,
            &fx.tenant,
            &admin,
            "registrazioni",
            RolePatch {
                grants: Some(vec![grant(Module::CallRecordings, Level::Nessuno)]),
                ..Default::default()
            },
        )
        .await,
        Err(ServiceError::Forbidden)
    );
    assert_eq!(
        roles::update_role(
            &fx.state,
            &fx.tenant,
            &admin,
            "registrazioni",
            RolePatch {
                name: Some("Altro nome".into()),
                ..Default::default()
            },
        )
        .await,
        Err(ServiceError::Forbidden)
    );
    assert_eq!(
        roles::delete_role(&fx.state, &fx.tenant, &admin, "registrazioni").await,
        Err(ServiceError::Forbidden)
    );
    // Un ruolo entro i propri livelli si modifica, ma non oltre.
    add_role(
        &fx,
        "centralino",
        10,
        &[(Module::Extensions, Level::Lettura)],
    )
    .await;
    assert_eq!(
        roles::update_role(
            &fx.state,
            &fx.tenant,
            &admin,
            "centralino",
            RolePatch {
                grants: Some(vec![grant(Module::PersonalData, Level::Elenco)]),
                ..Default::default()
            },
        )
        .await,
        Err(ServiceError::Forbidden)
    );
    let view = roles::update_role(
        &fx.state,
        &fx.tenant,
        &admin,
        "centralino",
        RolePatch {
            name: Some("Centralino".into()),
            description: Some(Some("Chi risponde".into())),
            grants: Some(vec![grant(Module::Extensions, Level::Scrittura)]),
            priority: Some(20),
        },
    )
    .await
    .unwrap();
    assert_eq!(view.name, "Centralino");
    assert_eq!(view.description.as_deref(), Some("Chi risponde"));
    assert_eq!(view.priority, 20);
    assert!(
        view.grants
            .contains(&grant(Module::Extensions, Level::Scrittura))
    );
    // La piattaforma non modifica ruoli del tenant.
    assert_eq!(
        roles::update_role(
            &fx.state,
            &fx.tenant,
            &platform(),
            "centralino",
            RolePatch::default()
        )
        .await,
        Err(ServiceError::Forbidden)
    );
}

#[tokio::test]
async fn system_roles_read_only() {
    let fx = fixture().await;
    let admin = add_user(&fx, "admin", &["tenant-admin"]).await;
    let admin = actor(&fx, &admin).await;
    let view = roles::get_role(&fx.state, &fx.tenant, "tenant-admin")
        .await
        .unwrap();
    assert!(view.is_system);
    assert_eq!(view.users, 1);
    assert_eq!(
        roles::update_role(
            &fx.state,
            &fx.tenant,
            &admin,
            "tenant-admin",
            RolePatch {
                name: Some("Capo".into()),
                ..Default::default()
            },
        )
        .await,
        Err(ServiceError::Forbidden)
    );
    assert_eq!(
        roles::delete_role(&fx.state, &fx.tenant, &admin, "tenant-admin").await,
        Err(ServiceError::Forbidden)
    );
    assert_eq!(
        roles::delete_role(&fx.state, &fx.tenant, &admin, "privacy-admin").await,
        Err(ServiceError::Forbidden)
    );
    assert_eq!(
        roles::delete_role(&fx.state, &fx.tenant, &admin, "fantasma").await,
        Err(ServiceError::NotFound)
    );
}

#[tokio::test]
async fn delete_role_in_use_lists_users() {
    let fx = fixture().await;
    add_role(
        &fx,
        "centralino",
        10,
        &[(Module::Extensions, Level::Lettura)],
    )
    .await;
    let admin = add_user(&fx, "admin", &["tenant-admin"]).await;
    let operator = add_user(&fx, "operatore", &["centralino"]).await;
    let admin = actor(&fx, &admin).await;
    let error = roles::delete_role(&fx.state, &fx.tenant, &admin, "centralino")
        .await
        .unwrap_err();
    assert_eq!(
        error,
        ServiceError::InUse {
            by: vec!["operatore".to_string()]
        }
    );
    assert_eq!(
        roles::get_role(&fx.state, &fx.tenant, "centralino")
            .await
            .unwrap()
            .users,
        1
    );
    yggdrasil_server::services::users::set_user_roles(
        &fx.state,
        &fx.tenant,
        &admin,
        &operator,
        vec![],
    )
    .await
    .unwrap();
    roles::delete_role(&fx.state, &fx.tenant, &admin, "centralino")
        .await
        .unwrap();
    assert_eq!(
        roles::get_role(&fx.state, &fx.tenant, "centralino").await,
        Err(ServiceError::NotFound)
    );
}

#[tokio::test]
async fn priority_above_own_is_forbidden() {
    let fx = fixture().await;
    add_role(
        &fx,
        "gestori",
        10,
        &[
            (Module::Users, Level::Scrittura),
            (Module::Extensions, Level::Scrittura),
        ],
    )
    .await;
    let manager = add_user(&fx, "gestore", &["gestori"]).await;
    let manager = actor(&fx, &manager).await;
    let mut role = new_role(
        "centralino",
        vec![grant(Module::Extensions, Level::Lettura)],
    );
    role.priority = Some(20);
    assert_eq!(
        roles::create_role(&fx.state, &fx.tenant, &manager, role.clone()).await,
        Err(ServiceError::Forbidden)
    );
    role.priority = Some(10);
    roles::create_role(&fx.state, &fx.tenant, &manager, role)
        .await
        .unwrap();
    assert_eq!(
        roles::update_role(
            &fx.state,
            &fx.tenant,
            &manager,
            "centralino",
            RolePatch {
                priority: Some(11),
                ..Default::default()
            },
        )
        .await,
        Err(ServiceError::Forbidden)
    );
    let mut role = new_role("fuori", vec![]);
    role.priority = Some(100);
    let admin = add_user(&fx, "admin", &["tenant-admin"]).await;
    let admin = actor(&fx, &admin).await;
    assert!(matches!(
        roles::create_role(&fx.state, &fx.tenant, &admin, role).await,
        Err(ServiceError::Invalid {
            field: "priority",
            ..
        })
    ));
}

#[tokio::test]
async fn slug_rules() {
    let fx = fixture().await;
    let admin = add_user(&fx, "admin", &["tenant-admin"]).await;
    let admin = actor(&fx, &admin).await;
    let long = "a".repeat(41);
    for slug in [
        "tenant-admin",
        "privacy-admin",
        "Centralino",
        "ab",
        "-centralino",
        "centr_alino",
        "centr.alino",
        long.as_str(),
    ] {
        let result =
            roles::create_role(&fx.state, &fx.tenant, &admin, new_role(slug, vec![])).await;
        assert!(
            matches!(result, Err(ServiceError::Invalid { field: "slug", .. })),
            "{slug}: {result:?}"
        );
    }
    let mut bad = new_role("centralino", vec![]);
    bad.name = String::new();
    assert!(matches!(
        roles::create_role(&fx.state, &fx.tenant, &admin, bad).await,
        Err(ServiceError::Invalid { field: "name", .. })
    ));
    let mut bad = new_role("centralino", vec![]);
    bad.description = Some("x".repeat(201));
    assert!(matches!(
        roles::create_role(&fx.state, &fx.tenant, &admin, bad).await,
        Err(ServiceError::Invalid {
            field: "description",
            ..
        })
    ));
    let ok_long = "a".repeat(40);
    roles::create_role(&fx.state, &fx.tenant, &admin, new_role(&ok_long, vec![]))
        .await
        .unwrap();
    roles::create_role(
        &fx.state,
        &fx.tenant,
        &admin,
        new_role("centralino", vec![]),
    )
    .await
    .unwrap();
    assert_eq!(
        roles::create_role(
            &fx.state,
            &fx.tenant,
            &admin,
            new_role("centralino", vec![])
        )
        .await,
        Err(ServiceError::Duplicate { field: "slug" })
    );
    let mut same_name = new_role("centralino-2", vec![]);
    same_name.name = "Nome centralino".to_string();
    assert_eq!(
        roles::create_role(&fx.state, &fx.tenant, &admin, same_name).await,
        Err(ServiceError::Duplicate { field: "name" })
    );
    assert_eq!(
        roles::update_role(
            &fx.state,
            &fx.tenant,
            &admin,
            &ok_long,
            RolePatch {
                name: Some("Nome centralino".into()),
                ..Default::default()
            },
        )
        .await,
        Err(ServiceError::Duplicate { field: "name" })
    );
}

#[tokio::test]
async fn list_roles_paginates_by_slug() {
    let fx = fixture().await;
    for slug in ["ccc", "aaa", "bbb"] {
        add_role(&fx, slug, 10, &[]).await;
    }
    let mut seen = Vec::new();
    let mut after = None;
    loop {
        let page = roles::list_roles(&fx.state, &fx.tenant, PageRequest { limit: 2, after })
            .await
            .unwrap();
        seen.extend(page.items.into_iter().map(|role| role.slug));
        after = page.next_after;
        if after.is_none() {
            break;
        }
    }
    assert_eq!(
        seen,
        vec!["aaa", "bbb", "ccc", "privacy-admin", "tenant-admin"]
    );
}

#[test]
fn module_catalog_has_every_module() {
    let catalog = roles::module_catalog();
    assert_eq!(catalog.len(), Module::ALL.len());
    assert_eq!(
        catalog.iter().map(|info| info.module).collect::<Vec<_>>(),
        Module::ALL.to_vec()
    );
    let users = catalog
        .iter()
        .find(|info| info.module == Module::Users)
        .unwrap();
    assert_eq!(users.label, "Utenti e ruoli");
    assert!(!users.description.is_empty());
    assert_eq!(
        users.levels,
        [
            Level::Nessuno,
            Level::Elenco,
            Level::Lettura,
            Level::Scrittura
        ]
    );
}

/// Gara fra un amministratore che rinomina un ruolo e chi ha anche i
/// permessi privacy che gli alza le voci: la modifica più forte non viene
/// mai sovrascritta in silenzio con le voci lette prima (l'amministratore
/// riceve `Forbidden` se arriva dopo).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn update_role_race_never_reverts_stronger_edit() {
    let fx = fixture().await;
    add_role(
        &fx,
        "centralino",
        10,
        &[(Module::Extensions, Level::Lettura)],
    )
    .await;
    let weak = add_user(&fx, "admin", &["tenant-admin"]).await;
    let strong = add_user(&fx, "capo", &["tenant-admin", "privacy-admin"]).await;
    let weak = actor(&fx, &weak).await;
    let strong = actor(&fx, &strong).await;
    let roles_collection = fx.tenant.db.collection::<Role>("roles");
    // Ritardo crescente della rinomina: la finestra fra la lettura e la
    // scrittura dell'altro si attraversa a passi di 1 ms.
    for round in 0..20u64 {
        roles_collection
            .update_one(
                mongodb::bson::doc! { "_id": "centralino" },
                mongodb::bson::doc! { "$set": { "grants": [ { "module": "Extensions", "level": "Lettura" } ] } },
            )
            .await
            .unwrap();
        let (renamed, raised) = tokio::join!(
            async {
                tokio::time::sleep(std::time::Duration::from_millis(round)).await;
                roles::update_role(
                    &fx.state,
                    &fx.tenant,
                    &weak,
                    "centralino",
                    RolePatch {
                        name: Some(format!("Centralino {round}")),
                        ..Default::default()
                    },
                )
                .await
            },
            roles::update_role(
                &fx.state,
                &fx.tenant,
                &strong,
                "centralino",
                RolePatch {
                    grants: Some(vec![
                        grant(Module::Extensions, Level::Lettura),
                        grant(Module::CallRecordings, Level::Scrittura),
                    ]),
                    ..Default::default()
                },
            ),
        );
        raised.unwrap();
        assert!(
            matches!(renamed, Ok(_) | Err(ServiceError::Forbidden)),
            "giro {round}: {renamed:?}"
        );
        let view = roles::get_role(&fx.state, &fx.tenant, "centralino")
            .await
            .unwrap();
        assert!(
            view.grants
                .contains(&grant(Module::CallRecordings, Level::Scrittura)),
            "giro {round}: voci riportate indietro in silenzio ({:?})",
            view.grants
        );
    }
}
