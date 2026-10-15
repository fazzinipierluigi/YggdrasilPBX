//! Setup mode: quando la piattaforma non è ancora bootstrapped
//! (`yggdrasil_auth::bootstrap::is_platform_bootstrapped` ritorna `Ok(false)`),
//! `main.rs` monta solo un router minimale con questo middleware, che
//! reindirizza ogni richiesta non diretta a [`SETUP_PATH_PREFIX`] verso il
//! wizard di primo avvio. Il wizard espone, per ciascuno dei tre step (platform
//! admin, tenant iniziale, configurazione Asterisk), sia una rotta GET (form
//! HTML minimale, nessun motore di template) sia la rotta POST che esegue
//! l'azione dello step.

use crate::tenant::AppState;
use axum::Form;
use axum::Router;
use axum::extract::{Request, State};
use axum::http::StatusCode;
use axum::middleware::Next;
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum::routing::get;
use serde::Deserialize;
use yggdrasil_db::{MigrationSet, TenantSlug};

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

async fn setup_status(State(state): State<AppState>) -> Response {
    match current_step(&state).await {
        Ok(step) => Html(format!(
            "<html><body><p>Prossimo step del wizard: <a href=\"{step}\">{step}</a></p></body></html>"
        ))
        .into_response(),
        Err(status) => status.into_response(),
    }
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

#[derive(Debug, Deserialize)]
struct PlatformAdminStepForm {
    display_name: String,
    username: String,
    email: Option<String>,
    password: String,
}

async fn platform_admin_step(
    State(state): State<AppState>,
    Form(form): Form<PlatformAdminStepForm>,
) -> Response {
    match current_step(&state).await {
        Ok("/setup/platform-admin") => {}
        Ok(_) => {
            return (
                StatusCode::CONFLICT,
                Html("questo step del wizard è già stato completato"),
            )
                .into_response();
        }
        Err(status) => return status.into_response(),
    }

    if let Err(error) = yggdrasil_db::apply_pending(
        &state.mongo.control(),
        &yggdrasil_auth::platform_admin::PLATFORM_ADMIN_MIGRATIONS,
    )
    .await
    {
        tracing::error!("errore interno: {error}");
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    }

    match yggdrasil_auth::platform_admin::create_platform_admin(
        &state.mongo.control(),
        &form.display_name,
        &form.username,
        normalize_email(form.email.as_deref()),
        &form.password,
    )
    .await
    {
        Ok(_) => (StatusCode::OK, Html("platform admin creato")).into_response(),
        Err(yggdrasil_auth::AuthError::UsernameTaken) => {
            (StatusCode::BAD_REQUEST, Html("username già in uso")).into_response()
        }
        Err(yggdrasil_auth::AuthError::WeakPassword) => (
            StatusCode::BAD_REQUEST,
            Html("password troppo corta (minimo 8 caratteri)"),
        )
            .into_response(),
        Err(error) => {
            tracing::error!("errore interno: {error}");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

#[derive(Debug, Deserialize)]
struct TenantStepForm {
    tenant_slug: String,
    tenant_name: String,
    display_name: String,
    username: String,
    email: Option<String>,
    password: String,
}

const EMPTY_CONTROL_MIGRATIONS: MigrationSet = MigrationSet {
    owner: "yggdrasil-server-setup-control",
    steps: &[],
};

async fn tenant_step(State(state): State<AppState>, Form(form): Form<TenantStepForm>) -> Response {
    match current_step(&state).await {
        Ok("/setup/tenant") => {}
        Ok(_) => {
            return (
                StatusCode::CONFLICT,
                Html("questo step del wizard è già stato completato"),
            )
                .into_response();
        }
        Err(status) => return status.into_response(),
    }

    let slug = match TenantSlug::parse(&form.tenant_slug) {
        Ok(slug) => slug,
        Err(_) => return (StatusCode::BAD_REQUEST, Html("slug tenant non valido")).into_response(),
    };

    // Difesa in profondità, indipendente dalla guardia di step sopra: rifiuta
    // esplicitamente uno slug già esistente in qualunque stato (non solo
    // `Active`, che `list_active_tenants` non conterebbe comunque) — copre il
    // caso limite di un tenant `Provisioning`/`Suspended` residuo.
    match yggdrasil_db::get_tenant(&state.mongo, &slug).await {
        Ok(Some(_)) => {
            return (
                StatusCode::CONFLICT,
                Html("esiste già un tenant con questo slug"),
            )
                .into_response();
        }
        Ok(None) => {}
        Err(error) => {
            tracing::error!("errore interno: {error}");
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        }
    }

    // Tutte le validazioni a fallimento prevedibile (password debole, username
    // già in uso) devono avvenire PRIMA di `provision_tenant`, che è l'unica
    // operazione qui sotto a mutare lo stato del tenant a `Active`. Se
    // `provision_tenant` girasse prima e una di queste validazioni fallisse
    // dopo, il tenant resterebbe `Active` con zero utenti: la guardia di step
    // sopra farebbe allora risultare questo stesso step "già completato" a un
    // ritentativo, un vicolo cieco senza intervento manuale su Mongo.
    if form.password.chars().count() < 8 {
        return (
            StatusCode::BAD_REQUEST,
            Html("password troppo corta (minimo 8 caratteri)"),
        )
            .into_response();
    }

    // Solo un handle, nessuna I/O: sicuro da ottenere anche prima che il
    // tenant sia provisionato.
    let tenant_db = state.mongo.tenant(&slug);
    if let Err(error) =
        yggdrasil_db::apply_pending(&tenant_db, &yggdrasil_auth::user::USER_MIGRATIONS).await
    {
        tracing::error!("errore interno: {error}");
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    }
    match yggdrasil_auth::user::find_user_by_username(&tenant_db, &form.username).await {
        Ok(Some(_)) => {
            return (StatusCode::BAD_REQUEST, Html("username già in uso")).into_response();
        }
        Ok(None) => {}
        Err(error) => {
            tracing::error!("errore interno: {error}");
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        }
    }

    if let Err(error) = yggdrasil_db::provision_tenant(
        &state.mongo,
        slug.clone(),
        &form.tenant_name,
        &EMPTY_CONTROL_MIGRATIONS,
        &yggdrasil_acl::SEED_MIGRATIONS,
    )
    .await
    {
        tracing::error!("errore interno: {error}");
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    }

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
        Err(yggdrasil_auth::AuthError::UsernameTaken) => {
            return (StatusCode::BAD_REQUEST, Html("username già in uso")).into_response();
        }
        Err(yggdrasil_auth::AuthError::WeakPassword) => {
            return (
                StatusCode::BAD_REQUEST,
                Html("password troppo corta (minimo 8 caratteri)"),
            )
                .into_response();
        }
        Err(error) => {
            tracing::error!("errore interno: {error}");
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        }
    };

    if let Err(error) = yggdrasil_acl::assign_roles(
        &state.mongo,
        &slug,
        &user.user_id,
        vec!["tenant-admin".to_string()],
    )
    .await
    {
        tracing::error!("errore interno: {error}");
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    }

    (StatusCode::OK, Html("tenant e amministratore creati")).into_response()
}

async fn config_step(state: AppState, release: Option<crate::AsteriskRelease>) -> Response {
    match current_step(&state).await {
        Ok("/setup/config") => {}
        Ok(_) => {
            return (
                StatusCode::CONFLICT,
                Html("questo step del wizard è già stato completato"),
            )
                .into_response();
        }
        Err(status) => return status.into_response(),
    }

    let (download_url, version, public_keys) = match &release {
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
    if let Err(error) = state
        .mongo
        .control()
        .collection::<mongodb::bson::Document>("platform_config")
        .replace_one(mongodb::bson::doc! { "_id": "asterisk" }, doc)
        .upsert(true)
        .await
    {
        tracing::error!("errore interno: {error}");
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    }
    state.shutdown.cancel();
    let message = if release.is_some() {
        "Setup completato. Riavvia il servizio per attivare tutti i sottosistemi."
    } else {
        "Setup completato. PRIMA di riavviare: aggiorna manualmente in MongoDB \
         (collezione platform_config, _id: asterisk) i campi download_url, public_keys \
         e version con valori reali — sono placeholder e il servizio non si avvierà \
         correttamente finché non li correggi. Poi riavvia il servizio per attivare \
         tutti i sottosistemi."
    };
    (StatusCode::OK, Html(message)).into_response()
}

pub fn wizard_router(state: AppState) -> Router {
    wizard_router_with_release(state, None)
}

pub fn wizard_router_with_release(
    state: AppState,
    release: Option<crate::AsteriskRelease>,
) -> Router {
    Router::new()
        .route("/setup", get(setup_status))
        .route(
            "/setup/platform-admin",
            get(platform_admin_step_form).post(platform_admin_step),
        )
        .route("/setup/tenant", get(tenant_step_form).post(tenant_step))
        .route(
            "/setup/config",
            get(config_step_form)
                .post(move |State(state): State<AppState>| config_step(state, release.clone())),
        )
        .with_state(state)
}
