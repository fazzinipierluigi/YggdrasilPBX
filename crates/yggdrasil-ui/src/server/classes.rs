//! Server function delle pagine delle classi di servizio
//! (`/{t}/admin/classes`).
//!
//! Come per le altre pagine di gestione, il tenant è un argomento e il
//! backend (`yggdrasil_server::ui_classes`) controlla il permesso su quel
//! tenant prima di leggere qualunque dato: le classi si vedono con
//! `Routes: Elenco` e si gestiscono con `Routes: Scrittura`.

use super::manage::ManageError;
use leptos::prelude::*;
use serde::{Deserialize, Serialize};

/// Riga dell'elenco delle classi di servizio. `allowed_routes` contiene solo
/// le rotte in uscita che esistono ancora.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Hash)]
pub struct ClassRow {
    pub name: String,
    pub description: Option<String>,
    pub allowed_routes: Vec<String>,
}

/// Dettaglio di una classe (risposta di [`class_get`]): i dati della classe
/// e gli interni che la usano. I numeri degli interni solo a chi ha
/// `Extensions: Elenco`; agli altri quanti sono (`hidden_extensions`, con
/// l'elenco vuoto).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClassDetail {
    pub name: String,
    pub description: Option<String>,
    pub allowed_routes: Vec<String>,
    pub extensions: Vec<String>,
    pub hidden_extensions: u32,
}

/// Rotta in uscita che una classe può permettere: il nome e il pattern dei
/// numeri che raggiunge.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RouteOption {
    pub name: String,
    pub pattern: String,
}

/// Dati del modulo di una classe. `allowed_routes`: i nomi delle rotte
/// separati da virgole (come i membri di una coda, vedi
/// [`super::parse_members`]); descrizione vuota: nessuna.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClassInput {
    pub name: String,
    pub description: String,
    pub allowed_routes: String,
}

/// Elenco delle classi di servizio del tenant. Accesso dichiarato:
/// `Routes: Elenco`.
#[server(prefix = "/api", endpoint = "classes_list")]
pub async fn classes_list(tenant: String) -> Result<Vec<ClassRow>, ManageError> {
    (super::manage::manage_backend()?.classes_list)(tenant).await
}

/// Dettaglio di una classe; `None` se non esiste. Accesso dichiarato:
/// `Routes: Elenco` (le classi "si vedono con Elenco", come dice la spec).
#[server(prefix = "/api", endpoint = "class_get")]
pub async fn class_get(tenant: String, name: String) -> Result<Option<ClassDetail>, ManageError> {
    (super::manage::manage_backend()?.class_get)(tenant, name).await
}

/// Rotte in uscita da proporre nel modulo di una classe. Accesso
/// dichiarato: `Routes: Scrittura` (servono solo a modificare).
#[server(prefix = "/api", endpoint = "class_route_options")]
pub async fn class_route_options(tenant: String) -> Result<Vec<RouteOption>, ManageError> {
    (super::manage::manage_backend()?.class_route_options)(tenant).await
}

/// Crea la classe e porta alla sua pagina. Accesso dichiarato:
/// `Routes: Scrittura`.
#[server(prefix = "/api", endpoint = "class_create")]
pub async fn class_create(
    tenant: String,
    name: String,
    description: String,
    allowed_routes: String,
) -> Result<(), ManageError> {
    (super::manage::manage_backend()?.class_create)(
        tenant,
        ClassInput {
            name,
            description,
            allowed_routes,
        },
    )
    .await
}

/// Modifica descrizione e rotte permesse della classe `name` (il nome non
/// cambia: gli interni la citano per nome). Accesso dichiarato:
/// `Routes: Scrittura`.
#[server(prefix = "/api", endpoint = "class_update")]
pub async fn class_update(
    tenant: String,
    name: String,
    description: String,
    allowed_routes: String,
) -> Result<(), ManageError> {
    (super::manage::manage_backend()?.class_update)(
        tenant,
        ClassInput {
            name,
            description,
            allowed_routes,
        },
    )
    .await
}

/// Elimina la classe e torna all'elenco; una classe usata da interni non si
/// elimina. Accesso dichiarato: `Routes: Scrittura`.
#[server(prefix = "/api", endpoint = "class_delete")]
pub async fn class_delete(tenant: String, name: String) -> Result<(), ManageError> {
    (super::manage::manage_backend()?.class_delete)(tenant, name).await
}
