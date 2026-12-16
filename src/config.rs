//! Settings, read from environment variables and checked at startup.

use std::{fmt, net::SocketAddr, str::FromStr, time::Duration};

use crate::{
    policy::PolicyKind,
    scheduler::{Breaker, CostSettings, OutputEstimate},
};

/// Shorter keys are too easy to guess.
const MIN_API_KEY_LEN: usize = 16;

/// A value that is never printed.
#[derive(Clone)]
pub struct Secret(String);

impl Secret {
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    /// Takes the same time wherever the first wrong byte is.
    pub fn matches(&self, given: &[u8]) -> bool {
        let own = self.0.as_bytes();
        own.len() == given.len() && own.iter().zip(given).fold(0, |d, (a, b)| d | (a ^ b)) == 0
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("***")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackendKind {
    /// The fake backend. Needs no model.
    Echo,
    Ollama,
}

impl FromStr for BackendKind {
    type Err = ();

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "echo" => Ok(Self::Echo),
            "ollama" => Ok(Self::Ollama),
            _ => Err(()),
        }
    }
}

#[derive(Debug, Clone)]
pub struct Config {
    /// Address to listen on. Local only by default.
    pub bind: SocketAddr,
    pub max_body_bytes: usize,
    /// Used when a request gives no `max_tokens`.
    pub default_max_tokens: u32,
    /// Largest `max_tokens` a request may ask for.
    pub max_output_tokens: u32,
    pub request_timeout: Duration,
    /// Streaming only: longest wait for the first piece of the answer.
    pub first_token_timeout: Duration,
    /// Streaming only: longest wait between two pieces.
    pub idle_timeout: Duration,
    /// Time given to running requests when the server is stopping.
    pub shutdown_drain: Duration,
    pub backend: BackendKind,
    pub policy: PolicyKind,
    /// Used by the `workload-aware` policy.
    pub costs: CostSettings,
    /// Requests one worker may run at a time. `None` means the default for
    /// the backend.
    pub max_in_flight: Option<usize>,
    /// Requests that may wait for a slot.
    pub queue_size: usize,
    pub queue_wait_timeout: Duration,
    pub health_interval: Duration,
    /// Needed by clients when set. Required to listen beyond this computer.
    pub api_key: Option<Secret>,
    /// Extra tries after a temporary failure, before the answer starts.
    pub max_retries: u32,
    pub breaker: Breaker,
    /// Addresses of the model servers, separated by commas. Only used by the
    /// `ollama` backend.
    pub backend_url: String,
    /// The only model offered by the `ollama` backend. The default is a
    /// CPU-only copy (see the README).
    pub model: String,
    /// Model thinking: "none" turns it off.
    pub reasoning_effort: String,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            bind: SocketAddr::from(([127, 0, 0, 1], 8080)),
            max_body_bytes: 1024 * 1024,
            default_max_tokens: 1024,
            max_output_tokens: 4096,
            request_timeout: Duration::from_secs(300),
            first_token_timeout: Duration::from_secs(60),
            idle_timeout: Duration::from_secs(30),
            shutdown_drain: Duration::from_secs(30),
            backend: BackendKind::Echo,
            policy: PolicyKind::LeastInFlight,
            costs: CostSettings::default(),
            max_in_flight: None,
            queue_size: 100,
            queue_wait_timeout: Duration::from_secs(10),
            health_interval: Duration::from_secs(5),
            api_key: None,
            max_retries: 1,
            breaker: Breaker::default(),
            backend_url: "http://127.0.0.1:11434".to_string(),
            model: "qwen-cpu:4b".to_string(),
            reasoning_effort: "none".to_string(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigError(String);

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "configuration error: {}", self.0)
    }
}

impl std::error::Error for ConfigError {}

impl Config {
    pub fn from_env() -> Result<Self, ConfigError> {
        Self::from_lookup(|name| std::env::var(name).ok())
    }

    /// Same as `from_env`, but the source of values can be replaced in tests.
    pub fn from_lookup(lookup: impl Fn(&str) -> Option<String>) -> Result<Self, ConfigError> {
        let defaults = Self::default();
        let config = Self {
            bind: parse(&lookup, "INFERMESH_BIND", defaults.bind)?,
            max_body_bytes: parse(&lookup, "INFERMESH_MAX_BODY_BYTES", defaults.max_body_bytes)?,
            default_max_tokens: parse(
                &lookup,
                "INFERMESH_DEFAULT_MAX_TOKENS",
                defaults.default_max_tokens,
            )?,
            max_output_tokens: parse(
                &lookup,
                "INFERMESH_MAX_OUTPUT_TOKENS",
                defaults.max_output_tokens,
            )?,
            request_timeout: Duration::from_secs(parse(
                &lookup,
                "INFERMESH_REQUEST_TIMEOUT_SECS",
                defaults.request_timeout.as_secs(),
            )?),
            first_token_timeout: Duration::from_secs(parse(
                &lookup,
                "INFERMESH_FIRST_TOKEN_TIMEOUT_SECS",
                defaults.first_token_timeout.as_secs(),
            )?),
            idle_timeout: Duration::from_secs(parse(
                &lookup,
                "INFERMESH_IDLE_TIMEOUT_SECS",
                defaults.idle_timeout.as_secs(),
            )?),
            shutdown_drain: Duration::from_secs(parse(
                &lookup,
                "INFERMESH_SHUTDOWN_DRAIN_SECS",
                defaults.shutdown_drain.as_secs(),
            )?),
            max_in_flight: match lookup("INFERMESH_MAX_IN_FLIGHT") {
                None => defaults.max_in_flight,
                Some(_) => Some(parse(&lookup, "INFERMESH_MAX_IN_FLIGHT", 1)?),
            },
            queue_size: parse(&lookup, "INFERMESH_QUEUE_SIZE", defaults.queue_size)?,
            queue_wait_timeout: Duration::from_secs(parse(
                &lookup,
                "INFERMESH_QUEUE_WAIT_SECS",
                defaults.queue_wait_timeout.as_secs(),
            )?),
            health_interval: Duration::from_secs(parse(
                &lookup,
                "INFERMESH_HEALTH_INTERVAL_SECS",
                defaults.health_interval.as_secs(),
            )?),
            policy: parse(&lookup, "INFERMESH_POLICY", defaults.policy)?,
            costs: CostSettings {
                input_weight: parse(
                    &lookup,
                    "INFERMESH_INPUT_WEIGHT",
                    defaults.costs.input_weight,
                )?,
                estimate: parse::<OutputEstimate>(
                    &lookup,
                    "INFERMESH_OUTPUT_ESTIMATE",
                    defaults.costs.estimate,
                )?,
                default_output: parse(
                    &lookup,
                    "INFERMESH_DEFAULT_OUTPUT_TOKENS",
                    defaults.costs.default_output,
                )?,
                start_speed: parse(&lookup, "INFERMESH_START_SPEED", defaults.costs.start_speed)?,
            },
            api_key: lookup("INFERMESH_API_KEY").map(Secret::new),
            max_retries: parse(&lookup, "INFERMESH_MAX_RETRIES", defaults.max_retries)?,
            breaker: Breaker {
                failures: parse(
                    &lookup,
                    "INFERMESH_BREAKER_FAILURES",
                    defaults.breaker.failures,
                )?,
                cooldown: Duration::from_secs(parse(
                    &lookup,
                    "INFERMESH_BREAKER_COOLDOWN_SECS",
                    defaults.breaker.cooldown.as_secs(),
                )?),
            },
            backend: parse(&lookup, "INFERMESH_BACKEND", defaults.backend)?,
            backend_url: parse(&lookup, "INFERMESH_BACKEND_URL", defaults.backend_url)?,
            model: parse(&lookup, "INFERMESH_MODEL", defaults.model)?,
            reasoning_effort: parse(
                &lookup,
                "INFERMESH_REASONING_EFFORT",
                defaults.reasoning_effort,
            )?,
        };
        config.validate()?;
        Ok(config)
    }

    pub fn backend_urls(&self) -> impl Iterator<Item = &str> {
        self.backend_url.split(',').map(str::trim)
    }

    pub fn slots_per_worker(&self) -> usize {
        // A CPU can run only one Ollama answer at a useful speed.
        self.max_in_flight.unwrap_or(match self.backend {
            BackendKind::Echo => 8,
            BackendKind::Ollama => 1,
        })
    }

    fn validate(&self) -> Result<(), ConfigError> {
        if self
            .api_key
            .as_ref()
            .is_some_and(|key| key.0.len() < MIN_API_KEY_LEN)
        {
            return Err(ConfigError(
                "INFERMESH_API_KEY must be at least 16 characters".into(),
            ));
        }
        if !self.bind.ip().is_loopback() && self.api_key.is_none() {
            return Err(ConfigError(
                "set INFERMESH_API_KEY before listening beyond this computer".into(),
            ));
        }
        if self.max_retries > 5 || self.breaker.failures == 0 {
            return Err(ConfigError(
                "INFERMESH_MAX_RETRIES must be 5 or less and INFERMESH_BREAKER_FAILURES above 0"
                    .into(),
            ));
        }
        let positive = |value: f64| value.is_finite() && value > 0.0;
        if !(self.costs.input_weight.is_finite() && self.costs.input_weight >= 0.0)
            || !positive(self.costs.default_output)
            || !positive(self.costs.start_speed)
        {
            return Err(ConfigError(
                "INFERMESH_INPUT_WEIGHT must be 0 or more; INFERMESH_DEFAULT_OUTPUT_TOKENS \
                 and INFERMESH_START_SPEED must be above 0"
                    .into(),
            ));
        }
        if self.slots_per_worker() == 0 {
            return Err(ConfigError(
                "INFERMESH_MAX_IN_FLIGHT must be above 0".into(),
            ));
        }
        if self.queue_wait_timeout.is_zero() || self.health_interval.is_zero() {
            return Err(ConfigError(
                "INFERMESH_QUEUE_WAIT_SECS and INFERMESH_HEALTH_INTERVAL_SECS must be above 0"
                    .into(),
            ));
        }
        if self.max_body_bytes == 0 {
            return Err(ConfigError(
                "INFERMESH_MAX_BODY_BYTES must be above 0".into(),
            ));
        }
        if self.default_max_tokens == 0 || self.default_max_tokens > self.max_output_tokens {
            return Err(ConfigError(
                "INFERMESH_DEFAULT_MAX_TOKENS must be above 0 and not above \
                 INFERMESH_MAX_OUTPUT_TOKENS"
                    .into(),
            ));
        }
        if self.request_timeout.is_zero() {
            return Err(ConfigError(
                "INFERMESH_REQUEST_TIMEOUT_SECS must be above 0".into(),
            ));
        }
        if self.first_token_timeout.is_zero() || self.idle_timeout.is_zero() {
            return Err(ConfigError(
                "INFERMESH_FIRST_TOKEN_TIMEOUT_SECS and INFERMESH_IDLE_TIMEOUT_SECS must be above 0"
                    .into(),
            ));
        }
        // HTTPS support is not compiled in yet.
        if !self.backend_urls().all(|url| url.starts_with("http://")) {
            return Err(ConfigError(
                "INFERMESH_BACKEND_URL must start with http://".into(),
            ));
        }
        if self.model.trim().is_empty() {
            return Err(ConfigError("INFERMESH_MODEL must not be empty".into()));
        }
        Ok(())
    }
}

fn parse<T: FromStr>(
    lookup: &impl Fn(&str) -> Option<String>,
    name: &str,
    default: T,
) -> Result<T, ConfigError> {
    match lookup(name) {
        None => Ok(default),
        Some(value) => value
            .parse()
            .map_err(|_| ConfigError(format!("{name} has an invalid value: {value:?}"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_listen_only_on_this_computer() {
        let config = Config::from_lookup(|_| None).unwrap();
        assert!(config.bind.ip().is_loopback());
    }

    #[test]
    fn rejects_bad_values() {
        let bad = |key: &'static str, value: &'static str| {
            Config::from_lookup(move |name| (name == key).then(|| value.to_string()))
        };
        assert!(bad("INFERMESH_BIND", "not-an-address").is_err());
        assert!(bad("INFERMESH_MAX_BODY_BYTES", "0").is_err());
        assert!(bad("INFERMESH_DEFAULT_MAX_TOKENS", "999999").is_err());
        assert!(bad("INFERMESH_REQUEST_TIMEOUT_SECS", "0").is_err());
        assert!(bad("INFERMESH_BACKEND", "unknown").is_err());
        assert!(bad("INFERMESH_MAX_IN_FLIGHT", "0").is_err());
        assert!(bad("INFERMESH_START_SPEED", "0").is_err());
        assert!(bad("INFERMESH_INPUT_WEIGHT", "NaN").is_err());
        assert!(bad("INFERMESH_POLICY", "random").is_err());
        assert!(bad("INFERMESH_BIND", "0.0.0.0:8080").is_err());
        assert!(bad("INFERMESH_API_KEY", "short").is_err());
        assert!(bad("INFERMESH_BREAKER_FAILURES", "0").is_err());
        assert!(bad("INFERMESH_QUEUE_WAIT_SECS", "0").is_err());
        assert!(bad("INFERMESH_BACKEND_URL", "http://a,ftp://b").is_err());
        assert!(bad("INFERMESH_BACKEND_URL", "https://example.com").is_err());
    }
}
