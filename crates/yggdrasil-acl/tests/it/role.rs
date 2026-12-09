use yggdrasil_acl::{GrantEntry, Level, Module, Role, effective_level};

fn role(slug: &str, priority: u8, grants: Vec<(Module, Level)>) -> Role {
    Role {
        slug: slug.to_string(),
        name: slug.to_string(),
        description: None,
        priority,
        grants: grants
            .into_iter()
            .map(|(module, level)| GrantEntry { module, level })
            .collect(),
        is_system: false,
    }
}

#[test]
fn level_for_returns_nessuno_when_module_not_granted() {
    let r = role("editor", 10, vec![(Module::Extensions, Level::Lettura)]);
    assert_eq!(r.level_for(Module::Trunks), Level::Nessuno);
}

#[test]
fn level_for_returns_granted_level() {
    let r = role("editor", 10, vec![(Module::Extensions, Level::Lettura)]);
    assert_eq!(r.level_for(Module::Extensions), Level::Lettura);
}

#[test]
fn level_for_returns_max_when_module_granted_twice() {
    let ascending = role(
        "dup-ascending",
        10,
        vec![
            (Module::Extensions, Level::Lettura),
            (Module::Extensions, Level::Scrittura),
        ],
    );
    assert_eq!(ascending.level_for(Module::Extensions), Level::Scrittura);

    let descending = role(
        "dup-descending",
        10,
        vec![
            (Module::Extensions, Level::Scrittura),
            (Module::Extensions, Level::Lettura),
        ],
    );
    assert_eq!(descending.level_for(Module::Extensions), Level::Scrittura);
}

#[test]
fn effective_level_with_no_roles_is_nessuno() {
    assert_eq!(effective_level(&[], Module::Extensions), Level::Nessuno);
}

#[test]
fn effective_level_with_one_role_is_its_level() {
    let roles = vec![role(
        "editor",
        10,
        vec![(Module::Extensions, Level::Lettura)],
    )];
    assert_eq!(effective_level(&roles, Module::Extensions), Level::Lettura);
}

#[test]
fn effective_level_is_the_maximum_across_roles() {
    let roles = vec![
        role("a", 10, vec![(Module::Extensions, Level::Scrittura)]),
        role("b", 50, vec![(Module::Extensions, Level::Lettura)]),
    ];
    // La priorità più alta (b, 50) NON vince sulla risoluzione ordinaria:
    // vince il livello più alto tra i ruoli assegnati (Scrittura da 'a').
    assert_eq!(
        effective_level(&roles, Module::Extensions),
        Level::Scrittura
    );
}

#[test]
fn effective_level_for_ungranted_module_across_roles_is_nessuno() {
    let roles = vec![
        role("a", 10, vec![(Module::Extensions, Level::Scrittura)]),
        role("b", 50, vec![(Module::Trunks, Level::Lettura)]),
    ];
    assert_eq!(effective_level(&roles, Module::Cdr), Level::Nessuno);
}
