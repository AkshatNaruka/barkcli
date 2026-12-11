//! `models` routes: providers and model catalog (moved verbatim from lib.rs in M4b; pure move).
#![allow(unused_imports)]

use crate::*;

#[derive(Debug, Default, Deserialize)]
pub(crate) struct ProviderListQuery {
    /// `?refresh=1` forces a live probe (used by "Recheck"). Plain loads use
    /// the short-lived cache so thread mounts do not spawn every CLI.
    #[serde(default)]
    refresh: Option<String>,
}

pub(crate) async fn list_providers_handler(
    Query(query): Query<ProviderListQuery>,
) -> Json<serde_json::Value> {
    let registry = barkcli_core::runtime::ProviderRegistry::standard();
    let force = matches!(
        query.refresh.as_deref(),
        Some("1") | Some("true") | Some("yes")
    );
    let providers = if force {
        registry.statuses_fresh()
    } else {
        registry.statuses()
    };
    Json(serde_json::to_value(providers).unwrap_or(serde_json::json!([])))
}

pub(crate) async fn probe_provider_handler(
    Path(provider_id): Path<String>,
) -> Result<Json<serde_json::Value>, ServerError> {
    let registry = barkcli_core::runtime::ProviderRegistry::standard();
    let provider_id = barkcli_core::runtime::provider::canonical_provider_id(&provider_id);
    let adapter = registry
        .get(&provider_id)
        .ok_or_else(|| ServerError::bad(format!("unknown provider: {provider_id}")))?;
    let status = adapter.probe();
    // A probe is authoritative: let the next list call reuse it.
    barkcli_core::runtime::provider::remember_provider_status(&status);
    Ok(Json(
        serde_json::to_value(status).unwrap_or(serde_json::json!(null)),
    ))
}

/// Models the local CLI actually reports. An empty list means the provider
/// takes a free-form model id; it never means "use a made-up default".
pub(crate) async fn provider_models_handler(
    Path(provider_id): Path<String>,
) -> Result<Json<Vec<String>>, ServerError> {
    let registry = barkcli_core::runtime::ProviderRegistry::standard();
    let provider_id = barkcli_core::runtime::provider::canonical_provider_id(&provider_id);
    let models = registry
        .models(&provider_id)
        .ok_or_else(|| ServerError::bad(format!("unknown provider: {provider_id}")))?;
    Ok(Json(models))
}

pub(crate) async fn model_sync_status_handler() -> Result<Json<serde_json::Value>, ServerError> {
    let report = barkcli_core::runtime::provider::get_model_sync_status();
    Ok(Json(serde_json::to_value(report).unwrap_or(serde_json::json!({}))))
}

pub(crate) async fn model_sync_handler() -> Result<Json<serde_json::Value>, ServerError> {
    let report = tokio::task::spawn_blocking(barkcli_core::runtime::provider::sync_all_models)
        .await
        .map_err(|e| ServerError::internal(e.to_string()))?
        .map_err(|e| ServerError::internal(e.to_string()))?;
    Ok(Json(serde_json::to_value(report).unwrap_or(serde_json::json!({}))))
}

#[derive(Deserialize)]
pub(crate) struct CustomModelRequest {
    provider: String,
    model: String,
    #[serde(default)]
    action: Option<String>,
}

pub(crate) async fn model_custom_handler(
    Json(req): Json<CustomModelRequest>,
) -> Result<Json<serde_json::Value>, ServerError> {
    let provider = req.provider.trim();
    let model = req.model.trim();
    if provider.is_empty() || model.is_empty() {
        return Err(ServerError::bad("provider and model are required"));
    }
    let action = req.action.as_deref().unwrap_or("add");
    let models = if action == "remove" || action == "delete" {
        barkcli_core::runtime::provider::remove_custom_model(provider, model)
    } else {
        barkcli_core::runtime::provider::add_custom_model(provider, model)
    }
    .map_err(|e| ServerError::bad(e.to_string()))?;

    Ok(Json(serde_json::json!({
        "ok": true,
        "provider": provider,
        "models": models,
    })))
}

#[derive(Deserialize)]
pub(crate) struct ModelSettingsRequest {
    auto_sync: bool,
}

pub(crate) async fn model_settings_handler(
    Json(req): Json<ModelSettingsRequest>,
) -> Result<Json<serde_json::Value>, ServerError> {
    let auto_sync = barkcli_core::runtime::provider::set_auto_sync(req.auto_sync)
        .map_err(|e| ServerError::bad(e.to_string()))?;
    Ok(Json(serde_json::json!({
        "ok": true,
        "auto_sync": auto_sync,
    })))
}
