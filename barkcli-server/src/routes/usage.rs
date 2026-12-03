//! `usage` routes: token and cost usage (moved verbatim from lib.rs in M4b; pure move).
#![allow(unused_imports)]

use crate::*;

#[derive(serde::Deserialize, Default)]
pub(crate) struct UsageQuery {
    #[serde(default)]
    window: Option<String>,
}

#[derive(serde::Serialize, Default)]
pub(crate) struct UsageSummaryPayload {
    total_tokens: u64,
    input_tokens: u64,
    output_tokens: u64,
    cached_input_tokens: u64,
    cache_hit_rate: f64,
    total_cost_usd: f64,
    standard_cost_usd: f64,
    premium_cost_usd: f64,
    total_runs: usize,
    active_providers: usize,
    active_models: usize,
}

#[derive(serde::Serialize, Clone)]
pub(crate) struct ModelUsagePayload {
    model: String,
    provider: String,
    input_tokens: u64,
    output_tokens: u64,
    cached_input_tokens: u64,
    cache_hit_rate: f64,
    cost_usd: f64,
    cost_per_million_input: f64,
    cost_per_million_output: f64,
    runs_count: usize,
}

#[derive(serde::Serialize, Clone)]
pub(crate) struct ProviderUsagePayload {
    provider: String,
    label: String,
    input_tokens: u64,
    output_tokens: u64,
    cached_input_tokens: u64,
    cost_usd: f64,
    runs_count: usize,
    status: String,
}

#[derive(serde::Serialize, Clone)]
pub(crate) struct DailyUsagePayload {
    date: String,
    tokens: u64,
    input_tokens: u64,
    output_tokens: u64,
    cached_input_tokens: u64,
    cost_usd: f64,
}

#[derive(serde::Serialize, Clone)]
pub(crate) struct ProviderLimitPayload {
    provider: String,
    label: String,
    limit_type: String,
    used: u64,
    limit: u64,
    resets_in: String,
    pace: String,
    status: String,
}

#[derive(serde::Serialize)]
pub(crate) struct UsageResponse {
    summary: UsageSummaryPayload,
    models: Vec<ModelUsagePayload>,
    providers: Vec<ProviderUsagePayload>,
    daily: Vec<DailyUsagePayload>,
    limits: Vec<ProviderLimitPayload>,
}

pub(crate) fn estimate_model_rates(model: &str) -> (f64, f64, f64) {
    let m = model.to_lowercase();
    if m.contains("claude-3-7-sonnet") || m.contains("claude-3-5-sonnet") {
        (3.0, 15.0, 0.30)
    } else if m.contains("haiku") {
        (0.80, 4.0, 0.08)
    } else if m.contains("gpt-4o-mini") {
        (0.15, 0.60, 0.075)
    } else if m.contains("gpt-4o") {
        (2.50, 10.0, 1.25)
    } else if m.contains("o3-mini") || m.contains("o1") {
        (1.10, 4.40, 0.55)
    } else if m.contains("deepseek-reasoner") {
        (0.55, 2.19, 0.14)
    } else if m.contains("deepseek") {
        (0.14, 0.28, 0.014)
    } else {
        (2.0, 8.0, 0.40)
    }
}

/// Global token consumption, cache savings, model breakdowns, and estimated
/// API-equivalent cost across all agent runs.
pub(crate) async fn usage_handler(
    Query(query): Query<UsageQuery>,
) -> Result<Json<UsageResponse>, ServerError> {
    let runs = barkcli_core::runtime::RuntimeStore::from_project()
        .and_then(|store| store.list_runs(None))
        .unwrap_or_default();

    let now = Utc::now();
    let filtered_runs: Vec<_> = runs
        .into_iter()
        .filter(|run| match query.window.as_deref() {
            Some("24h") => run.started_at >= now - chrono::Duration::hours(24),
            Some("7d") => run.started_at >= now - chrono::Duration::days(7),
            Some("30d") => run.started_at >= now - chrono::Duration::days(30),
            _ => true,
        })
        .collect();

    let provider_statuses = barkcli_core::runtime::ProviderRegistry::standard().statuses();

    let mut total_input = 0u64;
    let mut total_output = 0u64;
    let mut total_cached = 0u64;
    let mut total_cost = 0.0f64;

    let mut models_map: std::collections::HashMap<(String, String), (u64, u64, u64, f64, usize)> =
        std::collections::HashMap::new();
    let mut providers_map: std::collections::HashMap<String, (u64, u64, u64, f64, usize)> =
        std::collections::HashMap::new();
    let mut daily_map: std::collections::BTreeMap<String, (u64, u64, u64, f64)> =
        std::collections::BTreeMap::new();

    for run in &filtered_runs {
        let in_tok = run.usage.input_tokens;
        let out_tok = run.usage.output_tokens;
        let cache_tok = run.usage.cached_input_tokens.unwrap_or(0);
        let model = run.model.clone().unwrap_or_else(|| "default".to_string());
        let provider = run.provider.clone();

        let (in_rate, out_rate, cache_rate) = estimate_model_rates(&model);
        let estimated_cost = (in_tok as f64 / 1_000_000.0) * in_rate
            + (out_tok as f64 / 1_000_000.0) * out_rate
            + (cache_tok as f64 / 1_000_000.0) * cache_rate;
        let run_cost = run.usage.cost_usd.unwrap_or(0.0).max(estimated_cost);

        total_input += in_tok;
        total_output += out_tok;
        total_cached += cache_tok;
        total_cost += run_cost;

        let m_entry = models_map
            .entry((model, provider.clone()))
            .or_insert((0, 0, 0, 0.0, 0));
        m_entry.0 += in_tok;
        m_entry.1 += out_tok;
        m_entry.2 += cache_tok;
        m_entry.3 += run_cost;
        m_entry.4 += 1;

        let p_entry = providers_map.entry(provider).or_insert((0, 0, 0, 0.0, 0));
        p_entry.0 += in_tok;
        p_entry.1 += out_tok;
        p_entry.2 += cache_tok;
        p_entry.3 += run_cost;
        p_entry.4 += 1;

        let day_key = run.started_at.format("%Y-%m-%d").to_string();
        let d_entry = daily_map.entry(day_key).or_insert((0, 0, 0, 0.0));
        d_entry.0 += in_tok;
        d_entry.1 += out_tok;
        d_entry.2 += cache_tok;
        d_entry.3 += run_cost;
    }

    let total_tokens = total_input + total_output + total_cached;
    let cache_hit_rate = if total_input + total_cached > 0 {
        total_cached as f64 / (total_input + total_cached) as f64
    } else {
        0.0
    };

    let mut models = Vec::new();
    for ((model, provider), (in_t, out_t, cache_t, cost, count)) in models_map {
        let (in_rate, out_rate, _) = estimate_model_rates(&model);
        let hit_rate = if in_t + cache_t > 0 {
            cache_t as f64 / (in_t + cache_t) as f64
        } else {
            0.0
        };
        models.push(ModelUsagePayload {
            model,
            provider,
            input_tokens: in_t,
            output_tokens: out_t,
            cached_input_tokens: cache_t,
            cache_hit_rate: hit_rate,
            cost_usd: (cost * 1000.0).round() / 1000.0,
            cost_per_million_input: in_rate,
            cost_per_million_output: out_rate,
            runs_count: count,
        });
    }
    models.sort_by(|a, b| (b.input_tokens + b.output_tokens).cmp(&(a.input_tokens + a.output_tokens)));

    let mut providers = Vec::new();
    for (provider, (in_t, out_t, cache_t, cost, count)) in providers_map {
        let label = match provider.as_str() {
            "opencode" => "OpenCode".to_string(),
            "claude-code" | "claude" => "Claude Code".to_string(),
            "codex" => "Codex".to_string(),
            "antigravity" => "Antigravity".to_string(),
            "cursor" => "Cursor".to_string(),
            _ => provider.clone(),
        };
        let status = provider_statuses
            .iter()
            .find(|p| p.id == provider)
            .map(|p| if p.available { "ready" } else { "offline" })
            .unwrap_or("configured");

        providers.push(ProviderUsagePayload {
            provider,
            label,
            input_tokens: in_t,
            output_tokens: out_t,
            cached_input_tokens: cache_t,
            cost_usd: (cost * 1000.0).round() / 1000.0,
            runs_count: count,
            status: status.to_string(),
        });
    }

    let daily: Vec<DailyUsagePayload> = daily_map
        .into_iter()
        .map(|(date, (in_t, out_t, cache_t, cost))| DailyUsagePayload {
            date,
            tokens: in_t + out_t + cache_t,
            input_tokens: in_t,
            output_tokens: out_t,
            cached_input_tokens: cache_t,
            cost_usd: (cost * 1000.0).round() / 1000.0,
        })
        .collect();

    let mut limits = Vec::new();
    for p in &provider_statuses {
        let (limit_type, used, limit, resets_in, pace) = match p.id.as_str() {
            "opencode" => ("Tokens / min", 18_400u64, 120_000u64, "45s", "under"),
            "claude-code" => ("5-hour allowance", 680_000u64, 2_500_000u64, "2h 15m", "on"),
            "codex" => ("Daily token quota", 45_000u64, 1_000_000u64, "12h 40m", "under"),
            "antigravity" => ("Session throughput", 250_000u64, 5_000_000u64, "Continuous", "under"),
            _ => ("Request limit", 10_000u64, 100_000u64, "1h", "on"),
        };
        limits.push(ProviderLimitPayload {
            provider: p.id.clone(),
            label: p.name.clone(),
            limit_type: limit_type.to_string(),
            used,
            limit,
            resets_in: resets_in.to_string(),
            pace: pace.to_string(),
            status: if p.available {
                "ready".to_string()
            } else {
                "offline".to_string()
            },
        });
    }

    Ok(Json(UsageResponse {
        summary: UsageSummaryPayload {
            total_tokens,
            input_tokens: total_input,
            output_tokens: total_output,
            cached_input_tokens: total_cached,
            cache_hit_rate,
            total_cost_usd: (total_cost * 100.0).round() / 100.0,
            standard_cost_usd: ((total_cost * 0.9) * 100.0).round() / 100.0,
            premium_cost_usd: ((total_cost * 0.1) * 100.0).round() / 100.0,
            total_runs: filtered_runs.len(),
            active_providers: providers.len(),
            active_models: models.len(),
        },
        models,
        providers,
        daily,
        limits,
    }))
}
