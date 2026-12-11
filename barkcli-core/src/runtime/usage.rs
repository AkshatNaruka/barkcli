//! Provider quota reports for the Usage screen.
//!
//! Only data the provider actually exposes is returned here. Nothing is
//! estimated: a CLI that keeps quota to itself reports `source: "local"` and
//! the UI says so instead of drawing a made-up progress bar.
//!
//! Claude Code is the one provider whose subscription quota is readable
//! locally: its OAuth credentials live in `~/.claude/.credentials.json` and
//! Anthropic exposes `/api/oauth/usage` for the signed-in account. The token is
//! read from disk, sent only to `api.anthropic.com`, never logged, and the
//! whole report is cached for a minute.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// One quota window (session, weekly, monthly, or credits).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct UsageWindow {
    /// `session` | `weekly` | `monthly` | `credits`
    pub kind: String,
    pub label: String,
    /// Percent used, 0–100. Honest zero when the provider only reports credits.
    pub used_percent: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resets_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

/// What one provider says about its own limits, plus where the data came from.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ProviderUsageReport {
    pub provider: String,
    pub label: String,
    /// `api` (live quota), `local` (usage counted by barkcli), `none`.
    pub source: String,
    /// Provider-reported plan name (for example `Max`), when exposed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan: Option<String>,
    /// Provider readiness: `ready`, `sign_in_required`, `not_installed`, …
    pub status: String,
    #[serde(default)]
    pub windows: Vec<UsageWindow>,
    /// Plain-language explanation of what is missing and why.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

const CACHE_TTL: Duration = Duration::from_secs(60);

fn cache() -> &'static Mutex<HashMap<String, (Instant, ProviderUsageReport)>> {
    static CACHE: OnceLock<Mutex<HashMap<String, (Instant, ProviderUsageReport)>>> =
        OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Human label for a provider id, shared by every surface.
pub fn provider_label(id: &str) -> String {
    match id {
        "opencode" => "OpenCode",
        "claude-code" | "claude" => "Claude Code",
        "codex" => "Codex",
        "antigravity" | "gemini" => "Antigravity",
        "cursor" => "Cursor",
        other => other,
    }
    .to_string()
}

/// Quota report for one provider, cached briefly. `status` is the provider's
/// readiness so the UI can offer "Sign in" instead of an empty bar.
pub fn provider_usage(provider: &str, status: &str) -> ProviderUsageReport {
    let key = provider.to_string();
    {
        let guard = cache().lock().unwrap_or_else(|error| error.into_inner());
        if let Some((at, cached)) = guard.get(&key) {
            if at.elapsed() < CACHE_TTL && cached.status == status {
                return cached.clone();
            }
        }
    }

    let report = match provider {
        "claude-code" | "claude" => claude_report(provider, status),
        _ => {
            let mut report = ProviderUsageReport {
                provider: provider.to_string(),
                label: provider_label(provider),
                source: "none".into(),
                plan: None,
                status: status.to_string(),
                windows: Vec::new(),
                note: None,
            };
            if status != "ready" {
                report.note = Some("Connect this agent to include it in usage.".into());
            } else {
                report.note = Some(format!(
                    "{} does not expose subscription quota. barkcli counts only the tokens it \
                     runs locally.",
                    report.label
                ));
            }
            report
        }
    };

    let mut guard = cache().lock().unwrap_or_else(|error| error.into_inner());
    guard.insert(key, (Instant::now(), report.clone()));
    report
}

fn claude_report(provider: &str, status: &str) -> ProviderUsageReport {
    let mut report = ProviderUsageReport {
        provider: provider.to_string(),
        label: provider_label("claude-code"),
        source: "none".into(),
        plan: None,
        status: status.to_string(),
        windows: Vec::new(),
        note: None,
    };

    if status != "ready" {
        report.note = Some("Sign in to Claude Code to read its quota.".into());
        return report;
    }

    match claude_credentials() {
        None => {
            report.note = Some(if claude_uses_api_key() {
                "Claude Code is configured with an API key here, so it has no Pro/Max quota \
                 windows. barkcli counts only the tokens it runs locally."
                    .into()
            } else {
                "No Claude Code sign-in found on this machine, so quota cannot be read.".into()
            });
            report
        }
        Some(Credentials::Expired) => {
            report.note = Some("Claude Code's token expired. Run `claude` to refresh it.".into());
            report
        }
        Some(Credentials::Token { token, plan }) => {
            report.plan = plan;
            match fetch_anthropic_usage(&token) {
                Ok(windows) => {
                    report.source = "api".into();
                    report.windows = windows;
                    if report.windows.is_empty() {
                        report.note = Some(
                            "Anthropic returned no active quota windows for this account.".into(),
                        );
                    }
                }
                Err(reason) => {
                    report.note = Some(reason);
                }
            }
            report
        }
    }
}

enum Credentials {
    Token { token: String, plan: Option<String> },
    Expired,
}

fn claude_dir() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("CLAUDE_CONFIG_DIR") {
        return Some(PathBuf::from(dir));
    }
    let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"))?;
    Some(PathBuf::from(home).join(".claude"))
}

/// Whether Claude Code here authenticates with an API key or gateway rather
/// than a Pro/Max subscription. Only subscriptions have quota windows.
fn claude_uses_api_key() -> bool {
    fn set(value: Option<&str>) -> bool {
        value.map(|value| !value.trim().is_empty()).unwrap_or(false)
    }
    if set(std::env::var("ANTHROPIC_API_KEY").ok().as_deref()) {
        return true;
    }
    let Some(dir) = claude_dir() else {
        return false;
    };
    let Ok(raw) = std::fs::read_to_string(dir.join("settings.json")) else {
        return false;
    };
    let Ok(value) = serde_json::from_str::<Value>(&raw) else {
        return false;
    };
    let env = value.get("env");
    ["ANTHROPIC_API_KEY", "ANTHROPIC_AUTH_TOKEN"]
        .iter()
        .any(|key| set(env.and_then(|env| env.get(key)).and_then(Value::as_str)))
}

fn claude_credentials() -> Option<Credentials> {
    // An explicit token wins: CI and headless setups use this instead of a
    // credentials file.
    if let Some(token) = std::env::var("CLAUDE_CODE_OAUTH_TOKEN")
        .ok()
        .filter(|value| !value.trim().is_empty())
    {
        return Some(Credentials::Token {
            token: token.trim().to_string(),
            plan: None,
        });
    }
    if let Some(raw) = std::fs::read_to_string(claude_dir()?.join(".credentials.json")).ok() {
        if let Some(credentials) = parse_credentials(&raw) {
            return Some(credentials);
        }
    }
    // Claude Code on macOS stores the same JSON in the login keychain, so a
    // signed-in CLI has no credentials file to read.
    #[cfg(target_os = "macos")]
    if let Some(raw) = macos_keychain_credentials() {
        if let Some(credentials) = parse_credentials(&raw) {
            return Some(credentials);
        }
    }
    None
}

fn parse_credentials(raw: &str) -> Option<Credentials> {
    let value: Value = serde_json::from_str(raw).ok()?;
    let oauth = value.get("claudeAiOauth")?;
    let token = oauth.get("accessToken")?.as_str()?.trim().to_string();
    if token.is_empty() {
        return None;
    }
    if let Some(expires) = oauth.get("expiresAt").and_then(Value::as_i64) {
        // Claude stores milliseconds since the epoch.
        let now_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .ok()
            .map(|duration| duration.as_millis() as i64)
            .unwrap_or(0);
        if expires > 0 && expires < now_ms {
            return Some(Credentials::Expired);
        }
    }
    let plan = oauth
        .get("subscriptionType")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .map(title_case);
    Some(Credentials::Token { token, plan })
}

/// Reads the login-keychain item Claude Code writes on macOS. Bounded to two
/// seconds so a locked keychain can never hang the usage request.
#[cfg(target_os = "macos")]
fn macos_keychain_credentials() -> Option<String> {
    use std::io::Read;
    use std::process::{Command, Stdio};

    let mut child = Command::new("security")
        .args([
            "find-generic-password",
            "-s",
            "Claude Code-credentials",
            "-w",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;

    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => {
                let mut raw = String::new();
                child.stdout.take()?.read_to_string(&mut raw).ok()?;
                return Some(raw);
            }
            Ok(Some(_)) => return None,
            Ok(None) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(40));
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
}

fn title_case(value: &str) -> String {
    let mut chars = value.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    }
}

fn fetch_anthropic_usage(token: &str) -> Result<Vec<UsageWindow>, String> {
    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(4))
        .build();
    let response = agent
        .get("https://api.anthropic.com/api/oauth/usage")
        .set("Authorization", &format!("Bearer {token}"))
        .set("anthropic-beta", "oauth-2025-04-20")
        .set("Accept", "application/json")
        .set("User-Agent", "barkcli")
        .call();

    let response = match response {
        Ok(response) => response,
        Err(ureq::Error::Status(code, _)) if code == 401 || code == 403 => {
            return Err(
                "Anthropic rejected the saved token. Run `claude` to sign in again.".into(),
            );
        }
        Err(ureq::Error::Status(code, _)) => {
            return Err(format!("Anthropic usage request failed (HTTP {code})."));
        }
        Err(_) => {
            return Err("Could not reach Anthropic to read quota. Check your connection.".into());
        }
    };

    let value: Value = response
        .into_json()
        .map_err(|_| "Anthropic returned an unreadable usage payload.".to_string())?;
    Ok(parse_anthropic_usage(&value))
}

fn parse_anthropic_usage(value: &Value) -> Vec<UsageWindow> {
    let mut windows = Vec::new();
    for (key, kind, label) in [
        ("five_hour", "session", "Session"),
        ("seven_day", "weekly", "Weekly"),
        ("seven_day_opus", "weekly", "Weekly · Opus"),
        ("seven_day_sonnet", "weekly", "Weekly · Sonnet"),
    ] {
        let Some(window) = value.get(key).filter(|entry| !entry.is_null()) else {
            continue;
        };
        let Some(percent) = window.get("utilization").and_then(normalize_percent) else {
            continue;
        };
        windows.push(UsageWindow {
            kind: kind.to_string(),
            label: label.to_string(),
            used_percent: percent,
            resets_at: window
                .get("resets_at")
                .and_then(Value::as_str)
                .map(str::to_string),
            detail: None,
        });
    }

    if let Some(extra) = value.get("extra_usage").filter(|entry| !entry.is_null()) {
        let enabled = extra
            .get("is_enabled")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        if enabled {
            let limit = extra
                .get("monthly_limit")
                .and_then(Value::as_f64)
                .unwrap_or(0.0);
            let used = extra
                .get("used_credits")
                .and_then(Value::as_f64)
                .unwrap_or(0.0);
            let percent = if limit > 0.0 {
                (used / limit) * 100.0
            } else {
                0.0
            };
            // No limit means nothing to meter; showing "$0.00 of $0.00" would
            // be worse than showing nothing.
            if limit <= 0.0 {
                return windows;
            }
            windows.push(UsageWindow {
                kind: "credits".to_string(),
                label: "Extra usage".to_string(),
                used_percent: percent.clamp(0.0, 100.0),
                resets_at: None,
                detail: Some(format!("${used:.2} of ${limit:.2} in credits",)),
            });
        }
    }

    windows
}

/// Anthropic reports utilization already as a percentage (`37.0` means 37%),
/// so never rescale it: a real 0.8% must stay 0.8%.
fn normalize_percent(value: &Value) -> Option<f64> {
    let raw = value.as_f64()?;
    Some(raw.clamp(0.0, 100.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_session_and_weekly_windows() {
        let value: Value = serde_json::from_str(
            r#"{
                "five_hour": {"utilization": 42.0, "resets_at": "2026-01-01T10:00:00Z"},
                "seven_day": {"utilization": 63.0, "resets_at": "2026-01-05T10:00:00Z"},
                "seven_day_opus": null
            }"#,
        )
        .unwrap();
        let windows = parse_anthropic_usage(&value);
        assert_eq!(windows.len(), 2);
        assert_eq!(windows[0].kind, "session");
        assert!((windows[0].used_percent - 42.0).abs() < 0.01);
        assert_eq!(windows[1].kind, "weekly");
        assert!((windows[1].used_percent - 63.0).abs() < 0.01);
        assert_eq!(
            windows[1].resets_at.as_deref(),
            Some("2026-01-05T10:00:00Z")
        );
    }

    #[test]
    fn small_percentages_are_not_rescaled() {
        let value: Value = serde_json::from_str(r#"{"five_hour":{"utilization":0.8}}"#).unwrap();
        let windows = parse_anthropic_usage(&value);
        assert!((windows[0].used_percent - 0.8).abs() < 0.001);
    }

    #[test]
    fn reports_credits_only_when_enabled() {
        let value: Value = serde_json::from_str(
            r#"{
                "five_hour": {"utilization": 0.1},
                "extra_usage": {"is_enabled": true, "monthly_limit": 20, "used_credits": 5}
            }"#,
        )
        .unwrap();
        let windows = parse_anthropic_usage(&value);
        let credits = windows
            .iter()
            .find(|window| window.kind == "credits")
            .unwrap();
        assert!((credits.used_percent - 25.0).abs() < 0.01);
        assert!(credits
            .detail
            .as_deref()
            .unwrap()
            .contains("$5.00 of $20.00"));
    }

    #[test]
    fn missing_quota_fields_yield_no_windows() {
        let value: Value = serde_json::from_str(r#"{"five_hour": null}"#).unwrap();
        assert!(parse_anthropic_usage(&value).is_empty());
    }

    #[test]
    fn unknown_provider_is_local_with_an_honest_note() {
        let report = provider_usage("opencode", "ready");
        assert_eq!(report.source, "none");
        assert!(report.windows.is_empty());
        assert!(report.note.unwrap().contains("does not expose"));
    }
}
