//! Ablation configuration (blueprint P0.4, Phase 0 flags).

use serde::{Deserialize, Serialize};

/// `BARK_CONTEXT_MODE`: how much repository context is injected into a worker.
///
/// Expiry condition: re-run the full A/B matrix on every major model release;
/// delete `auto` if it fails to beat `human`/`off` on 3-seed solve rate.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ContextMode {
    Auto,
    Human,
    Off,
}

impl ContextMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Human => "human",
            Self::Off => "off",
        }
    }

    pub fn from_env() -> Self {
        match std::env::var("BARK_CONTEXT_MODE").unwrap_or_default().to_lowercase().as_str() {
            "human" => Self::Human,
            "off" => Self::Off,
            _ => Self::Auto,
        }
    }
}

/// `BARK_MCP_PROFILE`: stage-scoped tool exposure. `flat` stays the default
/// for backward compatibility; role profiles expose 6–12 tools each.
///
/// Expiry condition: if future models emit clean tool selection with all
/// tools available, remove the profiles and keep only `flat`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum McpProfile {
    Flat,
    Planner,
    Coder,
    Evaluator,
}

impl McpProfile {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Flat => "flat",
            Self::Planner => "planner",
            Self::Coder => "coder",
            Self::Evaluator => "evaluator",
        }
    }

    pub fn tool_count(self) -> usize {
        match self {
            Self::Flat => 101,
            Self::Planner | Self::Coder | Self::Evaluator => 12,
        }
    }

    pub fn from_env() -> Self {
        match std::env::var("BARK_MCP_PROFILE").unwrap_or_default().to_lowercase().as_str() {
            "planner" => Self::Planner,
            "coder" => Self::Coder,
            "evaluator" => Self::Evaluator,
            _ => Self::Flat,
        }
    }
}

/// One row of the A/B matrix.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct AblationConfig {
    pub context_mode: ContextMode,
    pub mcp_profile: McpProfile,
}

impl AblationConfig {
    pub fn key(self) -> String {
        format!("{}:{}", self.context_mode.as_str(), self.mcp_profile.as_str())
    }

    pub fn from_env() -> Self {
        Self {
            context_mode: ContextMode::from_env(),
            mcp_profile: McpProfile::from_env(),
        }
    }
}

/// Full matrix used when `BARK_EVAL_MATRIX=1` or `--matrix` is passed.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AblationMatrix {
    pub configs: Vec<AblationConfig>,
}

impl Default for AblationMatrix {
    fn default() -> Self {
        let contexts = [ContextMode::Auto, ContextMode::Human, ContextMode::Off];
        let profiles = [McpProfile::Flat, McpProfile::Coder];
        let configs = contexts
            .into_iter()
            .flat_map(|context_mode| {
                profiles
                    .into_iter()
                    .map(move |mcp_profile| AblationConfig {
                        context_mode,
                        mcp_profile,
                    })
            })
            .collect();
        Self { configs }
    }
}

impl AblationMatrix {
    pub fn enabled() -> bool {
        matches!(
            std::env::var("BARK_EVAL_MATRIX").unwrap_or_default().to_lowercase().as_str(),
            "1" | "true" | "yes"
        )
    }

    pub fn single() -> Self {
        Self {
            configs: vec![AblationConfig::from_env()],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profiles_bound_tool_counts() {
        assert_eq!(McpProfile::Flat.tool_count(), 101);
        assert!(McpProfile::Coder.tool_count() <= 12);
        assert_eq!(AblationMatrix::default().configs.len(), 6);
    }

    #[test]
    fn config_keys_are_unique_in_matrix() {
        let matrix = AblationMatrix::default();
        let keys: std::collections::HashSet<String> =
            matrix.configs.iter().map(|config| config.key()).collect();
        assert_eq!(keys.len(), matrix.configs.len());
    }
}
