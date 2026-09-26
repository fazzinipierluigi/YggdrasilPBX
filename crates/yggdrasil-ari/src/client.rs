use serde::Deserialize;

#[derive(Debug, Deserialize)]
pub struct AsteriskInfo {
    pub build: BuildInfo,
}

#[derive(Debug, Deserialize)]
pub struct BuildInfo {
    pub version: String,
}

#[allow(dead_code)]
pub struct AriClient {
    base_url: String,
    username: String,
    password: String,
    http: reqwest::Client,
}

impl AriClient {
    pub fn new(
        base_url: impl Into<String>,
        username: impl Into<String>,
        password: impl Into<String>,
    ) -> Self {
        Self {
            base_url: base_url.into(),
            username: username.into(),
            password: password.into(),
            http: reqwest::Client::new(),
        }
    }
}
