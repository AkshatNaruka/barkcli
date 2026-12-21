//! OS keychain storage for provider API keys.
//!
//! On macOS secrets live in the login Keychain as generic passwords under
//! `barkcli.provider.<env-key>`, so `~/.bark/settings.json` never contains a
//! plaintext key. Other platforms (or when `BARKCLI_DISABLE_KEYCHAIN=1`) fall
//! back to the 0600 settings file and say so honestly.

use anyhow::{anyhow, Context, Result};
use std::process::Command;

const ACCOUNT: &str = "barkcli";
const SECURITY_BIN: &str = "/usr/bin/security";

/// Provider credential fields in `ApiKeySettings` and their env-var names.
pub const PROVIDER_SECRETS: [&str; 4] = [
    "ANTHROPIC_API_KEY",
    "OPENAI_API_KEY",
    "GEMINI_API_KEY",
    "OPENROUTER_API_KEY",
];

/// True when this machine can store provider keys in the OS keychain.
pub fn available() -> bool {
    cfg!(target_os = "macos")
        && std::env::var_os("BARKCLI_DISABLE_KEYCHAIN").is_none()
        && std::path::Path::new(SECURITY_BIN).is_file()
}

/// Human-readable description of where secrets are stored right now.
pub fn storage_label() -> &'static str {
    if available() {
        "macOS Keychain"
    } else {
        "settings file (mode 0600)"
    }
}

pub fn service_name(env_key: &str) -> String {
    format!("barkcli.provider.{}", env_key.trim().to_ascii_lowercase())
}

fn run_security(args: &[&str]) -> Option<String> {
    let output = Command::new(SECURITY_BIN).args(args).output().ok()?;
    if !output.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&output.stdout).to_string())
}

/// Store (or update) one provider secret.
pub fn store(env_key: &str, secret: &str) -> Result<()> {
    let service = service_name(env_key);
    if !available() {
        return Err(anyhow!("OS keychain is not available on this platform"));
    }
    let status = Command::new(SECURITY_BIN)
        .args([
            "add-generic-password",
            "-U",
            "-a",
            ACCOUNT,
            "-s",
            &service,
            "-w",
            secret,
        ])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .context("failed to run /usr/bin/security")?;
    if !status.success() {
        return Err(anyhow!(
            "failed to store {env_key} in the macOS Keychain (security exited {status})"
        ));
    }
    Ok(())
}

/// Read one provider secret, if present in the keychain.
pub fn load(env_key: &str) -> Option<String> {
    if !available() {
        return None;
    }
    let service = service_name(env_key);
    let raw = run_security(&[
        "find-generic-password",
        "-a",
        ACCOUNT,
        "-s",
        &service,
        "-w",
    ])?;
    let value = raw.trim_end_matches(['\n', '\r']).trim().to_string();
    if value.is_empty() {
        None
    } else {
        Some(value)
    }
}

/// Remove one provider secret; a missing item is not an error.
pub fn delete(env_key: &str) -> Result<()> {
    if !available() {
        return Ok(());
    }
    let service = service_name(env_key);
    let _ = Command::new(SECURITY_BIN)
        .args([
            "delete-generic-password",
            "-a",
            ACCOUNT,
            "-s",
            &service,
        ])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn service_names_are_namespaced_per_provider() {
        assert_eq!(service_name("ANTHROPIC_API_KEY"), "barkcli.provider.anthropic_api_key");
        assert_eq!(service_name("openai_api_key"), "barkcli.provider.openai_api_key");
    }

    #[test]
    fn storage_label_is_never_empty() {
        assert!(!storage_label().is_empty());
    }

    /// Opt-in roundtrip against the real login Keychain (never runs by default
    /// so CI and test runs cannot mutate the developer's keychain).
    #[test]
    fn keychain_roundtrip_when_explicitly_enabled() {
        if std::env::var_os("BARKCLI_TEST_KEYCHAIN").is_none() || !available() {
            return;
        }
        let key = "BARKCLI_TEST_KEYCHAIN_KEY";
        let secret = format!("test-secret-{}", uuid::Uuid::new_v4());
        store(key, &secret).unwrap();
        assert_eq!(load(key).as_deref(), Some(secret.as_str()));
        delete(key).unwrap();
        assert!(load(key).is_none());
    }
}
