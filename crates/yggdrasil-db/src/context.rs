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

    pub fn control(&self) -> Database {
        self.client.database("yggdrasil_control")
    }

    pub fn tenant(&self, slug: &TenantSlug) -> Database {
        self.client.database(&slug.database_name())
    }
}
