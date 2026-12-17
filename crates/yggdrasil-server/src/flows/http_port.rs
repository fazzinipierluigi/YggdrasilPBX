//! Porte della rete e del portafoglio del motore (spec §12): la richiesta
//! passa da [`crate::webhooks::net::send_step`] (stessi controlli dei
//! webhook), il segreto da [`Vault::resolve`] al momento del passo.

use crate::webhooks::WebhooksShared;
use crate::webhooks::net::send_step;
use futures::future::BoxFuture;
use mongodb::Database;
use std::time::Duration;
use yggdrasil_heimdall::error::StepErrorCode;
use yggdrasil_heimdall::http::{HttpReply, PreparedRequest};
use yggdrasil_heimdall::ports::{HttpPort, SecretPort};
use yggdrasil_vault::{SecretValue, Vault};

/// La rete in uscita del tenant `tenant`.
pub struct ServerHttp {
    pub shared: WebhooksShared,
    pub tenant: String,
}

impl HttpPort for ServerHttp {
    fn send(
        &self,
        request: PreparedRequest,
        timeout: Duration,
    ) -> BoxFuture<'_, Result<HttpReply, StepErrorCode>> {
        Box::pin(async move {
            // Per riferimento: i campi restano nella richiesta, che li azzera
            // cadendo subito dopo l'invio.
            let reply = send_step(&self.shared, &self.tenant, &request, timeout).await;
            drop(request);
            reply
        })
    }
}

/// Il portafoglio del tenant `slug`.
pub struct VaultSecrets {
    pub vault: Vault,
    pub db: Database,
    pub slug: String,
}

impl SecretPort for VaultSecrets {
    fn resolve<'a>(&'a self, id: &'a str) -> BoxFuture<'a, Result<SecretValue, ()>> {
        Box::pin(async move {
            self.vault
                .resolve(&self.db, &self.slug, id)
                .await
                .map_err(|error| {
                    // Il testo dell'errore non porta valori.
                    tracing::debug!(tenant = %self.slug, "attuatori: segreto non disponibile: {error}");
                })
        })
    }
}
