use std::path::PathBuf;
use std::time::Duration;
use zipsign_api::VerifyingKey;

#[derive(Debug, Clone)]
pub struct BackoffConfig {
    pub initial_delay: Duration,
    pub max_delay: Duration,
    pub multiplier: f64,
}

pub fn next_delay(current: Duration, config: &BackoffConfig) -> Duration {
    let next = current.mul_f64(config.multiplier);
    next.min(config.max_delay)
}

pub struct SupervisorConfig {
    pub data_dir: PathBuf,
    pub config_dir: PathBuf,
    pub download_url: String,
    pub public_keys: Vec<VerifyingKey>,
    pub version: String,
    pub ari_port: u16,
    pub ari_username: String,
    pub ari_password: String,
    /// Porta dell'AMI in `manager.conf`, solo su 127.0.0.1: il server la usa
    /// per leggere e scrivere AstDB (hot desking).
    pub ami_port: u16,
    pub ami_username: String,
    pub ami_password: String,
    pub health_check_interval: Duration,
    pub max_consecutive_health_check_failures: u32,
    pub restart_backoff: BackoffConfig,
    /// File di log di Asterisk (percorso assoluto). Con `Some`,
    /// `generate_minimal_config` scrive `logger.conf` e il supervisore tiene
    /// il file entro due da 10 MiB. `None`: log di Asterisk di default.
    pub log_file: Option<PathBuf>,
}

impl std::fmt::Debug for SupervisorConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SupervisorConfig")
            .field("data_dir", &self.data_dir)
            .field("config_dir", &self.config_dir)
            .field("download_url", &self.download_url)
            .field("public_keys", &self.public_keys)
            .field("version", &self.version)
            .field("ari_port", &self.ari_port)
            .field("ari_username", &self.ari_username)
            .field("ari_password", &"***REDATTO***")
            .field("ami_port", &self.ami_port)
            .field("ami_username", &self.ami_username)
            .field("ami_password", &"***REDATTO***")
            .field("health_check_interval", &self.health_check_interval)
            .field(
                "max_consecutive_health_check_failures",
                &self.max_consecutive_health_check_failures,
            )
            .field("restart_backoff", &self.restart_backoff)
            .field("log_file", &self.log_file)
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn backoff() -> BackoffConfig {
        BackoffConfig {
            initial_delay: Duration::from_secs(1),
            max_delay: Duration::from_secs(30),
            multiplier: 2.0,
        }
    }

    fn sample_config() -> SupervisorConfig {
        SupervisorConfig {
            data_dir: std::path::PathBuf::from("/var/lib/yggdrasil"),
            config_dir: std::path::PathBuf::from("/etc/yggdrasil/asterisk"),
            download_url: "https://example.invalid/asterisk".to_string(),
            public_keys: vec![],
            version: "22.0.1".to_string(),
            ari_port: 8088,
            ari_username: "svc-ari".to_string(),
            ari_password: "super-segreta".to_string(),
            ami_port: 5038,
            ami_username: "svc-ami".to_string(),
            ami_password: "changeme-ami".to_string(),
            health_check_interval: Duration::from_secs(5),
            max_consecutive_health_check_failures: 3,
            restart_backoff: backoff(),
            log_file: None,
        }
    }

    #[test]
    fn debug_format_redacts_ari_password_but_keeps_other_fields() {
        let formatted = format!("{:?}", sample_config());

        assert!(
            !formatted.contains("super-segreta"),
            "la password non deve apparire nel Debug: {formatted}"
        );
        assert!(
            formatted.contains("ari_username: \"svc-ari\""),
            "ari_username deve restare visibile sulla sua riga: {formatted}"
        );
        assert!(formatted.contains("8088"), "ari_port deve restare visibile");
        assert!(
            !formatted.contains("changeme-ami"),
            "la password AMI non deve apparire nel Debug: {formatted}"
        );
        assert!(formatted.contains("5038"), "ami_port deve restare visibile");
    }

    #[test]
    fn next_delay_doubles_the_current_delay() {
        let result = next_delay(Duration::from_secs(1), &backoff());
        assert_eq!(result, Duration::from_secs(2));
    }

    #[test]
    fn next_delay_is_capped_at_max_delay() {
        let result = next_delay(Duration::from_secs(20), &backoff());
        assert_eq!(result, Duration::from_secs(30));
    }
}
