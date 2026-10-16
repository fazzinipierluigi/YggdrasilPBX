//! Setup mode: quando la piattaforma non è ancora bootstrapped
//! (`yggdrasil_auth::bootstrap::is_platform_bootstrapped` ritorna `Ok(false)`),
//! `main.rs` monta solo un router minimale con questo middleware, che
//! reindirizza ogni richiesta non diretta a [`SETUP_PATH_PREFIX`] verso il
//! wizard di primo avvio ([`setup_app`]).
//!
//! Il wizard è la pagina di Leptos `/setup` (`yggdrasil_ui`), che mostra il
//! passo corrente, con le server function `/setup/api/*`. Restano anche, per
//! ciascuno dei tre step (platform admin, tenant iniziale, configurazione
//! Asterisk), la rotta GET (form HTML minimale) e la rotta POST che esegue
//! l'azione dello step. Handler POST e server function usano la stessa logica
//! ([`create_platform_admin_step`], [`create_tenant_step`],
//! [`save_config_step`]): stesse regole, stessi messaggi. Ogni POST da
//! un'altra origine riceve 403 ([`crate::ui_auth::cross_site_headers`]).

use crate::tenant::AppState;
use crate::ui_auth::{LoginPage, UiAccess, server_fn_failure};
use axum::Form;
use axum::Router;
use axum::extract::{MatchedPath, Request, State};
use axum::http::{HeaderMap, Method, StatusCode, Uri, header};
use axum::middleware::Next;
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum::routing::get;
use leptos::prelude::{ServerFnError, provide_context, use_context};
use leptos_axum::{LeptosRoutes, generate_route_list};
use serde::Deserialize;
use yggdrasil_db::{MigrationSet, TenantSlug};
use yggdrasil_ui::server::{
    BackendFuture, INVALID_TENANT_SLUG, NewPlatformAdmin, NewTenant, STEP_COMPLETED, SetupBackend,
    SetupFuture, SetupOutcome, SetupStep, TENANT_EXISTS, USERNAME_TAKEN, WEAK_PASSWORD,
};

pub const SETUP_PATH_PREFIX: &str = "/setup";

pub async fn setup_mode_redirect(request: Request, next: Next) -> Result<Response, StatusCode> {
    let path = request.uri().path();
    // `/healthz` (match esatto) resta raggiungibile: i probe di liveness
    // devono funzionare anche prima del bootstrap.
    // Gli asset della UI web (`/pkg/*`, `/fonts/*`) servono anche alle
    // pagine del wizard.
    if path == SETUP_PATH_PREFIX
        || path.starts_with("/setup/")
        || path == crate::HEALTH_PATH
        || path.starts_with(crate::ui::PKG_PATH_PREFIX)
        || path.starts_with(crate::ui::FONTS_PATH_PREFIX)
    {
        return Ok(next.run(request).await);
    }
    Ok(Redirect::temporary(SETUP_PATH_PREFIX).into_response())
}

/// Ricalcola lo step corrente del wizard a ogni GET, ispezionando lo stato
/// reale su MongoDB (nessuno stato di sessione/wizard dedicato): finché non
/// esiste un platform admin si resta allo step 1, poi finché non esiste
/// almeno un tenant attivo si resta allo step 2, altrimenti si passa allo
/// step di configurazione. Fail-closed: qualunque errore reale di query Mongo
/// diventa un 500 esplicito, mai un default silenzioso (in precedenza
/// `.unwrap_or(0)`/`.unwrap_or_default()` avrebbero fatto ripartire il wizard
/// dallo step 1 in caso di errore transitorio di Mongo, permettendo una
/// rincreazione/escalation indesiderata).
async fn current_step(state: &AppState) -> Result<&'static str, StatusCode> {
    let admin_count = state
        .mongo
        .control()
        .collection::<mongodb::bson::Document>(
            yggdrasil_auth::platform_admin::PLATFORM_ADMINS_COLLECTION,
        )
        .count_documents(mongodb::bson::doc! {})
        .await
        .map_err(|error| {
            tracing::error!("errore interno: {error}");
            StatusCode::INTERNAL_SERVER_ERROR
        })?;
    if admin_count == 0 {
        return Ok("/setup/platform-admin");
    }

    let active_tenants = yggdrasil_db::list_active_tenants(&state.mongo)
        .await
        .map_err(|error| {
            tracing::error!("errore interno: {error}");
            StatusCode::INTERNAL_SERVER_ERROR
        })?;
    if active_tenants.is_empty() {
        return Ok("/setup/tenant");
    }

    // Quarto ramo: verifica se `platform_config` esiste già. Il risultato di
    // questa query non cambia lo step ritornato (resta comunque
    // "/setup/config" in entrambi i casi): a differenza degli step 1 e 2, il
    // POST di questo step è idempotente (upsert, vedi `config_step`), quindi
    // anche a wizard "concluso" un GET su questo step deve continuare a
    // mostrare la form invece di essere bloccato da una guardia 409 — la
    // guardia di step in `config_step`/`config_step_form` richiede solo che
    // il valore ritornato qui sia `"/setup/config"`, il che resta sempre vero
    // una volta che platform admin e tenant esistono, esistesse già o no
    // `platform_config`.
    let _platform_config_exists = state
        .mongo
        .control()
        .collection::<mongodb::bson::Document>("platform_config")
        .count_documents(mongodb::bson::doc! { "_id": "asterisk" })
        .await
        .map_err(|error| {
            tracing::error!("errore interno: {error}");
            StatusCode::INTERNAL_SERVER_ERROR
        })?
        > 0;

    Ok("/setup/config")
}

/// Pagina HTML leggibile mostrata quando un GET arriva su uno step del
/// wizard diverso da quello corrente: un umano sta leggendo questa pagina in
/// un browser, quindi un link cliccabile verso lo step giusto è più utile di
/// un nudo errore HTTP.
fn wrong_step_page(current: &str) -> Response {
    Html(format!(
        "<html><body><p>Questo step del wizard non è quello corrente. \
         Step corrente: <a href=\"{current}\">{current}</a></p></body></html>"
    ))
    .into_response()
}

// `document.currentScript` è sempre `null` dentro un event handler `onclick`
// (per specifica, non solo durante l'esecuzione diretta di un tag <script>),
// quindi non è utilizzabile qui. In più il campo password è annidato DENTRO
// il <label>, non un suo fratello: `previousElementSibling` del pulsante
// punterebbe comunque al <label>, non all'<input>. Un selettore esplicito sul
// nome del campo (che nel markup generato è sempre `password`, vedi
// `platform_admin_form_html`/`tenant_form_html`) evita entrambi i problemi.
const RANDOM_PASSWORD_JS: &str = "var f = document.querySelector('input[name=\"password\"]'); \
    f.value = Math.random().toString(36).slice(2) + Math.random().toString(36).slice(2);";
const TOGGLE_VISIBILITY_JS: &str = "var f = document.querySelector('input[name=\"password\"]'); \
    f.type = (f.type === 'password') ? 'text' : 'password';";

fn platform_admin_form_html() -> String {
    format!(
        r#"<html><body>
<h1>Setup — amministratore piattaforma</h1>
<form method="post" action="/setup/platform-admin">
  <label>Nome visualizzato <input type="text" name="display_name" required></label><br>
  <label>Username <input type="text" name="username" required></label><br>
  <label>Email (opzionale) <input type="email" name="email"></label><br>
  <label>Password <input type="password" name="password" required></label>
  <button type="button" onclick="{RANDOM_PASSWORD_JS}">Genera password casuale</button>
  <button type="button" onclick="{TOGGLE_VISIBILITY_JS}">Mostra/Nascondi</button><br>
  <button type="submit">Crea amministratore piattaforma</button>
</form>
</body></html>"#
    )
}

fn tenant_form_html() -> String {
    format!(
        r#"<html><body>
<h1>Setup — tenant iniziale</h1>
<form method="post" action="/setup/tenant">
  <label>Slug tenant <input type="text" name="tenant_slug" required></label><br>
  <label>Nome tenant <input type="text" name="tenant_name" required></label><br>
  <label>Nome visualizzato admin <input type="text" name="display_name" required></label><br>
  <label>Username admin <input type="text" name="username" required></label><br>
  <label>Email (opzionale) <input type="email" name="email"></label><br>
  <label>Password <input type="password" name="password" required></label>
  <button type="button" onclick="{RANDOM_PASSWORD_JS}">Genera password casuale</button>
  <button type="button" onclick="{TOGGLE_VISIBILITY_JS}">Mostra/Nascondi</button><br>
  <button type="submit">Crea tenant e amministratore</button>
</form>
</body></html>"#
    )
}

fn config_form_html() -> String {
    r#"<html><body>
<h1>Setup — configurazione di base</h1>
<form method="post" action="/setup/config">
  <button type="submit">Scrivi configurazione di base</button>
</form>
</body></html>"#
        .to_string()
}

async fn platform_admin_step_form(State(state): State<AppState>) -> Response {
    match current_step(&state).await {
        Ok("/setup/platform-admin") => {}
        Ok(other) => return wrong_step_page(other),
        Err(status) => return status.into_response(),
    }
    Html(platform_admin_form_html()).into_response()
}

async fn tenant_step_form(State(state): State<AppState>) -> Response {
    match current_step(&state).await {
        Ok("/setup/tenant") => {}
        Ok(other) => return wrong_step_page(other),
        Err(status) => return status.into_response(),
    }
    Html(tenant_form_html()).into_response()
}

async fn config_step_form(State(state): State<AppState>) -> Response {
    match current_step(&state).await {
        Ok("/setup/config") => {}
        Ok(other) => return wrong_step_page(other),
        Err(status) => return status.into_response(),
    }
    Html(config_form_html()).into_response()
}

fn normalize_email(email: Option<&str>) -> Option<&str> {
    match email {
        Some("") | None => None,
        Some(other) => Some(other),
    }
}

/// Esito negativo di un passo del wizard, con lo stesso stato HTTP e lo
/// stesso messaggio degli handler POST di sempre.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StepError {
    /// Il passo non è quello corrente (409).
    AlreadyCompleted,
    /// Nome utente già usato (400).
    UsernameTaken,
    /// Password più corta di 8 caratteri (400).
    WeakPassword,
    /// Slug del tenant non valido (400).
    InvalidTenantSlug,
    /// Esiste già un tenant con quello slug, in qualunque stato (409).
    TenantExists,
    /// Errore interno (MongoDB, migrazioni): 500 senza corpo per gli
    /// handler, il dettaglio è già nel log.
    Internal,
}

impl StepError {
    /// Stato HTTP della risposta.
    pub fn status(self) -> StatusCode {
        match self {
            StepError::AlreadyCompleted | StepError::TenantExists => StatusCode::CONFLICT,
            StepError::UsernameTaken | StepError::WeakPassword | StepError::InvalidTenantSlug => {
                StatusCode::BAD_REQUEST
            }
            StepError::Internal => StatusCode::INTERNAL_SERVER_ERROR,
        }
    }

    /// Messaggio per l'operatore (`None` per un errore interno). Le costanti
    /// stanno nel crate della UI, che le mostra (allowlist dei messaggi).
    pub fn message(self) -> Option<&'static str> {
        match self {
            StepError::AlreadyCompleted => Some(STEP_COMPLETED),
            StepError::UsernameTaken => Some(USERNAME_TAKEN),
            StepError::WeakPassword => Some(WEAK_PASSWORD),
            StepError::InvalidTenantSlug => Some(INVALID_TENANT_SLUG),
            StepError::TenantExists => Some(TENANT_EXISTS),
            StepError::Internal => None,
        }
    }

    /// Risposta di un handler POST: stato e messaggio HTML, oppure 500 senza
    /// corpo per un errore interno (comportamento di sempre).
    fn into_response(self) -> Response {
        match self.message() {
            Some(message) => (self.status(), Html(message)).into_response(),
            None => self.status().into_response(),
        }
    }
}

fn step_internal(error: impl std::fmt::Display) -> StepError {
    tracing::error!("errore interno: {error}");
    StepError::Internal
}

/// Il passo corrente è `expected`, altrimenti [`StepError::AlreadyCompleted`]
/// (guardia di step: un passo già fatto non si ripete, anche con dati
/// diversi).
async fn require_step(state: &AppState, expected: &str) -> Result<(), StepError> {
    match current_step(state).await {
        Ok(step) if step == expected => Ok(()),
        Ok(_) => Err(StepError::AlreadyCompleted),
        Err(_) => Err(StepError::Internal),
    }
}

/// Dati del passo 1 (form dell'handler POST e argomenti della server
/// function).
#[derive(Debug, Deserialize)]
pub struct PlatformAdminStepForm {
    pub display_name: String,
    pub username: String,
    pub email: Option<String>,
    pub password: String,
}

/// Passo 1: crea l'amministratore della piattaforma. Usato da
/// `POST /setup/platform-admin` e dalla server function
/// `setup_create_platform_admin`.
pub async fn create_platform_admin_step(
    state: &AppState,
    form: &PlatformAdminStepForm,
) -> Result<(), StepError> {
    require_step(state, "/setup/platform-admin").await?;

    yggdrasil_db::apply_pending(
        &state.mongo.control(),
        &yggdrasil_auth::platform_admin::PLATFORM_ADMIN_MIGRATIONS,
    )
    .await
    .map_err(step_internal)?;

    match yggdrasil_auth::platform_admin::create_platform_admin(
        &state.mongo.control(),
        &form.display_name,
        &form.username,
        normalize_email(form.email.as_deref()),
        &form.password,
    )
    .await
    {
        Ok(_) => Ok(()),
        Err(yggdrasil_auth::AuthError::UsernameTaken) => Err(StepError::UsernameTaken),
        Err(yggdrasil_auth::AuthError::WeakPassword) => Err(StepError::WeakPassword),
        Err(error) => Err(step_internal(error)),
    }
}

async fn platform_admin_step(
    State(state): State<AppState>,
    headers: HeaderMap,
    uri: Uri,
    Form(form): Form<PlatformAdminStepForm>,
) -> Response {
    if let Some(rejection) = cross_site_rejection(&headers, &uri) {
        return rejection;
    }
    match create_platform_admin_step(&state, &form).await {
        Ok(()) => (StatusCode::OK, Html("platform admin creato")).into_response(),
        Err(error) => error.into_response(),
    }
}

/// Dati del passo 2 (form dell'handler POST e argomenti della server
/// function).
#[derive(Debug, Deserialize)]
pub struct TenantStepForm {
    pub tenant_slug: String,
    pub tenant_name: String,
    pub display_name: String,
    pub username: String,
    pub email: Option<String>,
    pub password: String,
}

const EMPTY_CONTROL_MIGRATIONS: MigrationSet = MigrationSet {
    owner: "yggdrasil-server-setup-control",
    steps: &[],
};

/// Passo 2: crea il tenant iniziale e il suo amministratore (ruolo
/// `tenant-admin`). Usato da `POST /setup/tenant` e dalla server function
/// `setup_create_tenant`.
pub async fn create_tenant_step(state: &AppState, form: &TenantStepForm) -> Result<(), StepError> {
    require_step(state, "/setup/tenant").await?;

    let slug = TenantSlug::parse(&form.tenant_slug).map_err(|_| StepError::InvalidTenantSlug)?;

    // Difesa in profondità, indipendente dalla guardia di step sopra: rifiuta
    // esplicitamente uno slug già esistente in qualunque stato (non solo
    // `Active`, che `list_active_tenants` non conterebbe comunque) — copre il
    // caso limite di un tenant `Provisioning`/`Suspended` residuo.
    if yggdrasil_db::get_tenant(&state.mongo, &slug)
        .await
        .map_err(step_internal)?
        .is_some()
    {
        return Err(StepError::TenantExists);
    }

    // Tutte le validazioni a fallimento prevedibile (password debole, username
    // già in uso) devono avvenire PRIMA di `provision_tenant`, che è l'unica
    // operazione qui sotto a mutare lo stato del tenant a `Active`. Se
    // `provision_tenant` girasse prima e una di queste validazioni fallisse
    // dopo, il tenant resterebbe `Active` con zero utenti: la guardia di step
    // sopra farebbe allora risultare questo stesso step "già completato" a un
    // ritentativo, un vicolo cieco senza intervento manuale su Mongo.
    if form.password.chars().count() < 8 {
        return Err(StepError::WeakPassword);
    }

    // Solo un handle, nessuna I/O: sicuro da ottenere anche prima che il
    // tenant sia provisionato.
    let tenant_db = state.mongo.tenant(&slug);
    yggdrasil_db::apply_pending(&tenant_db, &yggdrasil_auth::user::USER_MIGRATIONS)
        .await
        .map_err(step_internal)?;
    if yggdrasil_auth::user::find_user_by_username(&tenant_db, &form.username)
        .await
        .map_err(step_internal)?
        .is_some()
    {
        return Err(StepError::UsernameTaken);
    }

    yggdrasil_db::provision_tenant(
        &state.mongo,
        slug.clone(),
        &form.tenant_name,
        &EMPTY_CONTROL_MIGRATIONS,
        &yggdrasil_acl::SEED_MIGRATIONS,
    )
    .await
    .map_err(step_internal)?;

    // A questo punto i controlli prevedibili sono già passati: `create_user`
    // dovrebbe sempre riuscire, salvo una race condition TOCTOU sullo
    // username (rischio residuo noto per un wizard a operatore singolo,
    // coerente con la nota di concorrenza già presente sopra `provision_tenant`).
    // Il match sotto resta com'è come difesa in profondità.
    let user = match yggdrasil_auth::user::create_user(
        &tenant_db,
        &form.display_name,
        &form.username,
        normalize_email(form.email.as_deref()),
        &form.password,
    )
    .await
    {
        Ok(user) => user,
        Err(yggdrasil_auth::AuthError::UsernameTaken) => return Err(StepError::UsernameTaken),
        Err(yggdrasil_auth::AuthError::WeakPassword) => return Err(StepError::WeakPassword),
        Err(error) => return Err(step_internal(error)),
    };

    yggdrasil_acl::assign_roles(
        &state.mongo,
        &slug,
        &user.user_id,
        vec!["tenant-admin".to_string()],
    )
    .await
    .map_err(step_internal)?;
    Ok(())
}

async fn tenant_step(
    State(state): State<AppState>,
    headers: HeaderMap,
    uri: Uri,
    Form(form): Form<TenantStepForm>,
) -> Response {
    if let Some(rejection) = cross_site_rejection(&headers, &uri) {
        return rejection;
    }
    match create_tenant_step(&state, &form).await {
        Ok(()) => (StatusCode::OK, Html("tenant e amministratore creati")).into_response(),
        Err(error) => error.into_response(),
    }
}

/// Passo 3: scrive `platform_config` (upsert idempotente) e cancella il
/// token di shutdown: il servizio si ferma e va riavviato. Usato da
/// `POST /setup/config` e dalla server function `setup_save_config`.
pub async fn save_config_step(
    state: &AppState,
    release: Option<&crate::AsteriskRelease>,
) -> Result<SetupOutcome, StepError> {
    require_step(state, "/setup/config").await?;

    let (download_url, version, public_keys) = match release {
        Some(release) => (
            release.download_url.clone(),
            release.version.clone(),
            release.public_keys.clone(),
        ),
        None => (String::new(), String::new(), Vec::new()),
    };

    let doc = mongodb::bson::doc! {
        "_id": "asterisk",
        "data_dir": "/var/lib/yggdrasil/asterisk",
        "config_dir": "/etc/yggdrasil/asterisk",
        "download_url": download_url,
        "public_keys": public_keys,
        "version": version,
        "ari_port": 8088i32,
        "ari_username": uuid::Uuid::new_v4().to_string(),
        "ari_password": uuid::Uuid::new_v4().to_string(),
        "health_check_interval_secs": 10i64,
        "max_consecutive_health_check_failures": 3i32,
        "restart_backoff": {
            "initial_delay_secs": 1i64,
            "max_delay_secs": 30i64,
            "multiplier": 2.0,
        },
    };
    // Upsert idempotente: un secondo POST (es. un doppio submit, o un
    // ripristino dopo un riavvio prematuro) ri-scrive lo stesso documento
    // invece di fallire con 500 per chiave duplicata.
    state
        .mongo
        .control()
        .collection::<mongodb::bson::Document>("platform_config")
        .replace_one(mongodb::bson::doc! { "_id": "asterisk" }, doc)
        .upsert(true)
        .await
        .map_err(step_internal)?;
    state.shutdown.cancel();
    Ok(if release.is_some() {
        SetupOutcome::Restart
    } else {
        SetupOutcome::ManualUpdate
    })
}

async fn config_step(
    state: AppState,
    release: Option<crate::AsteriskRelease>,
    headers: HeaderMap,
    uri: Uri,
) -> Response {
    if let Some(rejection) = cross_site_rejection(&headers, &uri) {
        return rejection;
    }
    match save_config_step(&state, release.as_ref()).await {
        Ok(outcome) => (StatusCode::OK, Html(outcome.message())).into_response(),
        Err(error) => error.into_response(),
    }
}

/// 403 "Accesso negato" (senza dati né cookie) per un POST del wizard da
/// un'altra origine ([`crate::ui_auth::cross_site_headers`]).
fn cross_site_rejection(headers: &HeaderMap, uri: &Uri) -> Option<Response> {
    if crate::ui_auth::cross_site_headers(headers, uri) {
        tracing::warn!(
            "passo del wizard {} da un'altra origine: rifiutato",
            uri.path()
        );
        return Some(crate::ui_auth::forbidden_response());
    }
    None
}

/// Marcatore della modalità setup nel contesto di Leptos, fornito solo dal
/// router del wizard ([`setup_app`], [`wizard_router_with_release`]), con la
/// release di Asterisk da scrivere al passo 3. Senza, le server function del
/// wizard rifiutano (403): fuori dalla modalità setup non creano nulla anche
/// se una guardia mancasse.
#[derive(Debug, Clone)]
pub struct SetupMode {
    pub release: Option<crate::AsteriskRelease>,
}

/// Percorsi delle server function del wizard (voci di
/// `ui_auth::UI_SERVER_FNS` con accesso `SetupMode`).
pub const PLATFORM_ADMIN_FN: &str = "/setup/api/setup_create_platform_admin";
pub const TENANT_FN: &str = "/setup/api/setup_create_tenant";
pub const CONFIG_FN: &str = "/setup/api/setup_save_config";

/// Controllo d'accesso all'inizio di una server function del wizard: stato
/// dell'app e [`SetupMode`] dal contesto. Fuori dalla modalità setup 403 (o
/// 303 con l'errore per un form senza JavaScript).
pub async fn require_setup_mode(
    function: &'static str,
) -> Result<(AppState, SetupMode), ServerFnError> {
    let page = LoginPage::Setup(function);
    let Some(mode) = use_context::<SetupMode>() else {
        tracing::warn!("server function del wizard {function} fuori dalla modalità setup");
        return Err(server_fn_failure(
            StatusCode::FORBIDDEN,
            crate::ui_auth::ACCESS_DENIED,
            page,
        ));
    };
    let Some(state) = use_context::<AppState>() else {
        tracing::error!("AppState assente dal contesto della server function");
        return Err(server_fn_failure(
            StatusCode::SERVICE_UNAVAILABLE,
            crate::ui_auth::SERVICE_UNAVAILABLE,
            page,
        ));
    };
    Ok((state, mode))
}

/// Errore di un passo verso il browser: stato e messaggio degli handler; un
/// errore interno diventa 503 con il messaggio generico.
fn step_failure(error: StepError, function: &'static str) -> ServerFnError {
    let page = LoginPage::Setup(function);
    match error.message() {
        Some(message) => server_fn_failure(error.status(), message, page),
        None => server_fn_failure(
            StatusCode::SERVICE_UNAVAILABLE,
            crate::ui_auth::SERVICE_UNAVAILABLE,
            page,
        ),
    }
}

/// Implementazione delle server function del wizard di `yggdrasil_ui`.
pub const SETUP_BACKEND: SetupBackend = SetupBackend {
    create_platform_admin: create_platform_admin_backend,
    create_tenant: create_tenant_backend,
    save_config: save_config_backend,
};

fn create_platform_admin_backend(input: NewPlatformAdmin) -> BackendFuture {
    Box::pin(async move {
        let (state, _) = require_setup_mode(PLATFORM_ADMIN_FN).await?;
        let form = PlatformAdminStepForm {
            display_name: input.display_name,
            username: input.username,
            email: Some(input.email),
            password: input.password,
        };
        create_platform_admin_step(&state, &form)
            .await
            .map_err(|error| step_failure(error, PLATFORM_ADMIN_FN))?;
        crate::ui_auth::redirect_after(SETUP_PATH_PREFIX);
        Ok(())
    })
}

fn create_tenant_backend(input: NewTenant) -> BackendFuture {
    Box::pin(async move {
        let (state, _) = require_setup_mode(TENANT_FN).await?;
        let form = TenantStepForm {
            tenant_slug: input.tenant_slug,
            tenant_name: input.tenant_name,
            display_name: input.display_name,
            username: input.username,
            email: Some(input.email),
            password: input.password,
        };
        create_tenant_step(&state, &form)
            .await
            .map_err(|error| step_failure(error, TENANT_FN))?;
        crate::ui_auth::redirect_after(SETUP_PATH_PREFIX);
        Ok(())
    })
}

/// Passo 3 dalla UI. Dal client restituisce l'esito, che la pagina mostra
/// senza ricaricare (il servizio si sta fermando). Da un form senza
/// JavaScript 303 verso `/setup?esito=…`, che mostra lo stesso messaggio se
/// il servizio risponde ancora.
fn save_config_backend() -> SetupFuture {
    Box::pin(async move {
        let (state, mode) = require_setup_mode(CONFIG_FN).await?;
        let outcome = save_config_step(&state, mode.release.as_ref())
            .await
            .map_err(|error| step_failure(error, CONFIG_FN))?;
        if crate::ui_auth::plain_form_post() {
            crate::ui_auth::redirect_after(&format!(
                "{SETUP_PATH_PREFIX}?esito={}",
                outcome.query_value()
            ));
        }
        Ok(outcome)
    })
}

/// Passo corrente come [`SetupStep`] per la pagina del wizard.
fn step_of(path: &str) -> SetupStep {
    match path {
        "/setup/platform-admin" => SetupStep::PlatformAdmin,
        "/setup/tenant" => SetupStep::Tenant,
        _ => SetupStep::Config,
    }
}

/// Guardia del wizard in Leptos (pagina `/setup` e server function
/// `/setup/api/*`), montata con `route_layer` da [`wizard_router_with_release`].
///
/// - `/setup`: solo GET/HEAD (altrimenti 405); calcola il passo corrente e lo
///   aggiunge alla richiesta; MongoDB che non risponde: 503 temato.
/// - Server function dichiarata con accesso `SetupMode`: controllo d'origine
///   (403 senza dati da un'altra origine), poi la funzione.
/// - Qualunque altra pagina o server function montata da Leptos: redirect a
///   `/setup`, come [`setup_mode_redirect`].
async fn setup_guard(State(state): State<AppState>, request: Request, next: Next) -> Response {
    let path = request
        .extensions()
        .get::<MatchedPath>()
        .map(|matched| matched.as_str().to_string())
        .unwrap_or_default();
    if path == SETUP_PATH_PREFIX {
        if request.method() != Method::GET && request.method() != Method::HEAD {
            return (
                StatusCode::METHOD_NOT_ALLOWED,
                [(header::ALLOW, "GET, HEAD")],
            )
                .into_response();
        }
        let step = match current_step(&state).await {
            Ok(step) => step_of(step),
            Err(_) => return crate::ui_auth::unavailable_response(),
        };
        let mut request = request;
        request.extensions_mut().insert(step);
        return next.run(request).await;
    }
    let setup_function = crate::ui_auth::declared_server_fn(&path)
        .is_some_and(|function| matches!(function.access, UiAccess::SetupMode));
    if !setup_function {
        return Redirect::temporary(SETUP_PATH_PREFIX).into_response();
    }
    if crate::ui_auth::cross_site_request(&request) {
        tracing::warn!("server function {path} chiamata da un'altra origine: rifiutata");
        return crate::ui_auth::forbidden_response();
    }
    next.run(request).await
}

/// Contesto di Leptos del wizard: stato dell'app, backend delle server
/// function, marcatore [`SetupMode`] e il passo corrente calcolato dalla
/// guardia (dalle estensioni della richiesta).
fn provide_setup_context(state: &AppState, mode: &SetupMode) {
    provide_context(state.clone());
    provide_context(SETUP_BACKEND);
    provide_context(mode.clone());
    let step = use_context::<axum::http::request::Parts>()
        .and_then(|parts| parts.extensions.get::<SetupStep>().copied());
    if let Some(step) = step {
        provide_context(step);
    }
}

pub fn wizard_router(state: AppState) -> Router {
    wizard_router_with_release(state, None)
}

/// Il wizard: la pagina di Leptos `/setup` con le sue server function
/// (`/setup/api/*`) dietro [`setup_guard`], più le rotte GET/POST dei singoli
/// passi (`/setup/platform-admin`, `/setup/tenant`, `/setup/config`).
pub fn wizard_router_with_release(
    state: AppState,
    release: Option<crate::AsteriskRelease>,
) -> Router {
    let config_release = release.clone();
    let steps = Router::new()
        .route(
            "/setup/platform-admin",
            get(platform_admin_step_form).post(platform_admin_step),
        )
        .route("/setup/tenant", get(tenant_step_form).post(tenant_step))
        .route(
            "/setup/config",
            get(config_step_form).post(
                move |State(state): State<AppState>, headers: HeaderMap, uri: Uri| {
                    config_step(state, config_release.clone(), headers, uri)
                },
            ),
        )
        .with_state(state.clone());

    let options = crate::ui::leptos_options();
    let routes = generate_route_list(yggdrasil_ui::App)
        .into_iter()
        .filter(|listing| listing.path() == SETUP_PATH_PREFIX)
        .collect();
    let shell_options = options.clone();
    let context_state = state.clone();
    let mode = SetupMode { release };
    let page = Router::new()
        .leptos_routes_with_context(
            &options,
            routes,
            move || provide_setup_context(&context_state, &mode),
            move || yggdrasil_ui::shell(shell_options.clone()),
        )
        .with_state(options)
        .route_layer(axum::middleware::from_fn_with_state(state, setup_guard));

    steps.merge(page)
}

/// Router completo della modalità setup (piattaforma non ancora
/// inizializzata): il wizard, `/healthz` e, della UI web, solo gli asset;
/// ogni altro percorso rimanda a `/setup` ([`setup_mode_redirect`]).
pub fn setup_app(state: AppState, release: Option<crate::AsteriskRelease>) -> Router {
    wizard_router_with_release(state, release)
        .merge(crate::health_router())
        .merge(crate::ui::assets_router())
        .layer(axum::middleware::from_fn(setup_mode_redirect))
}
