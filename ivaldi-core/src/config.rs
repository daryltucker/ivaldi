use crate::execution::SafetyConfig;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// The server's configuration file (`--config` / `IVALDI_CONFIG`, TOML or
/// JSON). Server flags and environment variables override it.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, Default)]
pub struct GlobalConfig {
    /// Honour .gitignore in find_files, list_dir and search_code (also `--enable-gitignore` / `IVALDI_ENABLE_GITIGNORE`).
    #[serde(default)]
    pub enable_gitignore: bool,

    /// run_command sandboxing (also `--exec-sandboxing`).
    #[serde(default)]
    pub safety: SafetyConfig,
}

impl GlobalConfig {
    /// Load configuration from a specific path, or return defaults
    pub fn load(path: Option<&std::path::Path>) -> anyhow::Result<Self> {
        if let Some(p) = path.filter(|p| p.exists()) {
            let contents = std::fs::read_to_string(p)?;
            // Try TOML first (standard for rust configs)
            let config: Self = toml::from_str(&contents)
                .or_else(|_| serde_json::from_str(&contents))
                .map_err(|e| anyhow::anyhow!("Failed to parse config: {}", e))?;
            return Ok(config);
        }
        Ok(Self::default())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_load_defaults_when_no_path() {
        let config = GlobalConfig::load(None).expect("defaults");
        assert!(!config.enable_gitignore);
    }

    #[test]
    fn test_load_toml_and_json() {
        let dir = tempfile::tempdir().expect("tempdir");
        let toml_path = dir.path().join("config.toml");
        std::fs::write(&toml_path, "enable_gitignore = true\n").expect("write");
        let config = GlobalConfig::load(Some(&toml_path)).expect("toml");
        assert!(config.enable_gitignore);

        let json_path = dir.path().join("config.json");
        std::fs::write(&json_path, r#"{"enable_gitignore": true}"#).expect("write");
        let config = GlobalConfig::load(Some(&json_path)).expect("json");
        assert!(config.enable_gitignore);
    }

    #[test]
    fn test_load_invalid_is_error() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("config.toml");
        std::fs::write(&path, "not = [valid").expect("write");
        assert!(GlobalConfig::load(Some(&path)).is_err());
    }
}
