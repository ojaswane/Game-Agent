use anyhow::{Context, Result};
use std::{env, path::Path};

pub struct AgentConfig {
    pub server_url: String,
    pub worker_id: String,
    pub max_sessions: usize,
}

impl AgentConfig {
    pub fn load_local_env() -> Result<()> {
        let env_path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("src")
            .join(".env");

        if env_path.is_file() {
            dotenvy::from_path(&env_path)
                .with_context(|| format!("Could not load {}", env_path.display()))?;
        }

        Ok(())
    }

    pub fn from_env() -> Self {
        Self {
            server_url: env::var("SERVER_URL")
                .unwrap_or_else(|_| "http://127.0.0.1:3000".to_string()),
            worker_id: env::var("WORKER_ID").unwrap_or_else(|_| "gaming-pc-01".to_string()),
            max_sessions: env::var("MAX_SESSIONS")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(1),
        }
    }

    #[cfg(test)]
    mod tests {
        use super::AgentConfig;

        #[test]
        fn local_env_file_is_parseable() {
            AgentConfig::load_local_env().expect("local .env file should parse");
        }
    }
}
