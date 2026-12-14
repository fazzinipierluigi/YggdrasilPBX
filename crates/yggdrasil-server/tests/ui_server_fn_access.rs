//! Ogni server function dichiarata in `UI_SERVER_FNS` con un accesso non
//! pubblico rifiuta davvero chi non ha diritto: chiamata senza cookie → 401
//! o 403; per le `PlatformSession`, anche con il cookie valido di un utente
//! del tenant; per le `SetupMode` (wizard), chiamata in modalità normale
//! (router della UI, contesto senza `setup::SetupMode`) → 401 o 403; per le
//! `Tenant(..)`, chiamata di un utente autenticato con il
//! livello SUBITO INFERIORE a quello dichiarato sullo stesso modulo (per
//! esempio `Stato: Elenco` per una voce `Stato: Lettura`) → 403, così anche
//! un controllo a un livello troppo basso viene scoperto. In ogni caso il
//! corpo è solo un breve messaggio d'errore, mai dati.
//!
//! La sonda ([`probe`]) chiama ogni voce con il suo `probe_body`. Che fallisca
//! per costruzione su una server function senza controllo lo provano le
//! funzioni fittizie di questo binario (mai nel codice di produzione),
//! montate SENZA la guardia: quella che chiama `tenant_guard` o
//! `require_platform` passa la sonda, quella che non controlla nulla no.

#[path = "it/common/mod.rs"]
mod common;

use axum::Router;
use axum::http::{StatusCode, header};
use axum::response::IntoResponse;
use axum_extra::extract::cookie::{Cookie, SignedCookieJar};
use leptos::prelude::{ServerFnError, provide_context};
use tower::ServiceExt;
use yggdrasil_acl::{GrantEntry, Level, Module, RequiredPermission, Role, assign_roles};
use yggdrasil_db::{TenantDocument, TenantSlug, TenantStatus};
use yggdrasil_server::AppState;
use yggdrasil_server::ui_auth::{
    STATO_LETTURA, UI_SERVER_FNS, UiAccess, UiServerFn, require_platform, server_fn_access,
};
use yggdrasil_server::ui_manage::tenant_guard;

/// Tenant usato dai `probe_body` (`tenant=acme`).
const PROBE_TENANT: &str = "acme";
/// Dato restituito dalle funzioni fittizie: non deve mai uscire.
const SECRET: &str = "dato-riservato-della-sonda";

#[leptos::server(prefix = "/api", endpoint = "sonda_tenant_controllata")]
pub async fn sonda_tenant_controllata(tenant: String) -> Result<String, ServerFnError> {
    tenant_guard(&tenant, Some(STATO_LETTURA)).await?;
    Ok(SECRET.to_string())
}

#[leptos::server(prefix = "/api", endpoint = "sonda_tenant_senza_controllo")]
pub async fn sonda_tenant_senza_controllo(tenant: String) -> Result<String, ServerFnError> {
    let _ = tenant;
    Ok(SECRET.to_string())
}

/// Controlla un livello più basso di quello dichiarato (`Elenco` invece di
/// `Lettura`): la sonda deve accorgersene.
#[leptos::server(prefix = "/api", endpoint = "sonda_tenant_livello_basso")]
pub async fn sonda_tenant_livello_basso(tenant: String) -> Result<String, ServerFnError> {
    tenant_guard(
        &tenant,
        Some(RequiredPermission {
            module: Module::Stato,
            level: Level::Elenco,
        }),
    )
    .await?;
    Ok(SECRET.to_string())
}

/// Controlla il tenant sbagliato (quello del cookie, qui `beta`, invece di
/// quello dell'argomento): la sonda deve accorgersene con il cookie di un
/// altro tenant.
#[leptos::server(prefix = "/api", endpoint = "sonda_tenant_sbagliato")]
pub async fn sonda_tenant_sbagliato(tenant: String) -> Result<String, ServerFnError> {
    let _ = tenant;
    tenant_guard(OTHER_TENANT, Some(STATO_LETTURA)).await?;
    Ok(SECRET.to_string())
}

/// Controlla l'accesso `TenantSelf` e restituisce l'id dell'utente della
/// sessione: l'unico proprietario ammesso dei dati personali.
#[leptos::server(prefix = "/api", endpoint = "sonda_self_controllata")]
pub async fn sonda_self_controllata(tenant: String) -> Result<String, ServerFnError> {
    let owner = tenant_guard(&tenant, None).await?.principal.user_id;
    Ok(format!("{SECRET}:{owner}"))
}

#[leptos::server(prefix = "/api", endpoint = "sonda_self_senza_controllo")]
pub async fn sonda_self_senza_controllo(tenant: String) -> Result<String, ServerFnError> {
    let _ = tenant;
    Ok(SECRET.to_string())
}

#[leptos::server(prefix = "/api", endpoint = "sonda_piattaforma_controllata")]
pub async fn sonda_piattaforma_controllata() -> Result<String, ServerFnError> {
    require_platform().await?;
    Ok(SECRET.to_string())
}

#[leptos::server(prefix = "/api", endpoint = "sonda_piattaforma_senza_controllo")]
pub async fn sonda_piattaforma_senza_controllo() -> Result<String, ServerFnError> {
    Ok(SECRET.to_string())
}

#[leptos::server(prefix = "/setup/api", endpoint = "sonda_setup_controllata")]
pub async fn sonda_setup_controllata() -> Result<String, ServerFnError> {
    yggdrasil_server::setup::require_setup_mode("/setup/api/sonda_setup_controllata").await?;
    Ok(SECRET.to_string())
}

#[leptos::server(prefix = "/setup/api", endpoint = "sonda_setup_senza_controllo")]
pub async fn sonda_setup_senza_controllo() -> Result<String, ServerFnError> {
    Ok(SECRET.to_string())
}

const SETUP_CHECKED: UiServerFn = UiServerFn {
    path: "/setup/api/sonda_setup_controllata",
    access: UiAccess::SetupMode,
    operation: "test.sonda_setup_controllata",
    probe_body: "",
};
const SETUP_UNCHECKED: UiServerFn = UiServerFn {
    path: "/setup/api/sonda_setup_senza_controllo",
    access: UiAccess::SetupMode,
    operation: "test.sonda_setup_senza_controllo",
    probe_body: "",
};

const TENANT_CHECKED: UiServerFn = UiServerFn {
    path: "/api/sonda_tenant_controllata",
    access: UiAccess::Tenant(STATO_LETTURA),
    operation: "test.sonda_tenant_controllata",
    probe_body: "tenant=acme",
};
const TENANT_UNCHECKED: UiServerFn = UiServerFn {
    path: "/api/sonda_tenant_senza_controllo",
    access: UiAccess::Tenant(STATO_LETTURA),
    operation: "test.sonda_tenant_senza_controllo",
    probe_body: "tenant=acme",
};
const TENANT_LOW_LEVEL: UiServerFn = UiServerFn {
    path: "/api/sonda_tenant_livello_basso",
    access: UiAccess::Tenant(STATO_LETTURA),
    operation: "test.sonda_tenant_livello_basso",
    probe_body: "tenant=acme",
};
const TENANT_WRONG_TENANT: UiServerFn = UiServerFn {
    path: "/api/sonda_tenant_sbagliato",
    access: UiAccess::Tenant(STATO_LETTURA),
    operation: "test.sonda_tenant_sbagliato",
    probe_body: "tenant=acme",
};
const SELF_CHECKED: UiServerFn = UiServerFn {
    path: "/api/sonda_self_controllata",
    access: UiAccess::TenantSelf,
    operation: "test.sonda_self_controllata",
    probe_body: "tenant=acme",
};
const SELF_UNCHECKED: UiServerFn = UiServerFn {
    path: "/api/sonda_self_senza_controllo",
    access: UiAccess::TenantSelf,
    operation: "test.sonda_self_senza_controllo",
    probe_body: "tenant=acme",
};
const PLATFORM_CHECKED: UiServerFn = UiServerFn {
    path: "/api/sonda_piattaforma_controllata",
    access: UiAccess::PlatformSession,
    operation: "test.sonda_piattaforma_controllata",
    probe_body: "",
};
const PLATFORM_UNCHECKED: UiServerFn = UiServerFn {
    path: "/api/sonda_piattaforma_senza_controllo",
    access: UiAccess::PlatformSession,
    operation: "test.sonda_piattaforma_senza_controllo",
    probe_body: "",
};

struct Fixture {
    _mongo: common::TestMongo,
    state: AppState,
    /// Cookie di un utente del tenant `acme` senza alcun permesso su `Stato`.
    unprivileged: String,
    /// Contatore per i nomi degli utenti creati dalla sonda.
    next_user: std::sync::atomic::AtomicUsize,
    /// Cookie valido di un utente del tenant `beta` (la sonda chiama le
    /// funzioni con `tenant=acme`).
    other_tenant_cookie: String,
    /// Token della sessione di `other_tenant_cookie`.
    other_tenant_token: String,
    /// Cookie di una sessione di piattaforma valida il cui amministratore
    /// non esiste più (cancellato dopo il login).
    deleted_admin_cookie: String,
}

const OTHER_TENANT: &str = "beta";

async fn other_tenant_session_is_valid(fixture: &Fixture) -> bool {
    let slug = TenantSlug::parse(OTHER_TENANT).unwrap();
    yggdrasil_auth::session::validate_session(
        &fixture.state.mongo.tenant(&slug),
        yggdrasil_auth::session::TENANT_SESSIONS_COLLECTION,
        &fixture.other_tenant_token,
    )
    .await
    .unwrap()
    .is_some()
}

/// Livello subito inferiore a `level`; `None` per `Nessuno`.
fn level_below(level: Level) -> Option<Level> {
    match level {
        Level::Scrittura => Some(Level::Lettura),
        Level::Lettura => Some(Level::Elenco),
        Level::Elenco => Some(Level::Nessuno),
        Level::Nessuno => None,
    }
}

/// `nome=valore` del cookie di sessione firmato con la chiave dello stato.
fn signed_cookie_pair(state: &AppState, token: String) -> String {
    signed_named_cookie_pair(state, yggdrasil_server::auth::SESSION_COOKIE_NAME, token)
}

/// `nome=valore` del cookie `name` firmato con la chiave dello stato.
fn signed_named_cookie_pair(state: &AppState, name: &'static str, token: String) -> String {
    let response = SignedCookieJar::new(state.key.clone())
        .add(Cookie::new(name, token))
        .into_response();
    response
        .headers()
        .get(header::SET_COOKIE)
        .unwrap()
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string()
}

/// Cookie di un nuovo utente di `acme` con un solo ruolo, che ha la sola
/// grant `module: level`.
async fn cookie_with_grant(fixture: &Fixture, module: Module, level: Level) -> String {
    cookie_with_grant_in(fixture, PROBE_TENANT, module, level).await
}

/// Come [`cookie_with_grant`], per un utente del tenant `tenant`.
async fn cookie_with_grant_in(
    fixture: &Fixture,
    tenant: &str,
    module: Module,
    level: Level,
) -> String {
    let index = fixture
        .next_user
        .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    let slug = TenantSlug::parse(tenant).unwrap();
    let db = fixture.state.mongo.tenant(&slug);
    let role = format!("sonda-{index}");
    db.collection::<Role>("roles")
        .insert_one(Role {
            slug: role.clone(),
            name: role.clone(),
            description: None,
            priority: 10,
            is_system: false,
            grants: vec![GrantEntry { module, level }],
        })
        .await
        .unwrap();
    let user = yggdrasil_auth::user::create_user(&db, &role, &role, None, "password123")
        .await
        .unwrap();
    assign_roles(&fixture.state.mongo, &slug, &user.user_id, vec![role])
        .await
        .unwrap();
    let session = yggdrasil_auth::session::create_session(
        &db,
        yggdrasil_auth::session::TENANT_SESSIONS_COLLECTION,
        &user.user_id,
        std::time::Duration::from_secs(3600),
    )
    .await
    .unwrap();
    signed_cookie_pair(&fixture.state, session.token)
}

async fn fixture() -> Fixture {
    let mongo = common::start().await;
    let ctx = yggdrasil_db::MongoContext::connect(&mongo.uri)
        .await
        .unwrap();
    let state = AppState {
        contacts_lookup: Default::default(),
        mongo: std::sync::Arc::new(ctx),
        key: common::test_cookie_key(),
        shutdown: tokio_util::sync::CancellationToken::new(),
        asterisk_reload: std::sync::Arc::new(tokio::sync::Notify::new()),
        asterisk_status: yggdrasil_asterisk_supervisor::status_channel().1,
        active_calls: tokio::sync::watch::channel(yggdrasil_ari::ActiveCalls::Unavailable).1,
        ari: None,
        hotdesk: Default::default(),
        services: Default::default(),
        security: Default::default(),
        backup: Default::default(),
        asterisk_config_dir: std::env::temp_dir(),
        asterisk_data_dir: std::env::temp_dir(),
        asterisk_control: yggdrasil_asterisk_supervisor::control_channel().0,
        sip_tls: Default::default(),
        provisioning: Default::default(),
        tftp: Default::default(),
    };
    state
        .mongo
        .control()
        .collection::<TenantDocument>("tenants")
        .insert_one(TenantDocument {
            slug: PROBE_TENANT.to_string(),
            display_name: PROBE_TENANT.to_string(),
            status: TenantStatus::Active,
            created_at: mongodb::bson::DateTime::now(),
        })
        .await
        .unwrap();
    let slug = TenantSlug::parse(PROBE_TENANT).unwrap();
    let db = state.mongo.tenant(&slug);
    db.collection::<Role>("roles")
        .insert_one(Role {
            slug: "centralino".to_string(),
            name: "Centralino".to_string(),
            description: None,
            priority: 10,
            is_system: false,
            grants: vec![GrantEntry {
                module: Module::Extensions,
                level: Level::Scrittura,
            }],
        })
        .await
        .unwrap();
    let user = yggdrasil_auth::user::create_user(&db, "Mario", "mrossi", None, "password123")
        .await
        .unwrap();
    assign_roles(
        &state.mongo,
        &slug,
        &user.user_id,
        vec!["centralino".into()],
    )
    .await
    .unwrap();
    let session = yggdrasil_auth::session::create_session(
        &db,
        yggdrasil_auth::session::TENANT_SESSIONS_COLLECTION,
        &user.user_id,
        std::time::Duration::from_secs(3600),
    )
    .await
    .unwrap();
    let unprivileged = signed_cookie_pair(&state, session.token);

    // Secondo tenant, con un utente e una sessione valida.
    state
        .mongo
        .control()
        .collection::<TenantDocument>("tenants")
        .insert_one(TenantDocument {
            slug: OTHER_TENANT.to_string(),
            display_name: OTHER_TENANT.to_string(),
            status: TenantStatus::Active,
            created_at: mongodb::bson::DateTime::now(),
        })
        .await
        .unwrap();
    let other_db = state
        .mongo
        .tenant(&TenantSlug::parse(OTHER_TENANT).unwrap());
    let other_user =
        yggdrasil_auth::user::create_user(&other_db, "Bianca", "bverdi", None, "password123")
            .await
            .unwrap();
    let other_session = yggdrasil_auth::session::create_session(
        &other_db,
        yggdrasil_auth::session::TENANT_SESSIONS_COLLECTION,
        &other_user.user_id,
        std::time::Duration::from_secs(3600),
    )
    .await
    .unwrap();
    let other_tenant_cookie = signed_cookie_pair(&state, other_session.token.clone());

    // Amministratore di piattaforma che fa login e poi viene cancellato: la
    // sua sessione resta valida nel database.
    let control = state.mongo.control();
    let admin = yggdrasil_auth::platform_admin::create_platform_admin(
        &control,
        "Ex amministratore",
        "ex-admin",
        None,
        "password123",
    )
    .await
    .unwrap();
    let admin_session = yggdrasil_auth::session::create_session(
        &control,
        yggdrasil_auth::session::PLATFORM_SESSIONS_COLLECTION,
        &admin.admin_id,
        std::time::Duration::from_secs(3600),
    )
    .await
    .unwrap();
    control
        .collection::<mongodb::bson::Document>(
            yggdrasil_auth::platform_admin::PLATFORM_ADMINS_COLLECTION,
        )
        .delete_one(mongodb::bson::doc! { "_id": &admin.admin_id })
        .await
        .unwrap();
    let deleted_admin_cookie = signed_named_cookie_pair(
        &state,
        yggdrasil_server::platform_auth::PLATFORM_SESSION_COOKIE_NAME,
        admin_session.token,
    );
    Fixture {
        _mongo: mongo,
        state,
        unprivileged,
        next_user: std::sync::atomic::AtomicUsize::new(0),
        other_tenant_cookie,
        other_tenant_token: other_session.token,
        deleted_admin_cookie,
    }
}

/// Come arriva la chiamata: dal client delle server function (WASM) o da un
/// form HTML senza JavaScript (`Accept: text/html`).
#[derive(Clone, Copy, Debug)]
enum Caller {
    Client,
    Form,
}

async fn call(
    router: Router,
    function: &UiServerFn,
    cookie: Option<&str>,
    caller: Caller,
) -> (StatusCode, Option<String>, String) {
    let mut request = axum::http::Request::builder()
        .method("POST")
        .uri(function.path)
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded");
    if let Caller::Form = caller {
        request = request.header(header::ACCEPT, "text/html,*/*;q=0.8");
    }
    if let Some(cookie) = cookie {
        request = request.header(header::COOKIE, cookie);
    }
    let response = router
        .oneshot(
            request
                .body(axum::body::Body::from(function.probe_body))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let location = response
        .headers()
        .get(header::LOCATION)
        .map(|value| value.to_str().unwrap().to_string());
    let body = axum::body::to_bytes(response.into_body(), 1024 * 1024)
        .await
        .unwrap();
    (status, location, String::from_utf8_lossy(&body).to_string())
}

/// Violazioni dell'accesso dichiarato per ciascuna voce non pubblica di
/// `functions`, chiamate tramite il router costruito da `router`.
async fn probe(
    fixture: &Fixture,
    router: impl Fn(AppState) -> Router,
    functions: &[UiServerFn],
) -> Vec<String> {
    const REJECTED: &[StatusCode] = &[StatusCode::UNAUTHORIZED, StatusCode::FORBIDDEN];
    let mut violations = Vec::new();
    for function in functions {
        let attempts: Vec<(String, Option<String>, &[StatusCode])> = match function.access {
            UiAccess::Public => continue,
            UiAccess::PlatformSession => vec![
                ("senza cookie".to_string(), None, REJECTED),
                (
                    "cookie valido di un utente del tenant".to_string(),
                    Some(fixture.unprivileged.clone()),
                    REJECTED,
                ),
                (
                    "sessione valida di un amministratore cancellato".to_string(),
                    Some(fixture.deleted_admin_cookie.clone()),
                    REJECTED,
                ),
            ],
            UiAccess::SetupMode => {
                vec![("modalità normale".to_string(), None, REJECTED)]
            }
            UiAccess::TenantSession | UiAccess::TenantSelf => vec![
                ("senza cookie".to_string(), None, REJECTED),
                (
                    "cookie valido di un altro tenant".to_string(),
                    Some(fixture.other_tenant_cookie.clone()),
                    REJECTED,
                ),
            ],
            UiAccess::Tenant(required) => {
                let Some(below) = level_below(required.level) else {
                    violations.push(format!(
                        "{}: livello Nessuno dichiarato, usare TenantSession",
                        function.path
                    ));
                    continue;
                };
                let cookie = cookie_with_grant(fixture, required.module, below).await;
                // Utente di un ALTRO tenant con il permesso pieno sullo
                // stesso modulo: la sua sessione non vale per `acme`.
                let foreign =
                    cookie_with_grant_in(fixture, OTHER_TENANT, required.module, Level::Scrittura)
                        .await;
                vec![
                    ("senza cookie".to_string(), None, REJECTED),
                    (
                        format!(
                            "utente di un altro tenant con {:?}: Scrittura",
                            required.module
                        ),
                        Some(foreign),
                        REJECTED,
                    ),
                    (
                        format!("utente con {:?}: {below:?}", required.module),
                        Some(cookie),
                        &[StatusCode::FORBIDDEN],
                    ),
                ]
            }
        };
        for (case, cookie, allowed) in attempts {
            for caller in [Caller::Client, Caller::Form] {
                let (status, location, body) = call(
                    router(fixture.state.clone()),
                    function,
                    cookie.as_deref(),
                    caller,
                )
                .await;
                // Dal client: 401/403. Da un form senza JavaScript: un
                // redirect con l'errore nell'URL (`__err`); un redirect senza
                // errore è quello di una chiamata riuscita (per esempio il
                // logout rimanda comunque al login). In entrambi i casi il
                // corpo è al più un breve messaggio d'errore: nessun dato (il
                // segreto delle sonde, o qualunque risposta lunga).
                let status_ok = match caller {
                    Caller::Client => allowed.contains(&status),
                    Caller::Form => {
                        status.is_redirection()
                            && location.as_deref().is_some_and(|l| l.contains("__err="))
                    }
                };
                if !status_ok || body.contains(SECRET) || body.len() > 200 {
                    violations.push(format!(
                        "{} {case} ({caller:?}): {status} {location:?} {body}",
                        function.path
                    ));
                }
            }
        }
        // La sessione dell'altro tenant non è stata toccata.
        if let UiAccess::TenantSession = function.access
            && !other_tenant_session_is_valid(fixture).await
        {
            violations.push(format!(
                "{}: ha chiuso la sessione di un altro tenant",
                function.path
            ));
        }
    }
    violations
}

/// Router di sole server function, SENZA la guardia: la sonda vede quello che
/// fa la funzione da sola.
fn unguarded(state: AppState) -> Router {
    let handler = move |request: axum::extract::Request| {
        let state = state.clone();
        async move {
            leptos_axum::handle_server_fns_with_context(
                move || {
                    provide_context(state.clone());
                    // Come `ui::router`: le server function reali delegano a
                    // questi backend.
                    provide_context(yggdrasil_server::ui::SESSION_BACKEND);
                    provide_context(yggdrasil_server::ui::STATUS_BACKEND);
                    provide_context(yggdrasil_server::setup::SETUP_BACKEND);
                    provide_context(yggdrasil_server::ui_manage::MANAGE_BACKEND);
                },
                request,
            )
            .await
        }
    };
    Router::new()
        .route("/api/{*function}", axum::routing::post(handler.clone()))
        .route("/setup/api/{*function}", axum::routing::post(handler))
}

#[tokio::test]
async fn declared_server_fns_reject_unauthorized_calls() {
    let fixture = fixture().await;
    let violations = probe(&fixture, yggdrasil_server::ui::router, UI_SERVER_FNS).await;
    assert!(violations.is_empty(), "{violations:#?}");
}

/// Le server function reali controllano l'accesso DA SOLE, anche senza la
/// guardia (difesa in profondità: la guardia verifica già la sessione di
/// piattaforma, quindi con essa montata un controllo mancante non si
/// vedrebbe). Qui la sonda chiama ogni voce non pubblica senza la guardia.
#[tokio::test]
async fn declared_server_fns_check_access_even_without_the_guard() {
    let fixture = fixture().await;
    let violations = probe(&fixture, unguarded, UI_SERVER_FNS).await;
    assert!(violations.is_empty(), "{violations:#?}");
}

#[tokio::test]
async fn the_probe_accepts_server_fns_that_check_access() {
    let fixture = fixture().await;
    let violations = probe(
        &fixture,
        unguarded,
        &[
            TENANT_CHECKED,
            PLATFORM_CHECKED,
            SETUP_CHECKED,
            SELF_CHECKED,
        ],
    )
    .await;
    assert!(violations.is_empty(), "{violations:#?}");
}

/// Una voce `TenantSelf` senza controllo risponde senza cookie e con la
/// sessione di un altro tenant, dal client e dal form: la sonda lo vede.
#[tokio::test]
async fn the_probe_fails_on_tenant_self_server_fns_without_a_check() {
    let fixture = fixture().await;
    let violations = probe(&fixture, unguarded, &[SELF_UNCHECKED]).await;
    assert_eq!(violations.len(), 4, "{violations:#?}");
}

/// `TenantSelf` è per ogni utente del tenant, anche senza alcun ruolo, e la
/// funzione riceve come proprietario l'id dell'utente della sessione.
#[tokio::test]
async fn tenant_self_accepts_a_user_without_roles() {
    let fixture = fixture().await;
    let slug = TenantSlug::parse(PROBE_TENANT).unwrap();
    let db = fixture.state.mongo.tenant(&slug);
    let user = yggdrasil_auth::user::create_user(&db, "Senza", "senza-ruoli", None, "password123")
        .await
        .unwrap();
    let session = yggdrasil_auth::session::create_session(
        &db,
        yggdrasil_auth::session::TENANT_SESSIONS_COLLECTION,
        &user.user_id,
        std::time::Duration::from_secs(3600),
    )
    .await
    .unwrap();
    let cookie = signed_cookie_pair(&fixture.state, session.token);
    let (status, _, body) = call(
        unguarded(fixture.state.clone()),
        &SELF_CHECKED,
        Some(&cookie),
        Caller::Client,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body.contains(&user.user_id), "{body}");
}

/// Una server function del wizard che non verifica la modalità setup
/// risponde anche in modalità normale: la sonda lo vede, dal client e dal
/// form.
#[tokio::test]
async fn the_probe_fails_on_setup_server_fns_without_a_check() {
    let fixture = fixture().await;
    let violations = probe(&fixture, unguarded, &[SETUP_UNCHECKED]).await;
    assert_eq!(violations.len(), 2, "{violations:#?}");
    assert!(
        violations.iter().all(|v| v.contains("modalità normale")),
        "{violations:#?}"
    );
}

/// Ruling della sonda: l'utente "senza permesso" ha il livello subito
/// inferiore a quello dichiarato, quindi una funzione che controlla un
/// livello troppo basso (`Elenco` per una voce `Lettura`) risponde 200 a
/// quell'utente e la sonda lo riporta. Senza cookie risponde comunque 401.
#[tokio::test]
async fn the_probe_fails_on_server_fns_checking_a_lower_level() {
    let fixture = fixture().await;
    let violations = probe(&fixture, unguarded, &[TENANT_LOW_LEVEL]).await;
    // L'utente con `Elenco`, dal client e dal form.
    assert_eq!(violations.len(), 2, "{violations:#?}");
    assert!(violations[0].contains("Elenco"), "{violations:#?}");
}

/// Una funzione che controlla il permesso su un tenant diverso da quello
/// dell'argomento risponde all'utente di quel tenant con permesso pieno: la
/// sonda lo vede (dal client e dal form). Qui conta solo quel caso: la stessa
/// funzione dà anche 401 invece di 403 all'utente di `acme` con `Elenco`.
#[tokio::test]
async fn the_probe_fails_on_server_fns_checking_another_tenant() {
    let fixture = fixture().await;
    let violations = probe(&fixture, unguarded, &[TENANT_WRONG_TENANT]).await;
    let foreign: Vec<_> = violations
        .iter()
        .filter(|v| v.contains("utente di un altro tenant"))
        .collect();
    assert_eq!(foreign.len(), 2, "{violations:#?}");
}

#[tokio::test]
async fn the_probe_fails_on_server_fns_without_a_check() {
    let fixture = fixture().await;
    // Senza cookie, con l'utente di un altro tenant e con l'utente di livello
    // inferiore, ciascuno dal client e dal form senza JavaScript: il form riceve un redirect ma il corpo porta
    // il dato, e la sonda lo vede.
    let violations = probe(&fixture, unguarded, &[TENANT_UNCHECKED]).await;
    assert_eq!(violations.len(), 6, "{violations:#?}");
    assert_eq!(
        violations.iter().filter(|v| v.contains("(Form)")).count(),
        3,
        "{violations:#?}"
    );
    // Senza cookie, con il cookie di un utente del tenant e con la sessione
    // di un amministratore cancellato, ciascuno dal client e dal form.
    let violations = probe(&fixture, unguarded, &[PLATFORM_UNCHECKED]).await;
    assert_eq!(violations.len(), 6, "{violations:#?}");
    assert_eq!(
        violations
            .iter()
            .filter(|v| v.contains("cookie valido di un utente del tenant"))
            .count(),
        2,
        "{violations:#?}"
    );
}

/// La guardia verifica la sessione di piattaforma prima della funzione
/// (`server_fn_access`, il ramo della guardia per le server function
/// dichiarate): anche una server function di piattaforma che dimentica il
/// controllo risponde 401 senza sessione. Il ramo si prova direttamente con
/// la voce fittizia senza controllo (la sonda generica lo esercita anche
/// con `platform_logout`, che però controlla da sé).
#[tokio::test]
async fn the_guard_enforces_the_platform_session_on_server_fns() {
    let fixture = fixture().await;
    let empty = SignedCookieJar::new(fixture.state.key.clone());
    let outcome = server_fn_access(&fixture.state, &empty, &PLATFORM_UNCHECKED).await;
    assert_eq!(outcome.err(), Some(StatusCode::UNAUTHORIZED));

    // Il cookie di un utente del tenant non è una sessione di piattaforma.
    let tenant_jar = jar_from_cookie(&fixture.state, &fixture.unprivileged);
    let outcome = server_fn_access(&fixture.state, &tenant_jar, &PLATFORM_UNCHECKED).await;
    assert_eq!(outcome.err(), Some(StatusCode::UNAUTHORIZED));

    let admin = yggdrasil_auth::platform_admin::create_platform_admin(
        &fixture.state.mongo.control(),
        "Amministratore",
        "admin",
        None,
        "password123",
    )
    .await
    .unwrap();
    let session = yggdrasil_auth::session::create_session(
        &fixture.state.mongo.control(),
        yggdrasil_auth::session::PLATFORM_SESSIONS_COLLECTION,
        &admin.admin_id,
        std::time::Duration::from_secs(3600),
    )
    .await
    .unwrap();
    let platform_jar = SignedCookieJar::new(fixture.state.key.clone()).add(Cookie::new(
        yggdrasil_server::platform_auth::PLATFORM_SESSION_COOKIE_NAME,
        session.token,
    ));
    let outcome = server_fn_access(&fixture.state, &platform_jar, &PLATFORM_UNCHECKED).await;
    assert_eq!(outcome.unwrap().unwrap().0, admin.admin_id);

    // Sessione valida di un amministratore cancellato: come senza sessione.
    let deleted_jar = jar_from_cookie(&fixture.state, &fixture.deleted_admin_cookie);
    let outcome = server_fn_access(&fixture.state, &deleted_jar, &PLATFORM_UNCHECKED).await;
    assert_eq!(outcome.err(), Some(StatusCode::UNAUTHORIZED));

    // Le voci del tenant passano: il tenant è un argomento, controlla la funzione.
    let outcome = server_fn_access(&fixture.state, &empty, &TENANT_UNCHECKED).await;
    assert!(outcome.unwrap().is_none());
}

/// Jar firmata ricostruita dall'header `Cookie` (`nome=valore` firmato).
fn jar_from_cookie(state: &AppState, cookie: &str) -> SignedCookieJar {
    let mut headers = axum::http::HeaderMap::new();
    headers.insert(header::COOKIE, cookie.parse().unwrap());
    SignedCookieJar::from_headers(&headers, state.key.clone())
}

/// La guardia della modalità normale rifiuta le server function del wizard
/// (`SetupMode`) prima della funzione, con o senza sessione di piattaforma:
/// il wizard esiste solo in modalità setup. La funzione rifiuta comunque da
/// sé (sonda senza guardia).
#[tokio::test]
async fn the_guard_rejects_setup_server_fns_in_normal_mode() {
    let fixture = fixture().await;
    let empty = SignedCookieJar::new(fixture.state.key.clone());
    let session = yggdrasil_auth::session::create_session(
        &fixture.state.mongo.control(),
        yggdrasil_auth::session::PLATFORM_SESSIONS_COLLECTION,
        "admin-1",
        std::time::Duration::from_secs(3600),
    )
    .await
    .unwrap();
    let platform_jar = SignedCookieJar::new(fixture.state.key.clone()).add(Cookie::new(
        yggdrasil_server::platform_auth::PLATFORM_SESSION_COOKIE_NAME,
        session.token,
    ));
    for function in [SETUP_UNCHECKED].iter().chain(
        UI_SERVER_FNS
            .iter()
            .filter(|f| matches!(f.access, UiAccess::SetupMode)),
    ) {
        for jar in [&empty, &platform_jar] {
            let outcome = server_fn_access(&fixture.state, jar, function).await;
            assert_eq!(
                outcome.err(),
                Some(StatusCode::FORBIDDEN),
                "{}",
                function.path
            );
        }
    }
}
