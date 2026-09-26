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

#[derive(Debug)]
pub struct SupervisorConfig {
    pub data_dir: PathBuf,
    pub config_dir: PathBuf,
    pub download_url: String,
    pub public_keys: Vec<VerifyingKey>,
    pub version: String,
    pub ari_port: u16,
    pub ari_username: String,
    pub ari_password: String,
    pub health_check_interval: Duration,
    pub max_consecutive_health_check_failures: u32,
    pub restart_backoff: BackoffConfig,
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
