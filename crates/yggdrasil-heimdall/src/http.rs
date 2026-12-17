//! Richiesta HTTP di un passo, preparata dal motore e spedita dalla porta
//! (spec §8.2, §9.2, §12).

use crate::compile::{CBody, CHttp};
use crate::error::StepErrorCode;
use crate::template::{Escape, UNRESERVED, form_encode};
use crate::vars::Vars;
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use percent_encoding::utf8_percent_encode;
use std::fmt;
use yggdrasil_vault::SecretValue;
use yggdrasil_wire::flow::{AuthMode, HttpMethod};
use zeroize::{Zeroize, Zeroizing};

/// Richiesta pronta: porta intestazioni e query con il valore del segreto,
/// quindi il suo `Debug` scrive solo metodo e origine.
pub struct PreparedRequest {
    pub method: HttpMethod,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Option<Vec<u8>>,
    pub content_type: Option<String>,
}

impl PreparedRequest {
    /// `schema://host[:porta]`, senza percorso né query.
    pub fn origin(&self) -> &str {
        origin_of(&self.url)
    }
}

/// Intestazioni, URL e corpo possono portare il valore del segreto: alla
/// caduta si azzerano. La porta (Task 6) deve consumare la richiesta per
/// riferimento o con `mem::take` dei campi, e lasciarla cadere appena
/// spedita, senza copiarne i valori in log o strutture di lunga vita.
impl Drop for PreparedRequest {
    fn drop(&mut self) {
        self.url.zeroize();
        for (_, value) in &mut self.headers {
            value.zeroize();
        }
        if let Some(body) = &mut self.body {
            body.zeroize();
        }
    }
}

impl fmt::Debug for PreparedRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PreparedRequest")
            .field("method", &method_str(self.method))
            .field("origin", &self.origin())
            .finish()
    }
}

/// Risposta: al più 256 KiB (oltre `too_large` dalla porta).
pub struct HttpReply {
    pub status: u16,
    pub body: Vec<u8>,
}

impl fmt::Debug for HttpReply {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HttpReply")
            .field("status", &self.status)
            .field("bytes", &self.body.len())
            .finish()
    }
}

pub fn method_str(method: HttpMethod) -> &'static str {
    match method {
        HttpMethod::Get => "GET",
        HttpMethod::Head => "HEAD",
        HttpMethod::Post => "POST",
        HttpMethod::Put => "PUT",
        HttpMethod::Patch => "PATCH",
        HttpMethod::Delete => "DELETE",
    }
}

pub(crate) fn origin_of(url: &str) -> &str {
    let start = url.find("://").map(|i| i + 3).unwrap_or(0);
    let end = url[start..]
        .find(['/', '?', '#'])
        .map(|i| start + i)
        .unwrap_or(url.len());
    &url[..end]
}

/// Origine e percorso, senza query né frammento: quello che entra nel
/// registro.
pub(crate) fn loggable_url(url: &str) -> &str {
    let end = url.find(['?', '#']).unwrap_or(url.len());
    &url[..end]
}

/// Compone la richiesta: modelli con l'escaping del loro campo e
/// credenziale nel modo scelto (`bearer`, `basic`, `header`, `query`).
///
/// Un URL che uscirebbe dal percorso scelto (segmento `..` da una variabile)
/// non si spedisce: errore `blocked`, nessuna richiesta.
pub fn prepare(
    step: &CHttp,
    vars: &Vars,
    secret: Option<&SecretValue>,
) -> Result<PreparedRequest, StepErrorCode> {
    let mut url = step
        .url
        .render_url(vars)
        .map_err(|_| StepErrorCode::Blocked)?;
    let mut headers: Vec<(String, String)> = step
        .headers
        .iter()
        .map(|(name, value)| (name.clone(), value.render(vars, Escape::HeaderValue)))
        .collect();
    let (body, content_type) = match &step.body {
        None => (None, None),
        Some(CBody::Json(template)) => (
            Some(template.render(vars, Escape::JsonString).into_bytes()),
            Some("application/json".to_string()),
        ),
        Some(CBody::Form(fields)) => {
            let text = fields
                .iter()
                .map(|(name, value)| {
                    format!(
                        "{}={}",
                        form_encode(name),
                        value.render(vars, Escape::FormValue)
                    )
                })
                .collect::<Vec<_>>()
                .join("&");
            (
                Some(text.into_bytes()),
                Some("application/x-www-form-urlencoded".to_string()),
            )
        }
        Some(CBody::Text {
            content_type,
            template,
        }) => (
            Some(template.render(vars, Escape::None).into_bytes()),
            Some(content_type.clone()),
        ),
    };
    if let (Some(auth), Some(secret)) = (&step.auth, secret) {
        let value: &str = &secret.value;
        match auth.mode {
            AuthMode::Bearer => {
                let line = Zeroizing::new(format!("Bearer {value}"));
                headers.push(("Authorization".into(), line.to_string()));
            }
            AuthMode::Basic => {
                let user = secret.username.as_deref().unwrap_or("");
                let raw = Zeroizing::new(format!("{user}:{value}"));
                let token = Zeroizing::new(STANDARD.encode(raw.as_bytes()));
                let line = Zeroizing::new(format!("Basic {}", token.as_str()));
                headers.push(("Authorization".into(), line.to_string()));
            }
            AuthMode::Header => {
                if let Some(name) = &auth.header_name {
                    headers.push((name.clone(), value.to_string()));
                }
            }
            AuthMode::Query => {
                if let Some(param) = &auth.param {
                    // Le copie intermedie si azzerano alla caduta; l'URL
                    // composto resta solo nella richiesta (azzerata da `Drop`).
                    let pair = Zeroizing::new(format!(
                        "{}={}",
                        utf8_percent_encode(param, UNRESERVED),
                        utf8_percent_encode(value, UNRESERVED)
                    ));
                    let (base, fragment) = match url.find('#') {
                        Some(i) => (
                            Zeroizing::new(url[..i].to_string()),
                            Zeroizing::new(url[i..].to_string()),
                        ),
                        None => (Zeroizing::new(url.clone()), Zeroizing::new(String::new())),
                    };
                    let sep = if base.contains('?') { '&' } else { '?' };
                    url.zeroize();
                    url = format!(
                        "{}{sep}{}{}",
                        base.as_str(),
                        pair.as_str(),
                        fragment.as_str()
                    );
                }
            }
        }
    }
    Ok(PreparedRequest {
        method: step.method,
        url,
        headers,
        body,
        content_type,
    })
}
