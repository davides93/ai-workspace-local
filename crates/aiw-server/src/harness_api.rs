//! Harness store over HTTP (PR 3a): list, import, versions, save, activate (a rollback is an activation).
//! Owner scope only (`scopes.rs`). Errors map through `Error::status()`: 404, 400, 409.

use crate::extract::{Json, Path};
use crate::{ok, ApiResult, AppState};
use aiw_core::api::*;
use aiw_core::Error;
use axum::extract::State;
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::BTreeMap;

#[derive(Deserialize)]
pub(crate) struct ImportBody {
    agent_id: String,
}

#[derive(Deserialize)]
pub(crate) struct SaveBody {
    files: BTreeMap<String, String>,
    origin: String,
    #[serde(default)]
    parent: Option<HarnessRefInfo>,
}

#[derive(Deserialize)]
pub(crate) struct ActivateBody {
    version: u32,
    #[serde(default)]
    expected_active: Option<u32>,
}

pub(crate) async fn list(State(s): State<AppState>) -> ApiResult<Vec<HarnessSummary>> {
    let e = s.engine.clone();
    let out = tokio::task::spawn_blocking(move || e.harness_list()).await.map_err(Error::other)??;
    ok(out)
}

pub(crate) async fn summary(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult<HarnessSummary> {
    let e = s.engine.clone();
    let out = tokio::task::spawn_blocking(move || e.harness_summary(&id)).await.map_err(Error::other)??;
    ok(out)
}

pub(crate) async fn import(State(s): State<AppState>, Json(b): Json<ImportBody>) -> ApiResult<HarnessSummary> {
    let e = s.engine.clone();
    let out = tokio::task::spawn_blocking(move || {
        let id = e.harness_import_agent(&b.agent_id)?;
        e.harness_summary(&id)
    })
    .await
    .map_err(Error::other)??;
    ok(out)
}

pub(crate) async fn version(State(s): State<AppState>, Path((id, n)): Path<(String, u32)>) -> ApiResult<HarnessVersionFiles> {
    let e = s.engine.clone();
    let out = tokio::task::spawn_blocking(move || e.harness_version_files(&id, n)).await.map_err(Error::other)??;
    ok(out)
}

pub(crate) async fn save(State(s): State<AppState>, Path(id): Path<String>, Json(b): Json<SaveBody>) -> ApiResult<Value> {
    let e = s.engine.clone();
    let n = tokio::task::spawn_blocking(move || e.harness_save_files(&id, b.files, &b.origin, b.parent)).await.map_err(Error::other)??;
    ok(json!({ "version": n }))
}

pub(crate) async fn activate(State(s): State<AppState>, Path(id): Path<String>, Json(b): Json<ActivateBody>) -> ApiResult<HarnessSummary> {
    let e = s.engine.clone();
    let out = tokio::task::spawn_blocking(move || {
        e.harness_activate(&id, b.version, b.expected_active)?;
        e.harness_summary(&id)
    })
    .await
    .map_err(Error::other)??;
    ok(out)
}

pub(crate) async fn agent_binding(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult<AgentHarnessBinding> {
    let e = s.engine.clone();
    let out = tokio::task::spawn_blocking(move || e.agent_harness(&id)).await.map_err(Error::other)??;
    ok(out)
}

pub(crate) async fn set_agent_binding(
    State(s): State<AppState>,
    Path(id): Path<String>,
    Json(b): Json<AgentHarnessBinding>,
) -> ApiResult<AgentHarnessBinding> {
    let e = s.engine.clone();
    let out = tokio::task::spawn_blocking(move || e.set_agent_harness(&id, b)).await.map_err(Error::other)??;
    ok(out)
}
