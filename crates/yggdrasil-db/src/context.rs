use crate::{error::DbError, slug::TenantSlug};
use mongodb::{Client, Database};

pub struct MongoContext {
    client: Client,
}

impl MongoContext {
    pub async fn connect(uri: &str) -> Result<Self, DbError> {
        let client = Client::with_uri_str(uri).await?;
        Ok(Self { client })
    }

    /// Contesto su un client già configurato (per esempio con un gestore
    /// degli eventi dei comandi, nei test che contano le letture).
    pub fn from_client(client: Client) -> Self {
        Self { client }
    }

    /// Verifica che MongoDB risponda a `{ ping: 1 }` sul database di controllo
    /// entro `timeout`. Alla scadenza ritorna un errore di connessione.
    pub async fn ping(&self, timeout: std::time::Duration) -> Result<(), DbError> {
        let control = self.control();
        let command = control.run_command(mongodb::bson::doc! { "ping": 1 });
        match tokio::time::timeout(timeout, command).await {
            Ok(outcome) => outcome.map(|_| ()).map_err(DbError::from),
            Err(_) => Err(DbError::from(mongodb::error::Error::from(
                std::io::Error::new(
                    std::io::ErrorKind::TimedOut,
                    format!("ping di MongoDB senza risposta entro {timeout:?}"),
                ),
            ))),
        }
    }

    pub fn control(&self) -> Database {
        self.client.database("yggdrasil_control")
    }

    pub fn tenant(&self, slug: &TenantSlug) -> Database {
        self.client.database(&slug.database_name())
    }
}
