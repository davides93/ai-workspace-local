//! Harness store over HTTP (PR 3a): list, import, versions, save, activate (a rollback is an activation).
//! Owner scope only (`scopes.rs`). Errors map through `Error::status()`: 404, 400, 409.

use crate::extract::{Json, Path};
use crate::{ok, ApiResult, AppState};
use aiw_core::api::*;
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
    ok(s.engine.harness_list()?)
}

pub(crate) async fn summary(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult<HarnessSummary> {
    ok(s.engine.harness_summary(&id)?)
}

pub(crate) async fn import(State(s): State<AppState>, Json(b): Json<ImportBody>) -> ApiResult<HarnessSummary> {
    let id = s.engine.harness_import_agent(&b.agent_id)?;
    ok(s.engine.harness_summary(&id)?)
}

pub(crate) async fn version(State(s): State<AppState>, Path((id, n)): Path<(String, u32)>) -> ApiResult<HarnessVersionFiles> {
    ok(s.engine.harness_version_files(&id, n)?)
}

pub(crate) async fn save(State(s): State<AppState>, Path(id): Path<String>, Json(b): Json<SaveBody>) -> ApiResult<Value> {
    let n = s.engine.harness_save_files(&id, b.files, &b.origin, b.parent)?;
    ok(json!({ "version": n }))
}

pub(crate) async fn activate(State(s): State<AppState>, Path(id): Path<String>, Json(b): Json<ActivateBody>) -> ApiResult<HarnessSummary> {
    s.engine.harness_activate(&id, b.version, b.expected_active)?;
    ok(s.engine.harness_summary(&id)?)
}

pub(crate) async fn agent_binding(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult<AgentHarnessBinding> {
    ok(s.engine.agent_harness(&id)?)
}

pub(crate) async fn set_agent_binding(
    State(s): State<AppState>,
    Path(id): Path<String>,
    Json(b): Json<AgentHarnessBinding>,
) -> ApiResult<AgentHarnessBinding> {
    ok(s.engine.set_agent_harness(&id, b)?)
}
