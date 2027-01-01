//! HTTP surface of the engine (architecture §8). The same [`router`] serves `aiw serve` over TCP
//! and the Tauri shells in-process (tower `oneshot`), so every client sees one API.

mod a2a;
mod agui;
mod agui_wire;
mod anthropic;
mod backup_api;
mod extract;
mod gateway;
pub mod gateway_logs;
mod harness_api;
mod kb_api;
mod mcp_server;
pub mod mesh;
mod responses;
mod scopes;
mod security;
mod tls;
mod tokens_api;

use aiw_core::api::*;
use aiw_core::{Error, Locale};
use aiw_engine::{Engine, PairOutcome};
use axum::body::Body;
use axum::extract::{ConnectInfo, DefaultBodyLimit, FromRequestParts, Request, State};
use axum::http::StatusCode;
use axum::middleware::{self, Next};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, patch, post, put};
use axum::Router;
use extract::{Json, Path, Query};
use futures::stream::{self, Stream, StreamExt};
use serde::Deserialize;
use serde_json::{json, Map, Value};
use std::convert::Infallible;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::time::Duration;
use tower_http::services::{ServeDir, ServeFile};

/// Re-exported so shells can keep a router without depending on axum directly.
pub type AxumRouter = Router;

pub struct ApiError {
    pub error: Error,
    pub code: Option<&'static str>,
    pub params: Option<Value>,
}

impl ApiError {
    pub fn new(error: Error) -> Self {
        Self { error, code: None, params: None }
    }
    pub fn with_code(error: Error, code: &'static str) -> Self {
        Self { error, code: Some(code), params: None }
    }
    #[allow(dead_code)]
    pub fn with_code_and_params(error: Error, code: &'static str, params: Value) -> Self {
        Self { error, code: Some(code), params: Some(params) }
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let status = StatusCode::from_u16(self.error.status()).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
        let mut body = Map::new();
        body.insert("error".into(), Value::String(self.error.to_string()));
        if let Some(error_code) = self.code {
            body.insert("error_code".into(), Value::String(error_code.to_string()));
        }
        if let Some(error_params) = self.params {
            body.insert("error_params".into(), error_params);
        }
        if let Some(code) = self.error.code() {
            body.insert("code".into(), Value::String(code.to_string()));
        }
        if let Some(params) = self.error.params() {
            if !params.is_empty() {
                body.insert("params".into(), Value::Object(params.clone()));
            }
        }
        (status, Json(Value::Object(body))).into_response()
    }
}

/// Effective locale negotiated for the current HTTP request from `Accept-Language` and `ui.language`.
#[derive(Clone, Copy, Debug)]
struct RequestLocale(Locale);

impl FromRequestParts<AppState> for RequestLocale {
    type Rejection = Infallible;

    async fn from_request_parts(parts: &mut axum::http::request::Parts, state: &AppState) -> Result<Self, Self::Rejection> {
        if let Some(&locale) = parts.extensions.get::<Locale>() {
            return Ok(RequestLocale(locale));
        }
        let accept_lang = parts.headers.get(axum::http::header::ACCEPT_LANGUAGE).and_then(|v| v.to_str().ok());
        Ok(RequestLocale(state.engine.resolve_locale(accept_lang)))
    }
}

async fn request_locale_middleware(State(st): State<AppState>, mut req: Request, next: Next) -> Response {
    let accept_lang = req.headers().get(axum::http::header::ACCEPT_LANGUAGE).and_then(|v| v.to_str().ok());
    let locale = st.engine.resolve_locale(accept_lang);
    req.extensions_mut().insert(locale);
    aiw_engine::with_request_locale(locale, next.run(req)).await
}

impl From<Error> for ApiError {
    fn from(e: Error) -> Self {
        ApiError::new(e)
    }
}

type ApiResult<T> = Result<Json<T>, ApiError>;

fn ok<T>(v: T) -> ApiResult<T> {
    Ok(Json(v))
}

#[derive(Clone)]
pub struct AppState {
    pub engine: Engine,
    /// What the AG-UI endpoint keeps in memory: its lookups and the runs paused on an interrupt (see `agui`).
    pub(crate) agui: agui::Threads,
    /// In-memory bounded ring buffer and live broadcast stream for `/v1/*` gateway requests.
    pub(crate) gateway_logs: gateway_logs::GatewayLogStore,
}

/// What the authentication middleware decided about a request, for the handlers that need to know.
#[derive(Clone, Debug)]
pub(crate) struct AuthContext {
    /// The token the request carried (`None`: this computer without a token).
    pub token: Option<aiw_engine::tokens::TokenAuth>,
    /// May this caller do everything (the owner on this computer or over TLS, or this computer without a token)?
    pub full: bool,
}

/// Is this request coming from this machine (or from the in-process Tauri dispatcher) with full
/// rights? A token that is not `full` (a paired device's, even over loopback) is not "local": the
/// routes that make the engine read this computer's files refuse it.
fn is_local(req: &Request) -> bool {
    let on_machine = match req.extensions().get::<ConnectInfo<SocketAddr>>() {
        Some(ConnectInfo(addr)) => addr.ip().to_canonical().is_loopback(),
        None => true,
    };
    on_machine && req.extensions().get::<AuthContext>().is_none_or(|c| c.full)
}

fn client_ip(req: &Request) -> Option<String> {
    req.extensions().get::<ConnectInfo<SocketAddr>>().map(|c| c.0.ip().to_canonical().to_string())
}

fn rejection(status: StatusCode, msg: &str, error_code: Option<&'static str>, error_params: Option<Value>) -> Response {
    let mut body = json!({ "error": msg });
    if let Some(code) = error_code {
        body["error_code"] = json!(code);
    }
    if let Some(params) = error_params {
        body["error_params"] = params;
    }
    (status, Json(body)).into_response()
}

/// Authentication, authorisation by scope, and CSRF/DNS-rebinding defence (see [`security`] and
/// [`scopes`]).
///
/// * A request that carries a valid token passes the origin rules (a forged request cannot carry
///   one) and is then held to the token's scopes: the owner token is `full` from this computer or
///   over TLS, and a paired device's token is `device`.
/// * A token that was revoked or has expired is refused with 401, wherever the request comes from.
///   A token that is not one of ours counts as no token (and costs the client address a strike).
/// * A request without a valid token passes only when it comes from this machine and is not a web
///   page acting on its own (loopback `Host`, allowed `Origin`), or when it is a pairing attempt.
async fn auth(State(st): State<AppState>, mut req: Request, next: Next) -> Response {
    use aiw_engine::tokens::{Scope, TokenCheck, TokenKind};
    use scopes::Required;
    let path = req.uri().path().to_string();
    if !security::is_guarded(&path) {
        return next.run(req).await;
    }
    let started = std::time::Instant::now();
    req.extensions_mut().insert(extract::RequestStarted(started));
    let method = req.method().as_str().to_string();
    let peer = security::peer(&req);
    let ip = client_ip(&req);
    let presented = security::presented_tokens(&req);

    // Bad tokens from the network are rate limited per client address (this computer is exempt: whoever
    // runs code here can read the token file anyway).
    if !presented.is_empty() && peer == security::Peer::Remote {
        if let Some(wait) = ip.as_deref().and_then(|ip| st.engine.token_lockout(ip)) {
            let secs = wait.as_secs() + u64::from(wait.subsec_nanos() > 0);
            let msg = format!("troppi token non validi da questo indirizzo: riprova tra {}", human_wait(secs));
            st.gateway_logs.record_rejection(
                &method,
                &path,
                req.headers(),
                StatusCode::TOO_MANY_REQUESTS.as_u16(),
                &msg,
                started.elapsed().as_millis() as u64,
            );
            let mut res =
                rejection(StatusCode::TOO_MANY_REQUESTS, &msg, Some("auth.token_rate_limited"), Some(json!({ "retry_after_s": secs })));
            res.headers_mut().insert(axum::http::header::RETRY_AFTER, secs.into());
            return res;
        }
    }

    let mut valid = None;
    let mut dead: Option<(String, String, bool)> = None;
    for t in &presented {
        match st.engine.authenticate_token(t, ip.as_deref()) {
            TokenCheck::Valid(a) => {
                valid = Some(a);
                break;
            }
            TokenCheck::Revoked { id, name } => dead = Some((id, name, false)),
            TokenCheck::Expired { id, name } => dead = Some((id, name, true)),
            TokenCheck::Unknown => {}
        }
    }
    if valid.is_none() {
        if let Some((id, name, expired)) = dead {
            st.engine.audit_token_rejected(
                &id,
                &name,
                if expired { "usato dopo la scadenza" } else { "usato dopo la revoca" },
                ip.as_deref(),
            );
            let msg = if expired {
                "il token è scaduto: ne serve uno nuovo"
            } else {
                "il token è stato revocato: accoppia di nuovo il dispositivo o crea un nuovo token"
            };
            st.gateway_logs.record_rejection(
                &method,
                &path,
                req.headers(),
                StatusCode::UNAUTHORIZED.as_u16(),
                msg,
                started.elapsed().as_millis() as u64,
            );
            return rejection(StatusCode::UNAUTHORIZED, msg, Some(if expired { "auth.token_expired" } else { "auth.token_revoked" }), None);
        }
        if !presented.is_empty() && peer == security::Peer::Remote {
            if let Some(ip) = ip.as_deref() {
                st.engine.token_failure(ip);
            }
        }
    }

    // Who is calling and with which scopes.
    let tls = security::is_tls(&req);
    let on_machine = peer != security::Peer::Remote;
    let (ctx, legacy_owner) = match valid {
        Some(a) => {
            // The owner token is the token of this computer. A request from elsewhere that carries it over
            // plain HTTP is what a device paired before per-device tokens looks like (and what anyone who
            // sniffed the LAN could send): it gets a paired device's rights, not the owner's.
            let owner_remote_plain = a.kind == TokenKind::Owner && !on_machine && !tls;
            let full = a.scopes.contains(&Scope::Full) && !owner_remote_plain;
            let mut a = a;
            if owner_remote_plain {
                a.scopes = vec![Scope::Device];
            }
            (AuthContext { token: Some(a), full }, owner_remote_plain)
        }
        None => {
            let refusal = match peer {
                security::Peer::InProcess => None,
                security::Peer::Loopback => security::check_loopback(&req, &st),
                // Pairing is how a LAN device gets its token; a web page must still not be able to try codes.
                security::Peer::Remote if path == "/api/pair" => security::check_origin(&req, &st),
                security::Peer::Remote => {
                    let msg = "serve il token di pairing per l'accesso dalla rete";
                    st.gateway_logs.record_rejection(
                        &method,
                        &path,
                        req.headers(),
                        StatusCode::UNAUTHORIZED.as_u16(),
                        msg,
                        started.elapsed().as_millis() as u64,
                    );
                    return rejection(StatusCode::UNAUTHORIZED, msg, Some("auth.pairing_token_required"), None);
                }
            };
            if let Some(refusal) = refusal {
                if gateway_logs::is_gateway_path(&path) {
                    let reason = if req.headers().contains_key(axum::http::header::ORIGIN) {
                        "origine non consentita"
                    } else if req.headers().contains_key("sec-fetch-site") {
                        "richiesta cross-site non consentita"
                    } else {
                        "host non consentito"
                    };
                    st.gateway_logs.record_rejection(
                        &method,
                        &path,
                        req.headers(),
                        refusal.status().as_u16(),
                        reason,
                        started.elapsed().as_millis() as u64,
                    );
                }
                return refusal;
            }
            (AuthContext { token: None, full: peer != security::Peer::Remote }, false)
        }
    };

    // The route's minimum scope: no entry in the table means `full` only.
    let needed = scopes::required_scope(req.method().as_str(), &path).unwrap_or(Required::Scope(Scope::Full));
    let allowed = match needed {
        Required::Public => true,
        Required::AnyToken => ctx.token.is_some(),
        Required::Scope(s) => match &ctx.token {
            None => ctx.full,
            Some(a) => (s == Scope::Full && ctx.full) || (s != Scope::Full && a.scopes.iter().any(|h| h.covers(s))),
        },
    };
    if !allowed {
        let (msg, code) = match (&ctx.token, needed) {
            (None, Required::AnyToken) => ("nessun token da lasciare: questa richiesta non ne usa uno", "auth.no_token_to_leave"),
            (Some(_), _) if legacy_owner => (
                "il token di questo computer, usato da un altro dispositivo senza TLS, ha solo i permessi di un dispositivo accoppiato: per questa funzione apri AI Workspace su questo computer, oppure attiva TLS (server.tls) o accoppia di nuovo il dispositivo",
                "auth.owner_token_over_lan",
            ),
            (Some(a), Required::Scope(Scope::Gateway | Scope::A2a | Scope::Mcp)) if a.kind == TokenKind::Gateway => (
                "questo token di app non ha il permesso per questo servizio: crealo con l'ambito giusto in Sicurezza → Accessi e rete",
                "auth.gateway_scope_denied",
            ),
            _ => ("questo token non ha il permesso per questa funzione: serve l'accesso completo di questo computer", "auth.insufficient_scope"),
        };
        st.gateway_logs.record_rejection(
            &method,
            &path,
            req.headers(),
            StatusCode::FORBIDDEN.as_u16(),
            msg,
            started.elapsed().as_millis() as u64,
        );
        return rejection(StatusCode::FORBIDDEN, msg, Some(code), None);
    }

    // The streams a token opens end when the token is revoked (or expires).
    let bound = ctx.token.clone().filter(|a| a.kind != TokenKind::Owner);
    let revocations = bound.as_ref().map(|_| st.engine.token_revocations());
    req.extensions_mut().insert(ctx);
    let mut res = next.run(req).await;
    if legacy_owner {
        res.headers_mut().insert("x-aiw-notice", axum::http::HeaderValue::from_static("owner-token-over-lan"));
    }
    match (bound, revocations) {
        (Some(a), Some(rx)) => tokens_api::end_with_token(res, st.engine.clone(), a, rx),
        _ => res,
    }
}

/// Builds the full API router. `ui_dir` serves the web UI (`apps/ui/dist`) when present.
pub fn router(engine: Engine, ui_dir: Option<PathBuf>) -> Router {
    let st = AppState { engine, agui: Default::default(), gateway_logs: Default::default() };
    let api = Router::new()
        .route("/api/system", get(system))
        .route("/api/system/telemetry", get(system_telemetry))
        .route("/api/events", get(workspace_events_sse))
        .route("/api/gateway/logs", get(gateway_logs_snapshot).delete(gateway_logs_clear))
        .route("/api/gateway/logs/stream", get(gateway_logs_sse))
        .route("/api/gateway/logs/capture", put(gateway_logs_set_capture))
        .route("/api/containers", get(containers))
        .route("/api/containers/computers/{agent}", get(agent_computer))
        .route("/api/containers/computers/{agent}/up", post(agent_computer_up))
        .route("/api/containers/computers/{agent}/down", post(agent_computer_down))
        .route("/api/kill", post(kill))
        // Read-only on purpose: a folder is added by the person in the macOS panel, through the shell
        // (see `aiw_engine::Engine::add_folders`), never through a route.
        .route("/api/folders", get(folders))
        .route("/api/pair", post(pair))
        .route("/api/auth/token", delete(tokens_api::revoke_self))
        .route("/api/tokens", get(tokens_api::list).post(tokens_api::create))
        .route("/api/tokens/{id}", delete(tokens_api::revoke))
        .route("/api/tokens/{id}/rotate", post(tokens_api::rotate))
        .route("/api/tls", get(tokens_api::tls_status))
        .route("/api/security/secrets", get(tokens_api::secrets_status))
        .route("/api/tls/ca.pem", get(tokens_api::tls_ca))
        .route("/api/tls/ca", get(tokens_api::tls_ca_json))
        .route("/api/backup", post(backup_api::create))
        .route("/api/backup/inspect", post(backup_api::inspect).layer(DefaultBodyLimit::max(backup_api::INSPECT_BODY_LIMIT)))
        .route("/api/diagnostics", get(backup_api::diagnostics))
        .route("/api/harness", get(harness_api::list))
        .route("/api/harness/import", post(harness_api::import))
        .route("/api/harness/{id}", get(harness_api::summary))
        .route("/api/harness/{id}/versions", post(harness_api::save))
        .route("/api/harness/{id}/versions/{n}", get(harness_api::version))
        .route("/api/harness/{id}/activate", post(harness_api::activate))
        .route("/api/update", get(update_status))
        .route("/api/update/check", post(update_check))
        .route("/api/update/download", post(update_download))
        .route("/api/update/install", post(update_install))
        .route("/api/runtimes", get(runtimes))
        .route("/api/runtimes/refresh", post(runtimes_refresh))
        .route("/api/runtimes/{id}/settings", put(runtime_settings))
        .route("/api/runtimes/{id}/logs", get(runtime_logs))
        .route("/api/runtimes/{id}/install-plan", get(runtime_install_plan))
        .route("/api/runtimes/{id}/install", get(runtime_install_status).post(runtime_install_start))
        .route("/api/runtimes/{id}/{action}", post(runtime_action))
        .route("/api/models", get(models))
        .route("/api/model-preview", post(preview_system_model))
        .route("/api/models/catalog", get(catalog))
        .route("/api/recommend", get(recommend))
        .route("/api/route", get(route_for_model))
        .route("/api/models/providers", get(model_providers))
        .route("/api/models/providers/{id}/auth", put(provider_auth))
        .route("/api/models/search", get(search_models))
        .route("/api/models/remote", get(remote_model))
        .route("/api/models/pull", post(pull))
        .route("/api/models/downloads", get(downloads))
        .route("/api/models/downloads/{id}/cancel", post(cancel_download))
        .route("/api/models/downloads/{id}", delete(clear_download))
        // Model ids can contain `/` (`hf-cache:org/repo/file`): a catch-all keeps them whole.
        // Also dispatches `PUT`/`DELETE /api/models/{*id}/load-config` for per-model load defaults.
        .route("/api/models/{*id}", put(put_model_route).delete(delete_model_route))
        .route("/api/profiles", get(profiles))
        .route("/api/profiles/{id}", put(save_profile).delete(delete_profile))
        .route("/api/agents", get(agents))
        .route("/api/agents/{id}", put(save_agent).delete(delete_agent))
        .route("/api/agents/{id}/harness", get(harness_api::agent_binding).put(harness_api::set_agent_binding))
        .route("/api/agents/{id}/routing", get(agent_routing).delete(reset_agent_routing))
        // The credentials of one agent: the owner only (the `/api/agents/**` rule of `scopes.rs`), and the value goes in, never out.
        .route("/api/agents/{id}/credentials", get(agent_credentials))
        .route("/api/agents/{id}/credentials/{name}", put(set_agent_credential).delete(delete_agent_credential))
        .route("/api/remote-agents", get(remote_agents))
        .route("/api/remote-agents/{id}", put(save_remote_agent).delete(delete_remote_agent))
        .route("/api/teams", get(teams))
        .route("/api/teams/{id}", get(get_team).put(save_team).delete(delete_team))
        .route("/api/policy", get(get_policy).put(put_policy))
        .route("/api/policy/analyze", post(analyze_policy_command))
        .route("/api/hooks", get(get_hooks).put(put_hooks))
        .route("/api/sessions", get(sessions).post(create_session))
        .route("/api/sessions/search", get(search_sessions))
        .route("/api/sessions/route", post(route_message).layer(DefaultBodyLimit::max(RUN_BODY_LIMIT)))
        .route("/api/sessions/export", get(export_all_sessions))
        .route("/api/sessions/import", post(import_sessions).layer(DefaultBodyLimit::max(CHAT_IMPORT_BODY_LIMIT)))
        .route("/api/sessions/{id}", get(get_session).patch(patch_session).delete(delete_session))
        .route("/api/sessions/{id}/save", post(save_session))
        .route("/api/sessions/{id}/export", get(export_session))
        .route("/api/sessions/{id}/branch", post(branch_session))
        .route("/api/sessions/{id}/split", post(split_session))
        .route("/api/sessions/{id}/worktree", get(worktree_status).delete(worktree_discard))
        .route("/api/sessions/{id}/worktree/apply", post(worktree_apply))
        .route("/api/sessions/{id}/messages", get(messages))
        .route("/api/sessions/{id}/versions", get(session_versions))
        .route("/api/sessions/{id}/messages/{mid}/edit", post(edit_message))
        .route("/api/sessions/{id}/messages/{mid}/regenerate", post(regenerate_message))
        .route("/api/sessions/{id}/messages/{mid}/versions", get(message_versions))
        .route("/api/sessions/{id}/messages/{mid}/versions/{vid}/activate", post(activate_message_version))
        .route("/api/sessions/{id}/attachments/{attachment_id}", get(get_attachment))
        .route("/api/sessions/{id}/messages/{mid}/feedback", put(set_feedback).delete(delete_feedback))
        .route("/api/sessions/{id}/feedback", get(session_feedback))
        .route("/api/sessions/{id}/reflect", post(reflect_session))
        .route("/api/lessons", get(lessons))
        .route("/api/lessons/{id}/approve", post(approve_lesson))
        .route("/api/lessons/{id}/reject", post(reject_lesson))
        .route("/api/kb/status", get(kb_api::status))
        .route("/api/kb/collections", get(kb_api::collections).post(kb_api::create_collection))
        .route("/api/kb/collections/{id}", patch(kb_api::patch_collection).delete(kb_api::delete_collection))
        .route(
            "/api/kb/collections/{id}/documents",
            get(kb_api::documents).post(kb_api::add_documents).layer(DefaultBodyLimit::max(RUN_BODY_LIMIT)),
        )
        .route("/api/kb/collections/{id}/folders", get(kb_api::watched_folders).post(kb_api::add_watched_folder))
        .route("/api/kb/collections/{id}/reindex", post(kb_api::reindex))
        .route("/api/kb/folders/{id}", patch(kb_api::patch_watched_folder).delete(kb_api::delete_watched_folder))
        .route("/api/kb/folders/{id}/sync", post(kb_api::sync_watched_folder))
        .route("/api/kb/documents/{id}", delete(kb_api::delete_document))
        .route("/api/kb/jobs/{id}/cancel", post(kb_api::cancel_job))
        .route("/api/kb/search", post(kb_api::search))
        .route("/api/kb/fetch-url", post(kb_api::fetch_url))
        .route("/api/memories", get(memories).post(create_memory).delete(delete_all_memories))
        .route("/api/memories/{id}", patch(patch_memory).delete(delete_memory))
        .route("/api/memories/{id}/forget", post(forget_memory))
        .route("/api/memories/{id}/restore", post(restore_memory))
        .route("/api/memories/{id}/approve", post(approve_memory))
        .route("/api/memories/{id}/reject", post(reject_memory))
        .route("/api/sessions/{id}/active-run", get(active_run))
        .route("/api/sessions/{id}/images", get(session_images))
        .route("/api/sessions/{id}/runs", post(start_run).layer(DefaultBodyLimit::max(RUN_BODY_LIMIT)))
        .route("/api/sessions/{id}/runs/retry", post(retry_run))
        .route(
            "/api/sessions/{id}/queue",
            get(list_session_queue).post(enqueue_session_message).layer(DefaultBodyLimit::max(RUN_BODY_LIMIT)),
        )
        .route(
            "/api/sessions/{id}/queue/{item_id}",
            patch(update_session_queued_message).delete(delete_session_queued_message).layer(DefaultBodyLimit::max(RUN_BODY_LIMIT)),
        )
        .route("/api/sessions/{id}/queue/{item_id}/send-now", post(send_session_queued_message_now))
        .route("/api/sessions/{id}/compare", get(session_compares).post(start_compare).layer(DefaultBodyLimit::max(RUN_BODY_LIMIT)))
        .route("/api/sessions/{id}/compare/{group_id}/select", post(select_compare_candidate))
        .route("/api/sessions/{id}/compare/{group_id}/merge", post(merge_compare_responses))
        .route("/api/sessions/{id}/checkpoints", get(session_checkpoints))
        .route("/api/runs/{id}/cancel", post(cancel_run))
        .route("/api/runs/{id}/checkpoint", get(run_checkpoint))
        .route("/api/runs/{id}/rewind", post(run_rewind))
        .route("/api/runs/{id}/events", get(run_events_sse))
        .route("/api/runs/{id}/events.json", get(run_events_json))
        .route("/api/approvals", get(approvals))
        .route("/api/approvals/{id}", post(respond_approval))
        .route("/api/questions", get(questions))
        .route("/api/questions/{id}", post(respond_question))
        // The live view of the controlled browser and the human takeover: the owner's (see `scopes.rs`).
        .route("/api/browser", get(browser_state))
        .route("/api/browser/frame", get(browser_frame))
        .route("/api/browser/view", get(browser_view_status))
        .route("/api/browser/view/request", post(browser_view_request))
        .route("/api/browser/view/frame", get(browser_view_frame))
        .route("/api/browser/view/requests", get(browser_view_requests))
        .route("/api/browser/view/requests/{id}/{decision}", post(browser_view_decide))
        .route("/api/browser/view/revoke", post(browser_view_revoke))
        .route("/api/browser/control", post(browser_control))
        .route("/api/browser/input", post(browser_input).layer(DefaultBodyLimit::max(16 * 1024)))
        .route("/api/browser/dialog", post(browser_dialog).layer(DefaultBodyLimit::max(16 * 1024)))
        .route("/api/secret-requests", get(secret_requests))
        .route("/api/secret-requests/{id}", post(respond_secret_request))
        .route("/api/proposals", get(proposals))
        .route("/api/proposals/{id}", get(proposal))
        .route("/api/proposals/{id}/approve", post(approve_proposal))
        .route("/api/proposals/{id}/dismiss", post(dismiss_proposal))
        .route("/api/tasks", get(tasks).post(start_task))
        .route("/api/tasks/{id}", get(task))
        .route("/api/tasks/{id}/pause", post(pause_task))
        .route("/api/tasks/{id}/resume", post(resume_task))
        .route("/api/tasks/{id}/instructions", post(instruct_task))
        .route("/api/tasks/{id}/cancel", post(cancel_task))
        .route("/api/channels", get(channels).post(create_channel))
        .route("/api/channels/{id}", patch(patch_channel).delete(delete_channel))
        .route("/api/channels/{id}/test", post(test_channel))
        .route("/api/channels/{id}/pair", post(pair_channel))
        .route("/api/channels/{id}/status", get(channel_status))
        .route("/api/contexts", get(contexts).post(create_context))
        .route("/api/contexts/{id}", patch(patch_context).delete(delete_context))
        .route("/api/email-drafts", get(email_drafts).post(create_email_draft))
        .route("/api/email-drafts/{id}", get(email_draft).patch(patch_email_draft).delete(delete_email_draft))
        .route("/api/email-drafts/{id}/send", post(send_email_draft))
        .route("/api/email-drafts/{id}/reject", post(reject_email_draft))
        .route("/api/email-drafts/{id}/cancel", post(cancel_email_draft))
        .route("/api/connectors/mail/accounts", get(mail_accounts).put(put_mail_accounts))
        .route("/api/connectors/mail/test", post(test_mail_account))
        .route("/api/proactive/status", get(proactive_status))
        .route("/api/proactive/tick", post(proactive_tick))
        .route("/api/proactive/background-tick", post(proactive_background_tick))
        .route("/api/workflows", get(workflows))
        .route("/api/workflows/runs", get(workflow_runs))
        .route("/api/workflows/runs/{id}/resume", post(resume_workflow_run))
        .route("/api/workflows/runs/{id}/cancel", post(cancel_workflow_run))
        .route("/api/workflows/{id}", put(save_workflow).delete(delete_workflow))
        .route("/api/workflows/{id}/run", post(run_workflow))
        // Outside /api: authenticated by the workflow's own secret, not by the pairing token.
        .route("/hooks/{id}", post(webhook))
        // Device mesh and A2A.
        .route("/api/mesh", get(mesh_state))
        .route("/api/mesh/pair", post(mesh_pair))
        .route("/api/mesh/peers/{id}", delete(mesh_remove_peer))
        .route("/api/pairing/qr", get(pairing_qr))
        // Voice mode.
        .route("/api/voice", get(voice_status))
        .route("/api/voice/transcribe", post(voice_transcribe).layer(DefaultBodyLimit::max(VOICE_BODY_LIMIT)))
        .route("/api/voice/speak", post(voice_speak).layer(DefaultBodyLimit::max(SPEECH_BODY_LIMIT)))
        .route("/.well-known/agent-card.json", get(a2a::agent_card))
        .route("/a2a", post(a2a::handle))
        .route("/api/tools", get(tools))
        .route("/api/tools/{name}", put(set_tool))
        .route("/api/mcp/servers", get(mcp_servers).post(save_mcp))
        .route("/api/mcp/servers/{id}", delete(remove_mcp))
        .route("/api/mcp/servers/{id}/reconnect", post(reconnect_mcp))
        .route("/api/mcp/servers/{id}/approve", post(approve_mcp))
        .route("/api/mcp/servers/{id}/oauth/start", post(mcp_oauth_start))
        .route("/api/mcp/servers/{id}/oauth", delete(mcp_oauth_signout))
        // The browser comes back here from the authorization server: no token (see `security::is_guarded`).
        .route("/api/mcp/oauth/callback", get(mcp_oauth_callback))
        .route("/api/mcp/prompts", get(mcp_prompts))
        .route("/api/mcp/prompts/get", post(mcp_prompt_get))
        .route("/api/prompts", get(prompts).post(create_prompt))
        .route("/api/prompts/{id}", patch(patch_prompt).delete(delete_prompt))
        .route("/api/mcp/elicitations", get(mcp_elicitations))
        .route("/api/mcp/elicitations/{id}", post(respond_mcp_elicitation))
        .route("/api/config", get(config).put(set_config))
        .route("/api/audit", get(audit))
        .route("/api/traces/export", get(traces_export))
        .route("/api/evals", get(eval_suites))
        .route("/api/evals/{id}", get(eval_suite).put(save_eval_suite).delete(delete_eval_suite))
        .route("/api/evals/{id}/runs", post(start_eval))
        .route("/api/evals/{id}/reward", post(eval_reward))
        .route("/api/evals/{id}/optimize", post(start_optimization))
        .route("/api/prompt-optimizations", get(prompt_optimizations))
        .route("/api/prompt-optimizations/{id}", get(prompt_optimization))
        .route("/api/prompt-optimizations/{id}/apply", post(apply_optimization))
        .route("/api/eval-runs", get(eval_runs))
        .route("/api/eval-runs/compare", get(compare_eval_runs))
        .route("/api/eval-runs/{id}", get(eval_run))
        .route("/api/trainers", get(trainers))
        .route("/api/trainers/{id}/install-plan", get(trainer_install_plan))
        .route("/api/trainers/{id}/install", get(trainer_install_status).post(trainer_install_start))
        .route("/api/train/doctor", get(train_doctor))
        .route("/api/datasets", get(datasets).post(build_dataset))
        .route("/api/dataset-import", post(import_sft_dataset).layer(DefaultBodyLimit::max(6_000_000)))
        .route("/api/datasets/{id}", get(dataset).delete(delete_dataset))
        .route("/api/train/jobs", get(train_jobs).post(start_train_job))
        .route("/api/train/jobs/{id}", get(train_job))
        .route("/api/train/jobs/{id}/log", get(train_job_log))
        .route("/api/train/jobs/{id}/cancel", post(cancel_train_job))
        .route("/api/adapters", get(adapters))
        .route("/api/adapters/{id}", get(adapter).delete(delete_adapter))
        .route("/v1/models", get(gateway::models))
        .route("/v1/chat/completions", post(gateway::chat_completions))
        .route("/v1/responses", post(responses::create))
        .route("/v1/responses/{id}", get(responses::get).delete(responses::delete))
        .route("/v1/embeddings", post(gateway::embeddings))
        .route("/v1/messages", post(anthropic::messages))
        .route("/v1/messages/count_tokens", post(anthropic::count_tokens))
        .route("/v1/audio/transcriptions", post(audio_transcriptions).layer(DefaultBodyLimit::max(VOICE_BODY_LIMIT)))
        .route("/v1/audio/speech", post(audio_speech).layer(DefaultBodyLimit::max(SPEECH_BODY_LIMIT)))
        .route("/mcp", post(mcp_server::handle).get(mcp_server::get_stream).delete(|| async { StatusCode::OK }))
        .route("/agui/{agent}", post(agui::run_agent).layer(DefaultBodyLimit::max(RUN_BODY_LIMIT)));
    let mut app = api.method_not_allowed_fallback(method_not_allowed).with_state(st.clone());
    app = match ui_dir.filter(|d| d.join("index.html").exists()) {
        // The single-page UI answers every path that is not the server's own.
        Some(dir) => {
            let index = dir.join("index.html");
            let spa = ServeDir::new(dir).fallback(ServeFile::new(index));
            app.fallback(move |req: Request| {
                let spa = spa.clone();
                async move {
                    if is_backend_path(req.uri().path()) {
                        return unknown_route();
                    }
                    match tower::ServiceExt::oneshot(spa, req).await {
                        Ok(res) => res.into_response(),
                        Err(never) => match never {},
                    }
                }
            })
        }
        None => app.fallback(|| async { unknown_route() }),
    };
    // Outermost: CORS answers preflights (which carry no credentials) before `auth` sees them.
    app.layer(middleware::from_fn_with_state(st.clone(), request_locale_middleware))
        .layer(middleware::from_fn_with_state(st.clone(), auth))
        .layer(middleware::from_fn_with_state(st, security::cors))
        .layer(middleware::from_fn(hardening_headers))
}

/// The UI asks the user to confirm agent actions: no other site may frame it (clickjacking),
/// sniff its responses into another type, or learn its URLs (which may carry `?token=`) from a
/// Referer.
async fn hardening_headers(req: Request, next: middleware::Next) -> Response {
    use axum::http::{header, HeaderValue};
    let tls = security::is_tls(&req);
    let mut res = next.run(req).await;
    let h = res.headers_mut();
    // Only over TLS: a browser that has seen it will not talk to this address in the clear again (and,
    // as the header is ignored on a connection with a certificate error, a self-signed certificate that the
    // browser does not trust cannot lock anybody out).
    if tls {
        h.insert(header::STRICT_TRANSPORT_SECURITY, HeaderValue::from_static("max-age=31536000"));
    }
    h.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    h.entry(header::CONTENT_SECURITY_POLICY).or_insert(HeaderValue::from_static("frame-ancestors 'none'"));
    h.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    h.insert(header::REFERRER_POLICY, HeaderValue::from_static("no-referrer"));
    res
}

/// Paths that belong to the server (REST API, gateways, MCP, A2A, webhooks): one that no route
/// matches is an error for the caller, not a page of the UI.
fn is_backend_path(path: &str) -> bool {
    let under = |prefix: &str| path == prefix || path.strip_prefix(prefix).is_some_and(|rest| rest.starts_with('/'));
    ["/api", "/v1", "/hooks", "/.well-known", "/agui"].iter().any(|p| under(p)) || path.starts_with("/mcp") || path.starts_with("/a2a")
}

fn unknown_route() -> Response {
    ApiError::with_code(Error::NotFound("percorso non trovato".into()), "http.not_found").into_response()
}

async fn method_not_allowed() -> Response {
    rejection(StatusCode::METHOD_NOT_ALLOWED, "metodo non consentito per questo percorso", Some("http.method_not_allowed"), None)
}

// ------------------------------------------------------------------ handlers

async fn system(State(s): State<AppState>, req: Request) -> ApiResult<SystemInfo> {
    // The pairing code is only shown to the device itself.
    ok(s.engine.system(is_local(&req)))
}
async fn system_telemetry(State(s): State<AppState>) -> ApiResult<aiw_core::api::SystemTelemetry> {
    ok(s.engine.telemetry().await)
}
/// Docker/Podman of this computer, read-only. A paired phone reads it too: it only says whether the computer can host the
/// agents' containers.
async fn containers(State(s): State<AppState>) -> ApiResult<aiw_core::api::ContainerStatus> {
    ok(s.engine.containers_status().await)
}
/// The container that is one agent's computer. Owner only: it starts and stops programs on this computer and shows the address of
/// the browser's debugging port.
async fn agent_computer(State(s): State<AppState>, Path(agent): Path<String>) -> ApiResult<aiw_core::api::AgentComputer> {
    ok(s.engine.agent_computer(&agent).await?)
}
async fn agent_computer_up(State(s): State<AppState>, Path(agent): Path<String>) -> ApiResult<aiw_core::api::AgentComputer> {
    ok(s.engine.agent_computer_up(&agent).await?)
}
async fn agent_computer_down(State(s): State<AppState>, Path(agent): Path<String>) -> ApiResult<aiw_core::api::AgentComputer> {
    ok(s.engine.agent_computer_down(&agent).await?)
}
async fn folders(State(s): State<AppState>) -> ApiResult<aiw_core::folders::FoldersInfo> {
    ok(s.engine.folders())
}
async fn kill(State(s): State<AppState>) -> ApiResult<Value> {
    ok(s.engine.kill().await)
}
#[derive(Deserialize)]
struct PairBody {
    code: String,
    /// The pairing device's own id and name (its token is bound to the id and listed under the name).
    #[serde(default)]
    device_id: Option<String>,
    #[serde(default)]
    name: Option<String>,
}
/// Address of the TCP peer; `None` for the in-process dispatcher.
struct ClientIp(Option<String>);

impl<S: Send + Sync> axum::extract::FromRequestParts<S> for ClientIp {
    type Rejection = Infallible;
    async fn from_request_parts(parts: &mut axum::http::request::Parts, _: &S) -> Result<Self, Self::Rejection> {
        Ok(ClientIp(parts.extensions.get::<ConnectInfo<SocketAddr>>().map(|c| c.0.ip().to_canonical().to_string())))
    }
}

/// Does the request come from this device (loopback, or the in-process shell)? For the routes that
/// make the engine read this computer's files.
struct IsLocal(bool);

impl<S: Send + Sync> axum::extract::FromRequestParts<S> for IsLocal {
    type Rejection = Infallible;
    async fn from_request_parts(parts: &mut axum::http::request::Parts, _: &S) -> Result<Self, Self::Rejection> {
        let on_machine = match parts.extensions.get::<ConnectInfo<SocketAddr>>() {
            Some(ConnectInfo(addr)) => addr.ip().to_canonical().is_loopback(),
            None => true,
        };
        // A token that is not `full` (a paired device's) is not local even over loopback.
        Ok(IsLocal(on_machine && parts.extensions.get::<AuthContext>().is_none_or(|c| c.full)))
    }
}

/// Does the caller have full access to this computer (the owner)? The management tools of the
/// Assistant ask this about the person who talks to it: a token that is not `full` (a paired
/// device's) is not the owner. A request the middleware did not stamp counts as not.
pub(crate) struct IsOwner(pub(crate) bool);

impl<S: Send + Sync> axum::extract::FromRequestParts<S> for IsOwner {
    type Rejection = Infallible;
    async fn from_request_parts(parts: &mut axum::http::request::Parts, _: &S) -> Result<Self, Self::Rejection> {
        Ok(IsOwner(parts.extensions.get::<AuthContext>().is_some_and(|c| c.full)))
    }
}

/// Pause after a wrong code, on top of the rate limit: every guess costs the guesser time.
const PAIR_FAIL_DELAY: Duration = Duration::from_millis(if cfg!(test) { 0 } else { 400 });

fn human_wait(secs: u64) -> String {
    match secs {
        0..=119 => format!("{secs} secondi"),
        120..=7199 => format!("{} minuti", secs.div_ceil(60)),
        _ => format!("{} ore", secs.div_ceil(3600)),
    }
}

async fn pair(State(s): State<AppState>, ClientIp(client): ClientIp, Json(b): Json<PairBody>) -> Response {
    match s.engine.pair_attempt_as(&b.code, client.as_deref(), b.device_id.as_deref(), b.name.as_deref()) {
        (PairOutcome::Paired(token), device_id) => {
            Json(json!({"token": token, "device_id": device_id, "tls_fingerprint": s.engine.tls_fingerprint()})).into_response()
        }
        (PairOutcome::Invalid, _) => {
            tokio::time::sleep(PAIR_FAIL_DELAY).await;
            ApiError::with_code(Error::Denied("codice di pairing non valido".into()), "pair.invalid_code").into_response()
        }
        (PairOutcome::Locked { retry_after }, _) => {
            let secs = retry_after.as_secs() + u64::from(retry_after.subsec_nanos() > 0);
            let body = json!({
                "error": format!("troppi tentativi di pairing falliti: riprova tra {}", human_wait(secs)),
                "error_code": "pair.rate_limited",
                "error_params": { "retry_after_s": secs },
                "retry_after_s": secs,
            });
            let mut res = (StatusCode::TOO_MANY_REQUESTS, Json(body)).into_response();
            res.headers_mut().insert(axum::http::header::RETRY_AFTER, secs.into());
            res
        }
    }
}
async fn update_status(State(s): State<AppState>) -> ApiResult<aiw_engine::update::UpdateStatus> {
    ok(s.engine.update_status())
}
async fn update_check(State(s): State<AppState>) -> ApiResult<aiw_engine::update::UpdateStatus> {
    ok(s.engine.update_check().await?)
}
async fn update_download(State(s): State<AppState>) -> ApiResult<aiw_engine::update::UpdateStatus> {
    ok(s.engine.update_download().await?)
}
async fn update_install(State(s): State<AppState>) -> ApiResult<aiw_engine::update::UpdateStatus> {
    ok(s.engine.update_install()?)
}
async fn runtimes(State(s): State<AppState>, RequestLocale(locale): RequestLocale) -> ApiResult<Vec<RuntimeInfo>> {
    ok(s.engine.runtimes_for(locale))
}
async fn runtimes_refresh(State(s): State<AppState>, RequestLocale(locale): RequestLocale) -> ApiResult<Vec<RuntimeInfo>> {
    ok(s.engine.refresh_runtimes_for(locale).await)
}
#[derive(Deserialize, Default)]
struct ModelOpt {
    model: Option<String>,
}
async fn runtime_action(
    State(s): State<AppState>,
    RequestLocale(locale): RequestLocale,
    Path((id, action)): Path<(String, String)>,
    body: Option<Json<ModelOpt>>,
) -> ApiResult<RuntimeInfo> {
    let model = body.and_then(|b| b.0.model).filter(|m| !m.is_empty());
    ok(s.engine.runtime_action_for(&id, &action, model, locale).await?)
}
async fn runtime_settings(
    State(s): State<AppState>,
    RequestLocale(locale): RequestLocale,
    Path(id): Path<String>,
    Json(v): Json<Map<String, Value>>,
) -> ApiResult<RuntimeInfo> {
    ok(s.engine.update_runtime_settings_for(&id, v, locale)?)
}
async fn runtime_install_plan(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult<aiw_runtimes::install::InstallPlan> {
    ok(s.engine.runtime_install_plan(&id).await?)
}
#[derive(Deserialize)]
struct RuntimeInstallOptions {
    #[serde(default)]
    start: bool,
}

async fn runtime_install_start(
    State(s): State<AppState>,
    Path(id): Path<String>,
    Query(options): Query<RuntimeInstallOptions>,
) -> ApiResult<aiw_runtimes::install::InstallJob> {
    ok(s.engine.runtime_install_start(&id, options.start).await?)
}
async fn runtime_install_status(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult<Option<aiw_runtimes::install::InstallJob>> {
    ok(s.engine.runtime_install_status(&id))
}
async fn runtime_logs(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult<Vec<String>> {
    ok(s.engine.runtime_logs(&id).await)
}
#[derive(Deserialize)]
struct PreviewModel {
    id: String,
    prompt: String,
}

async fn preview_system_model(State(s): State<AppState>, Json(input): Json<PreviewModel>) -> ApiResult<String> {
    ok(s.engine.preview_system_model(&input.id, &input.prompt).await?)
}

async fn models(State(s): State<AppState>) -> ApiResult<Vec<LocalModel>> {
    let e = s.engine.clone();
    let out = tokio::task::spawn_blocking(move || e.models()).await.map_err(Error::other)?;
    ok(out)
}
async fn catalog(State(s): State<AppState>) -> ApiResult<Vec<CatalogModel>> {
    let e = s.engine.clone();
    let out = tokio::task::spawn_blocking(move || e.catalog()).await.map_err(Error::other)?;
    ok(out)
}
/// The model adviser: per task (chat, agent, reasoning, vision, embeddings) the best installed
/// model for this device and the best one to download.
async fn recommend(State(s): State<AppState>) -> ApiResult<Recommendations> {
    let e = s.engine.clone();
    let out = tokio::task::spawn_blocking(move || e.recommend()).await.map_err(Error::other)?;
    ok(out)
}

#[derive(Deserialize)]
struct RouteQuery {
    model: String,
    context: Option<u32>,
    /// Also consider paired devices and remote servers.
    #[serde(default)]
    remote: bool,
}

/// `GET /api/route?model=…&context=…&remote=…`: the runtimes that can run the model here, best
/// first, with the reason for each rank and for each exclusion (the runtime router).
async fn route_for_model(State(s): State<AppState>, Query(q): Query<RouteQuery>) -> ApiResult<aiw_core::api::RouteDecision> {
    if q.model.trim().is_empty() {
        return Err(ApiError::new(Error::Invalid("manca il modello".into())));
    }
    ok(s.engine.route(q.model.trim(), q.context, q.remote))
}
async fn model_providers(State(s): State<AppState>) -> ApiResult<Vec<ModelProviderInfo>> {
    ok(s.engine.model_providers())
}
/// `token`: absent leaves it alone, `null` clears it; `endpoint`: absent leaves it alone, `""` restores the default.
#[derive(Deserialize)]
struct ProviderAuthBody {
    #[serde(default, deserialize_with = "present")]
    token: Option<Option<String>>,
    endpoint: Option<String>,
}
fn present<'de, T: Deserialize<'de>, D: serde::Deserializer<'de>>(d: D) -> Result<Option<Option<T>>, D::Error> {
    Option::<T>::deserialize(d).map(Some)
}
async fn provider_auth(State(s): State<AppState>, Path(id): Path<String>, Json(b): Json<ProviderAuthBody>) -> ApiResult<ModelProviderInfo> {
    ok(s.engine.set_provider_auth(&id, b.token, b.endpoint).await?)
}
#[derive(Deserialize)]
struct SearchParams {
    provider: Option<String>,
    #[serde(default)]
    q: String,
    format: Option<String>,
    /// downloads | likes | updated
    sort: Option<String>,
    /// At most 50.
    limit: Option<usize>,
    cursor: Option<String>,
}
async fn search_models(State(s): State<AppState>, Query(p): Query<SearchParams>) -> ApiResult<SearchPage> {
    let provider =
        p.provider.filter(|x| !x.is_empty()).ok_or_else(|| ApiError::new(Error::Invalid("serve il parametro `provider`".into())))?;
    let q = aiw_models::hub::SearchQuery { q: p.q, format: p.format, sort: p.sort, limit: p.limit.unwrap_or(0), cursor: p.cursor };
    ok(s.engine.search_models(&provider, q).await?)
}
#[derive(Deserialize)]
struct RemoteParams {
    provider: Option<String>,
    model: Option<String>,
    revision: Option<String>,
}
async fn remote_model(
    State(s): State<AppState>,
    axum::Extension(ctx): axum::Extension<AuthContext>,
    Query(p): Query<RemoteParams>,
) -> ApiResult<RemoteModelDetail> {
    let (Some(provider), Some(model)) = (p.provider.filter(|x| !x.is_empty()), p.model.filter(|x| !x.is_empty())) else {
        return Err(ApiError::new(Error::Invalid("servono i parametri `provider` e `model`".into())));
    };
    if provider == "url" && !ctx.full {
        return Err(ApiError::with_code(
            Error::Denied(
                "questo token non ha il permesso per ispezionare URL diretti: serve l'accesso completo di questo computer".into(),
            ),
            "auth.direct_url_denied",
        ));
    }
    ok(s.engine.remote_model(&provider, &model, p.revision.as_deref()).await?)
}
async fn pull(State(s): State<AppState>, Json(v): Json<Value>) -> ApiResult<DownloadProgress> {
    let req: PullRequest = serde_json::from_value(v).map_err(|_| {
        ApiError::new(Error::Invalid(
            "richiesta di download non valida: usa {provider, model, variant}, {id}, {repo, file} oppure {url}".into(),
        ))
    })?;
    ok(s.engine.pull_model(req).await?)
}
async fn downloads(State(s): State<AppState>) -> ApiResult<Vec<DownloadProgress>> {
    let e = s.engine.clone();
    let out = tokio::task::spawn_blocking(move || e.downloads()).await.map_err(Error::other)?;
    ok(out)
}
async fn cancel_download(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult<DownloadProgress> {
    ok(s.engine.cancel_download(&id)?)
}
async fn clear_download(State(s): State<AppState>, Path(id): Path<String>) -> Result<StatusCode, ApiError> {
    s.engine.clear_download(&id)?;
    Ok(StatusCode::NO_CONTENT)
}
async fn put_model_route(
    State(s): State<AppState>,
    Path(path): Path<String>,
    Json(cfg): Json<ModelLoadConfig>,
) -> ApiResult<ModelLoadConfig> {
    let Some(id) = path.strip_suffix("/load-config") else {
        return Err(Error::NotFound(format!("route /api/models/{path} non trovata")).into());
    };
    ok(s.engine.set_model_load_config(id, cfg)?)
}
async fn delete_model_route(State(s): State<AppState>, Path(path): Path<String>) -> Result<StatusCode, ApiError> {
    if let Some(id) = path.strip_suffix("/load-config") {
        s.engine.delete_model_load_config(id)?;
        return Ok(StatusCode::NO_CONTENT);
    }
    let e = s.engine.clone();
    tokio::task::spawn_blocking(move || e.delete_model(&path)).await.map_err(Error::other)??;
    Ok(StatusCode::NO_CONTENT)
}
async fn profiles(State(s): State<AppState>) -> ApiResult<Vec<InferenceProfile>> {
    ok(s.engine.profiles()?)
}
async fn save_profile(
    State(s): State<AppState>,
    Path(id): Path<String>,
    Json(mut p): Json<InferenceProfile>,
) -> ApiResult<InferenceProfile> {
    p.id = id;
    ok(s.engine.save_profile(p)?)
}
async fn delete_profile(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult<Value> {
    s.engine.delete_profile(&id)?;
    ok(json!({}))
}
async fn agents(State(s): State<AppState>) -> ApiResult<Vec<AgentProfile>> {
    ok(s.engine.agents()?)
}
async fn delete_agent(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult<Value> {
    s.engine.delete_agent(&id)?;
    ok(json!({}))
}
async fn save_agent(State(s): State<AppState>, Path(id): Path<String>, Json(mut a): Json<AgentProfile>) -> ApiResult<AgentProfile> {
    a.id = id;
    ok(s.engine.save_agent(a)?)
}
async fn agent_credentials(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult<Vec<AgentCredentialInfo>> {
    ok(s.engine.agent_credentials(&id)?)
}
async fn set_agent_credential(
    State(s): State<AppState>,
    Path((id, name)): Path<(String, String)>,
    Json(input): Json<AgentCredentialInput>,
) -> ApiResult<AgentCredentialInfo> {
    ok(s.engine.set_agent_credential(&id, &name, input)?)
}
async fn delete_agent_credential(State(s): State<AppState>, Path((id, name)): Path<(String, String)>) -> ApiResult<Value> {
    s.engine.remove_agent_credential(&id, &name)?;
    ok(json!({}))
}
async fn remote_agents(State(s): State<AppState>) -> ApiResult<Vec<RemoteAgent>> {
    ok(s.engine.remote_agents())
}
async fn save_remote_agent(State(s): State<AppState>, Path(id): Path<String>, Json(mut r): Json<RemoteAgent>) -> ApiResult<RemoteAgent> {
    r.id = id;
    ok(s.engine.save_remote_agent(r)?)
}
async fn delete_remote_agent(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult<Value> {
    s.engine.delete_remote_agent(&id)?;
    ok(json!({}))
}
async fn teams(State(s): State<AppState>) -> ApiResult<Vec<TeamDef>> {
    ok(s.engine.teams()?)
}
async fn get_team(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult<TeamDef> {
    ok(s.engine.team(&id)?)
}
async fn save_team(State(s): State<AppState>, Path(id): Path<String>, Json(mut t): Json<TeamDef>) -> ApiResult<TeamDef> {
    t.id = id;
    ok(s.engine.save_team(t)?)
}
async fn delete_team(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult<Value> {
    s.engine.delete_team(&id)?;
    ok(json!({}))
}
async fn get_policy(State(s): State<AppState>) -> ApiResult<Value> {
    ok(json!({"rules": s.engine.policy_rules()}))
}
async fn put_policy(State(s): State<AppState>, Json(v): Json<aiw_engine::PolicyDoc>) -> ApiResult<Value> {
    s.engine.set_policy_rules(v.rules)?;
    get_policy(State(s)).await
}
async fn analyze_policy_command(State(s): State<AppState>, Json(b): Json<PolicyAnalyzeRequest>) -> ApiResult<CommandAnalysis> {
    ok(s.engine.analyze_command(&b.command))
}
async fn get_hooks(State(s): State<AppState>) -> ApiResult<Value> {
    ok(json!({"hooks": s.engine.hooks()}))
}
async fn put_hooks(State(s): State<AppState>, Json(v): Json<aiw_engine::HooksDoc>) -> ApiResult<Value> {
    s.engine.set_hooks(v.hooks)?;
    get_hooks(State(s)).await
}
#[derive(Deserialize, Default)]
struct SessionsQuery {
    q: Option<String>,
    include_archived: Option<bool>,
}
async fn sessions(State(s): State<AppState>, Query(q): Query<SessionsQuery>) -> ApiResult<Vec<Session>> {
    ok(s.engine.sessions_filtered(q.q.as_deref(), q.include_archived.unwrap_or(false))?)
}
#[derive(Deserialize, Default)]
struct SessionSearchQuery {
    q: Option<String>,
    limit: Option<usize>,
    include_archived: Option<bool>,
}
async fn search_sessions(State(s): State<AppState>, Query(q): Query<SessionSearchQuery>) -> ApiResult<Vec<SessionSearchHit>> {
    let query = q.q.as_deref().unwrap_or("");
    ok(s.engine.search_messages(query, q.limit, q.include_archived.unwrap_or(false))?)
}
#[derive(Deserialize)]
struct NewSession {
    agent_id: String,
    title: Option<String>,
    /// none | worktree
    isolation: Option<String>,
    #[serde(default)]
    temporary: bool,
}
async fn create_session(State(s): State<AppState>, Json(b): Json<NewSession>) -> ApiResult<Session> {
    let e = s.engine.clone();
    let out =
        tokio::task::spawn_blocking(move || e.create_session_with_temporary(&b.agent_id, b.title, b.isolation.as_deref(), b.temporary))
            .await
            .map_err(Error::other)??;
    ok(out)
}
async fn save_session(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult<Session> {
    let e = s.engine.clone();
    let out = tokio::task::spawn_blocking(move || e.save_temporary_session(&id)).await.map_err(Error::other)??;
    ok(out)
}
async fn get_session(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult<Session> {
    ok(s.engine.session(&id)?)
}
fn deserialize_double_option<'de, T, D>(deserializer: D) -> Result<Option<Option<T>>, D::Error>
where
    T: serde::Deserialize<'de>,
    D: serde::Deserializer<'de>,
{
    serde::Deserialize::deserialize(deserializer).map(Some)
}

#[derive(Deserialize)]
struct SessionPatch {
    title: Option<String>,
    /// Model of this conversation: a profile id, or an empty string to go back to the agent's own.
    profile: Option<String>,
    /// Approval mode of this conversation: `plan` | `ask` | `auto-edit` | `auto` | `yolo`, or an empty string to go back to the agent's own.
    mode: Option<String>,
    /// Hybrid routing override: `local_only` | `hybrid_ask` | `hybrid_auto`, or an empty string to inherit the effective mode.
    routing_mode: Option<String>,
    /// Sampling and context overrides for this conversation; `null` or `{}` clears all overrides.
    #[serde(default, deserialize_with = "deserialize_double_option")]
    inference_overrides: Option<Option<aiw_core::api::InferenceOverrides>>,
    /// System prompt override for this conversation; `null` or an empty string clears the override.
    #[serde(default, deserialize_with = "deserialize_double_option")]
    system_prompt: Option<Option<String>>,
    pinned: Option<bool>,
    archived: Option<bool>,
    topic: Option<String>,
    dismiss_topic_suggestion: Option<bool>,
}
async fn patch_session(
    State(s): State<AppState>,
    Path(id): Path<String>,
    IsOwner(owner): IsOwner,
    Json(b): Json<SessionPatch>,
) -> ApiResult<Session> {
    let trim_opt = |v: Option<String>| v.map(|s| (!s.trim().is_empty()).then(|| s.trim().to_string()));
    let patch = aiw_engine::SessionPatch {
        title: b.title,
        profile: trim_opt(b.profile),
        mode: trim_opt(b.mode),
        routing_mode: trim_opt(b.routing_mode),
        inference_overrides: b.inference_overrides,
        system_prompt: b.system_prompt,
        pinned: b.pinned,
        archived: b.archived,
        topic: trim_opt(b.topic),
        dismiss_topic_suggestion: b.dismiss_topic_suggestion,
    };
    ok(s.engine.patch_session(&id, patch, owner)?)
}
#[derive(Deserialize, Default)]
struct BranchSession {
    fork_message_id: Option<String>,
    title: Option<String>,
    mode: Option<aiw_engine::BranchMode>,
    topic: Option<String>,
}
async fn branch_session(
    State(s): State<AppState>,
    Path(id): Path<String>,
    IsOwner(owner): IsOwner,
    Json(b): Json<BranchSession>,
) -> ApiResult<Session> {
    // `suffix_extract` deletes messages from the parent (and stops its run): like rewind, it is for the owner only.
    if matches!(b.mode, Some(aiw_engine::BranchMode::SuffixExtract)) && !owner {
        return Err(ApiError::new(Error::Denied(
            "separare un thread cancella messaggi dalla chat originale: serve l'accesso completo di questo computer".into(),
        )));
    }
    let e = s.engine.clone();
    let out = tokio::task::spawn_blocking(move || {
        e.fork_session(
            &id,
            aiw_engine::BranchOptions {
                fork_message_id: b.fork_message_id.as_deref(),
                title: b.title,
                mode: b.mode.unwrap_or_default(),
                topic: b.topic,
            },
        )
    })
    .await
    .map_err(Error::other)??;
    ok(out)
}
async fn route_message(
    State(s): State<AppState>,
    IsOwner(owner): IsOwner,
    Json(b): Json<aiw_core::api::RouteMessageRequest>,
) -> ApiResult<aiw_core::api::RouteMessageResult> {
    let origin = aiw_engine::RunOrigin { owner, questions: true, secrets: owner };
    ok(s.engine.route_message(b, Some(origin)).await?)
}
async fn split_session(
    State(s): State<AppState>,
    Path(id): Path<String>,
    IsOwner(owner): IsOwner,
    body: Option<Json<aiw_core::api::SplitSessionRequest>>,
) -> ApiResult<aiw_core::api::SplitSessionResult> {
    let origin = aiw_engine::RunOrigin { owner, questions: true, secrets: owner };
    ok(s.engine.split_session(&id, body.map(|b| b.0).unwrap_or_default(), Some(origin)).await?)
}
async fn worktree_status(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult<aiw_core::api::WorktreeStatus> {
    let e = s.engine.clone();
    let out = tokio::task::spawn_blocking(move || e.worktree_status(&id)).await.map_err(Error::other)??;
    ok(out)
}
async fn worktree_apply(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult<aiw_core::api::WorktreeStatus> {
    let e = s.engine.clone();
    let out = tokio::task::spawn_blocking(move || e.worktree_apply(&id)).await.map_err(Error::other)??;
    ok(out)
}
async fn worktree_discard(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult<Value> {
    let e = s.engine.clone();
    tokio::task::spawn_blocking(move || e.worktree_discard(&id)).await.map_err(Error::other)??;
    ok(json!({}))
}
async fn session_checkpoints(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult<Vec<aiw_core::api::CheckpointInfo>> {
    let e = s.engine.clone();
    let out = tokio::task::spawn_blocking(move || e.session_checkpoints(&id)).await.map_err(Error::other)??;
    ok(out)
}
async fn run_checkpoint(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult<aiw_core::api::CheckpointInfo> {
    let e = s.engine.clone();
    let out = tokio::task::spawn_blocking(move || e.checkpoint_info(&id)).await.map_err(Error::other)??;
    ok(out)
}
async fn run_rewind(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult<aiw_core::api::RewindResult> {
    let e = s.engine.clone();
    let out = tokio::task::spawn_blocking(move || e.rewind(&id)).await.map_err(Error::other)??;
    ok(out)
}
async fn delete_session(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult<Value> {
    let e = s.engine.clone();
    tokio::task::spawn_blocking(move || e.delete_session(&id)).await.map_err(Error::other)??;
    ok(json!({}))
}
async fn messages(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult<Vec<ChatMessage>> {
    ok(s.engine.messages(&id)?)
}
/// Request body cap for `POST /api/sessions/import`: raw JSON string + envelope overhead.
const CHAT_IMPORT_BODY_LIMIT: usize = aiw_engine::chat_io::CHAT_IMPORT_MAX_BYTES + (7 << 20);
#[derive(Deserialize, Default)]
struct ExportSessionQuery {
    format: Option<String>,
}
#[derive(Deserialize, Default)]
struct ExportAllSessionsQuery {
    include_archived: Option<bool>,
}
async fn export_session(
    State(s): State<AppState>,
    Path(id): Path<String>,
    Query(q): Query<ExportSessionQuery>,
) -> ApiResult<aiw_core::api::ChatExportFile> {
    let e = s.engine.clone();
    let out = tokio::task::spawn_blocking(move || e.export_session(&id, q.format.as_deref())).await.map_err(Error::other)??;
    ok(out)
}
async fn export_all_sessions(
    State(s): State<AppState>,
    Query(q): Query<ExportAllSessionsQuery>,
) -> ApiResult<aiw_core::api::ChatExportFile> {
    let e = s.engine.clone();
    let include_archived = q.include_archived.unwrap_or(false);
    let out = tokio::task::spawn_blocking(move || e.export_all_sessions(include_archived)).await.map_err(Error::other)??;
    ok(out)
}
async fn import_sessions(
    State(s): State<AppState>,
    Json(req): Json<aiw_core::api::ChatImportRequest>,
) -> ApiResult<aiw_core::api::ChatImportReport> {
    let e = s.engine.clone();
    let out = tokio::task::spawn_blocking(move || e.import_sessions(&req)).await.map_err(Error::other)??;
    ok(out)
}
#[derive(Deserialize)]
struct EditMessageBody {
    #[serde(default)]
    content: String,
    #[serde(default)]
    thinking: Option<aiw_core::api::ThinkingMode>,
    #[serde(default)]
    web_search: Option<aiw_core::api::WebSearchMode>,
    #[serde(default)]
    knowledge_collections: Vec<String>,
}
async fn edit_message(
    State(s): State<AppState>,
    Path((id, mid)): Path<(String, String)>,
    IsOwner(owner): IsOwner,
    Json(b): Json<EditMessageBody>,
) -> ApiResult<Value> {
    let origin = aiw_engine::RunOrigin { owner, questions: true, secrets: owner };
    ok(
        json!({"run_id": s.engine.edit_message(&id, &mid, b.content, b.thinking, b.web_search, b.knowledge_collections, Some(origin)).await?}),
    )
}
#[derive(Deserialize, Default)]
struct ThinkingBody {
    #[serde(default)]
    thinking: Option<aiw_core::api::ThinkingMode>,
    #[serde(default)]
    web_search: Option<aiw_core::api::WebSearchMode>,
    #[serde(default)]
    knowledge_collections: Vec<String>,
}
async fn regenerate_message(
    State(s): State<AppState>,
    Path((id, mid)): Path<(String, String)>,
    IsOwner(owner): IsOwner,
    body: Option<Json<ThinkingBody>>,
) -> ApiResult<Value> {
    let origin = aiw_engine::RunOrigin { owner, questions: true, secrets: owner };
    let b = body.map(|b| b.0).unwrap_or_default();
    ok(json!({"run_id": s.engine.regenerate_message(&id, &mid, b.thinking, b.web_search, b.knowledge_collections, Some(origin)).await?}))
}
async fn retry_run(
    State(s): State<AppState>,
    Path(id): Path<String>,
    IsOwner(owner): IsOwner,
    body: Option<Json<ThinkingBody>>,
) -> ApiResult<Value> {
    let origin = aiw_engine::RunOrigin { owner, questions: true, secrets: owner };
    let b = body.map(|b| b.0).unwrap_or_default();
    ok(json!({"run_id": s.engine.retry_run(&id, b.thinking, b.web_search, b.knowledge_collections, Some(origin)).await?}))
}
async fn message_versions(
    State(s): State<AppState>,
    Path((id, mid)): Path<(String, String)>,
) -> ApiResult<aiw_core::api::TurnVersionsResponse> {
    ok(s.engine.message_versions(&id, &mid)?)
}
async fn session_versions(
    State(s): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<std::collections::HashMap<String, aiw_core::api::TurnVersionsResponse>> {
    ok(s.engine.session_versions(&id)?)
}
async fn activate_message_version(
    State(s): State<AppState>,
    Path((id, mid, vid)): Path<(String, String, String)>,
) -> ApiResult<aiw_core::api::TurnVersionsResponse> {
    ok(s.engine.activate_message_version(&id, &mid, &vid)?)
}
#[derive(Deserialize)]
struct FeedbackBody {
    rating: i32,
    note: Option<String>,
}
async fn set_feedback(
    State(s): State<AppState>,
    Path((id, mid)): Path<(String, String)>,
    Json(b): Json<FeedbackBody>,
) -> ApiResult<Feedback> {
    ok(s.engine.set_feedback(&id, &mid, b.rating, b.note)?)
}
async fn delete_feedback(State(s): State<AppState>, Path((id, mid)): Path<(String, String)>) -> ApiResult<Value> {
    s.engine.delete_feedback(&id, &mid)?;
    ok(json!({}))
}
async fn session_feedback(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult<Vec<Feedback>> {
    ok(s.engine.session_feedback(&id)?)
}
#[derive(Deserialize)]
struct LessonsQuery {
    status: Option<String>,
}
async fn lessons(State(s): State<AppState>, Query(q): Query<LessonsQuery>) -> ApiResult<Vec<Lesson>> {
    ok(s.engine.lessons(q.status.as_deref())?)
}
#[derive(Deserialize, Default)]
struct ApproveLesson {
    title: Option<String>,
    content: Option<String>,
}
/// Approving writes the lesson (`AGENTS.md` or a new skill); the title and the content can be edited first.
async fn approve_lesson(State(s): State<AppState>, Path(id): Path<String>, body: Option<Json<ApproveLesson>>) -> ApiResult<Lesson> {
    let b = body.map(|b| b.0).unwrap_or_default();
    ok(s.engine.approve_lesson(&id, b.title, b.content)?)
}
async fn reject_lesson(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult<Lesson> {
    ok(s.engine.reject_lesson(&id)?)
}
#[derive(Deserialize)]
struct ProposalsQuery {
    /// open | approved | dismissed | expired | done; absent = all.
    status: Option<String>,
    /// proposal | briefing; absent = both.
    kind: Option<String>,
}
async fn proposals(State(s): State<AppState>, Query(q): Query<ProposalsQuery>) -> ApiResult<Vec<Proposal>> {
    ok(s.engine.proposals(q.status.as_deref(), q.kind.as_deref())?)
}
async fn proposal(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult<Proposal> {
    ok(s.engine.proposal(&id)?)
}
/// The body is optional: `{"instruction": "..."}` runs the edited instruction instead of the proposed one.
async fn approve_proposal(State(s): State<AppState>, Path(id): Path<String>, body: Option<Json<ProposalApprove>>) -> ApiResult<Proposal> {
    ok(s.engine.proposal_approve(&id, body.and_then(|b| b.0.instruction).as_deref()).await?)
}
async fn dismiss_proposal(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult<Proposal> {
    ok(s.engine.proposal_dismiss(&id)?)
}
// ---- background tasks: what the assistant does while the person is elsewhere
#[derive(Deserialize)]
struct TasksQuery {
    /// queued | running | paused | succeeded | failed | cancelled; absent = all.
    status: Option<String>,
}
async fn tasks(State(s): State<AppState>, Query(q): Query<TasksQuery>) -> ApiResult<Vec<BackgroundTask>> {
    ok(s.engine.tasks(q.status.as_deref())?)
}
async fn task(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult<BackgroundTask> {
    ok(s.engine.task(&id)?)
}
async fn start_task(State(s): State<AppState>, Json(body): Json<TaskStart>) -> ApiResult<BackgroundTask> {
    ok(s.engine.task_start(body).await?)
}
/// Asks a running task to stop at its next step (a task waiting for a confirmation stops at once).
async fn pause_task(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult<BackgroundTask> {
    ok(s.engine.task_pause(&id)?)
}
/// The body is optional: `{"force": true}` goes on in quiet hours, on battery or with the day's time used up;
/// `{"extend": {"max_seconds": 600}}` adds room to a task that used up its limits.
async fn resume_task(State(s): State<AppState>, Path(id): Path<String>, body: Option<Json<TaskResume>>) -> ApiResult<BackgroundTask> {
    ok(s.engine.task_resume(&id, body.map(|b| b.0).unwrap_or_default()).await?)
}
async fn instruct_task(
    State(s): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<TaskInstructionNew>,
) -> ApiResult<BackgroundTask> {
    ok(s.engine.task_instruct(&id, &body.text, body.source.as_deref())?)
}
async fn cancel_task(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult<BackgroundTask> {
    ok(s.engine.task_cancel(&id)?)
}
// ---- channels (Telegram, Slack, email) and the IMAP accounts of the mail connector
async fn channels(State(s): State<AppState>) -> ApiResult<Vec<ChannelInfo>> {
    let e = s.engine.clone();
    let out = tokio::task::spawn_blocking(move || e.channels()).await.map_err(Error::other)??;
    ok(out)
}
async fn create_channel(State(s): State<AppState>, Json(body): Json<ChannelCreate>) -> ApiResult<ChannelInfo> {
    ok(s.engine.channel_create(body)?)
}
async fn patch_channel(State(s): State<AppState>, Path(id): Path<String>, Json(body): Json<ChannelPatch>) -> ApiResult<ChannelInfo> {
    ok(s.engine.channel_patch(&id, body)?)
}
async fn delete_channel(State(s): State<AppState>, Path(id): Path<String>) -> Result<StatusCode, ApiError> {
    s.engine.channel_delete(&id)?;
    Ok(StatusCode::NO_CONTENT)
}
async fn test_channel(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult<ChannelTestResult> {
    ok(s.engine.channel_test(&id).await?)
}
async fn pair_channel(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult<ChannelPairing> {
    ok(s.engine.channel_pair_start(&id)?)
}
async fn channel_status(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult<ChannelStatus> {
    ok(s.engine.channel_status(&id)?)
}
// ---- shared contexts: one conversation across several channels (only the owner links accounts)
async fn contexts(State(s): State<AppState>) -> ApiResult<Vec<ContextInfo>> {
    ok(s.engine.contexts()?)
}
async fn create_context(State(s): State<AppState>, Json(body): Json<ContextCreate>) -> ApiResult<ContextInfo> {
    ok(s.engine.context_create(body)?)
}
async fn patch_context(State(s): State<AppState>, Path(id): Path<String>, Json(body): Json<ContextPatch>) -> ApiResult<ContextInfo> {
    ok(s.engine.context_patch(&id, body)?)
}
async fn delete_context(State(s): State<AppState>, Path(id): Path<String>) -> Result<StatusCode, ApiError> {
    s.engine.context_delete(&id)?;
    Ok(StatusCode::NO_CONTENT)
}
// ---- saved prompt library (persisted in SQLite documents with kind = "prompt")
async fn prompts(State(s): State<AppState>) -> ApiResult<Vec<SavedPrompt>> {
    ok(s.engine.prompts()?)
}
async fn create_prompt(State(s): State<AppState>, Json(body): Json<SavedPromptCreate>) -> ApiResult<SavedPrompt> {
    ok(s.engine.prompt_create(body)?)
}
async fn patch_prompt(State(s): State<AppState>, Path(id): Path<String>, Json(body): Json<SavedPromptPatch>) -> ApiResult<SavedPrompt> {
    ok(s.engine.prompt_patch(&id, body)?)
}
async fn delete_prompt(State(s): State<AppState>, Path(id): Path<String>) -> Result<StatusCode, ApiError> {
    s.engine.prompt_delete(&id)?;
    Ok(StatusCode::NO_CONTENT)
}
// ---- email drafts: reviewed by the owner, sent only with the hash of the content they saw
#[derive(Deserialize)]
struct DraftsQuery {
    /// draft | sending | sent | failed | uncertain | rejected | cancelled; absent = all.
    status: Option<String>,
}
async fn email_drafts(State(s): State<AppState>, Query(q): Query<DraftsQuery>) -> ApiResult<Vec<EmailDraft>> {
    ok(s.engine.email_drafts(q.status.as_deref())?)
}
async fn email_draft(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult<EmailDraft> {
    ok(s.engine.email_draft(&id)?)
}
async fn create_email_draft(State(s): State<AppState>, Json(body): Json<EmailDraftCreate>) -> ApiResult<EmailDraft> {
    ok(s.engine.email_draft_create(body)?)
}
async fn patch_email_draft(State(s): State<AppState>, Path(id): Path<String>, Json(body): Json<EmailDraftPatch>) -> ApiResult<EmailDraft> {
    ok(s.engine.email_draft_patch(&id, body)?)
}
async fn delete_email_draft(State(s): State<AppState>, Path(id): Path<String>) -> Result<StatusCode, ApiError> {
    s.engine.email_draft_delete(&id)?;
    Ok(StatusCode::NO_CONTENT)
}
/// The owner's approval: `{"approved_hash": "<the content_hash they were shown>"}`. A draft changed since is a 409.
async fn send_email_draft(State(s): State<AppState>, Path(id): Path<String>, Json(body): Json<EmailDraftSend>) -> ApiResult<EmailDraft> {
    ok(s.engine.email_draft_send(&id, body).await?)
}
async fn reject_email_draft(
    State(s): State<AppState>,
    Path(id): Path<String>,
    body: Option<Json<EmailDraftReject>>,
) -> ApiResult<EmailDraft> {
    ok(s.engine.email_draft_reject(&id, body.and_then(|b| b.0.reason).as_deref())?)
}
async fn cancel_email_draft(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult<EmailDraft> {
    ok(s.engine.email_draft_cancel(&id)?)
}
async fn mail_accounts(State(s): State<AppState>) -> ApiResult<Vec<MailAccount>> {
    ok(s.engine.mail_accounts())
}
async fn put_mail_accounts(State(s): State<AppState>, Json(body): Json<Vec<MailAccount>>) -> ApiResult<Vec<MailAccount>> {
    ok(s.engine.set_mail_accounts(body)?)
}
async fn test_mail_account(State(s): State<AppState>, Json(body): Json<MailAccount>) -> ApiResult<MailAccountTest> {
    ok(s.engine.mail_account_test(body).await)
}
async fn proactive_status(State(s): State<AppState>) -> ApiResult<ProactiveStatus> {
    ok(s.engine.proactive_status())
}
/// The check woken by the operating system of a phone: the same tick under a hard time budget, answered with a
/// summary small enough for a local notification. The body is optional (`reason`, `budget_s`, `on_power`).
async fn proactive_background_tick(State(s): State<AppState>, body: Option<Json<BackgroundRequest>>) -> ApiResult<BackgroundSummary> {
    ok(s.engine.proactive_background_tick(&body.map(|b| b.0).unwrap_or_default()).await?)
}
/// Wakes the assistant once, now (the same gates as the heartbeat apply: off, quiet hours, budget, power).
async fn proactive_tick(State(s): State<AppState>) -> ApiResult<TickResult> {
    ok(s.engine.proactive_tick(aiw_engine::proactive::Wake::Manual).await?)
}
#[derive(Deserialize)]
struct MemoriesQuery {
    /// active | proposed | forgotten | all; absent = active and proposed.
    status: Option<String>,
    kind: Option<String>,
    /// Search text: the answer is ranked by relevance and carries a `score`.
    q: Option<String>,
}
async fn memories(State(s): State<AppState>, Query(q): Query<MemoriesQuery>) -> ApiResult<Value> {
    let text = q.q.as_deref().map(str::trim).filter(|t| !t.is_empty());
    let Some(text) = text else {
        return ok(serde_json::to_value(s.engine.memories(q.status.as_deref(), q.kind.as_deref())?).unwrap_or(Value::Null));
    };
    let statuses: Vec<&str> = match q.status.as_deref().filter(|x| !x.is_empty()) {
        None => vec!["active", "proposed"],
        Some("all") => vec!["active", "proposed", "forgotten"],
        Some(x @ ("active" | "proposed" | "forgotten")) => vec![x],
        Some(x) => return Err(Error::Invalid(format!("stato non valido «{x}»: usa active, proposed, forgotten o all")).into()),
    };
    let mut hits = s.engine.memory_search(text, None, &statuses, 50).await?;
    if let Some(k) = q.kind.as_deref().filter(|k| !k.is_empty()) {
        hits.retain(|h| h.memory.kind == k);
    }
    ok(serde_json::to_value(hits).unwrap_or(Value::Null))
}
async fn create_memory(State(s): State<AppState>, Json(b): Json<MemoryCreate>) -> ApiResult<Memory> {
    ok(s.engine.memory_create(b)?)
}
async fn patch_memory(State(s): State<AppState>, Path(id): Path<String>, Json(b): Json<MemoryPatch>) -> ApiResult<Memory> {
    ok(s.engine.memory_update(&id, b)?)
}
/// Soft delete: `restore` brings it back.
async fn forget_memory(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult<Memory> {
    ok(s.engine.memory_forget(&id)?)
}
async fn restore_memory(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult<Memory> {
    ok(s.engine.memory_restore(&id)?)
}
async fn approve_memory(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult<Memory> {
    ok(s.engine.memory_approve(&id)?)
}
async fn reject_memory(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult<Memory> {
    ok(s.engine.memory_reject(&id)?)
}
async fn delete_memory(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult<Value> {
    s.engine.memory_delete(&id)?;
    ok(json!({}))
}
#[derive(Deserialize)]
struct DeleteAllMemories {
    /// Must be `true`: there is no way back.
    #[serde(default)]
    confirm: bool,
}
async fn delete_all_memories(State(s): State<AppState>, Query(q): Query<DeleteAllMemories>) -> ApiResult<Value> {
    if !q.confirm {
        return Err(Error::Invalid("per cancellare tutti i ricordi aggiungi ?confirm=true".into()).into());
    }
    ok(json!({"deleted": s.engine.memory_delete_all()?}))
}
#[derive(Deserialize, Default)]
struct ReflectBody {
    run_id: Option<String>,
}
/// Asks the agent for a lesson on the conversation now (the answer waits for the model).
async fn reflect_session(State(s): State<AppState>, Path(id): Path<String>, body: Option<Json<ReflectBody>>) -> ApiResult<Lesson> {
    let b = body.map(|b| b.0).unwrap_or_default();
    ok(s.engine.reflect(&id, b.run_id.as_deref().filter(|r| !r.is_empty())).await?)
}
async fn active_run(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult<Value> {
    if !s.engine.session_exists(&id)? {
        return Err(Error::NotFound(format!("sessione {id} non trovata")).into());
    }
    ok(json!({"run_id": s.engine.active_run(&id)}))
}
/// Screenshots tools took in the session's runs, so the chat can show them again after a reload.
async fn session_images(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult<Vec<SessionImage>> {
    let e = s.engine.clone();
    let out = tokio::task::spawn_blocking(move || e.session_images(&id)).await.map_err(Error::other)??;
    ok(out)
}
#[derive(Deserialize)]
struct RunBody {
    #[serde(default)]
    input: String,
    /// a2ui.action when a surface sends a user action
    kind: Option<String>,
    /// Reasoning for this run only (`off` | `auto` | `deep`): wins over the profile's. Absent: the profile's.
    #[serde(default)]
    thinking: Option<aiw_core::api::ThinkingMode>,
    /// Per-run web search override (`auto` | `on` | `off`). Absent: `auto`.
    #[serde(default)]
    web_search: Option<aiw_core::api::WebSearchMode>,
    /// Files attached to the message (`data` is base64). `input` may be empty when there are some.
    #[serde(default)]
    attachments: Vec<aiw_core::api::AttachmentUpload>,
    /// Sampling and context overrides for this run only: wins over session and profile values.
    #[serde(default)]
    inference_overrides: Option<aiw_core::api::InferenceOverrides>,
    /// System prompt override for this run only: wins over session and agent values.
    #[serde(default)]
    system_prompt: Option<String>,
    /// Knowledge base collection IDs selected for this turn only (empty = no per-turn narrowing).
    #[serde(default)]
    knowledge_collections: Vec<String>,
}
/// Room for the largest allowed attachments (25 MB) as base64 inside JSON, plus the text.
const RUN_BODY_LIMIT: usize = aiw_core::api::MAX_ATTACHMENTS_TOTAL_BYTES / 3 * 4 + (2 << 20);
async fn start_run(State(s): State<AppState>, Path(id): Path<String>, IsOwner(owner): IsOwner, Json(b): Json<RunBody>) -> ApiResult<Value> {
    // The chat of the app shows questions, and takes secrets only from the owner (the secrets
    // endpoint needs full access). This is where a run gets the origin the management tools look for.
    let origin = aiw_engine::RunOrigin { owner, questions: true, secrets: owner };
    if b.system_prompt.is_some() && !owner {
        return Err(Error::Denied("il prompt di sistema di una esecuzione lo cambia solo il proprietario".into()).into());
    }
    let overrides = (b.inference_overrides.is_some() || b.system_prompt.is_some())
        .then_some(aiw_core::api::RunOverrides { inference_overrides: b.inference_overrides, system_prompt: b.system_prompt });
    ok(json!({
        "run_id": s.engine.start_run_with_overrides(&id, b.input, b.kind.as_deref(), b.thinking, b.web_search, b.attachments, Some(origin), None, b.knowledge_collections, overrides).await?
    }))
}

#[derive(Deserialize)]
struct QueueMessageBody {
    #[serde(default)]
    input: String,
    #[serde(default)]
    attachments: Vec<aiw_core::api::AttachmentUpload>,
    #[serde(default)]
    knowledge_collections: Vec<String>,
    #[serde(default)]
    thinking: Option<aiw_core::api::ThinkingMode>,
    #[serde(default)]
    web_search: Option<aiw_core::api::WebSearchMode>,
}

#[derive(Deserialize)]
struct UpdateQueueMessageBody {
    #[serde(default)]
    input: String,
    #[serde(default)]
    attachments: Option<Vec<aiw_core::api::AttachmentUpload>>,
    #[serde(default)]
    knowledge_collections: Option<Vec<String>>,
    /// Absent: unchanged. `null`: back to the setting of the chat.
    #[serde(default, deserialize_with = "present")]
    thinking: Option<Option<aiw_core::api::ThinkingMode>>,
    #[serde(default, deserialize_with = "present")]
    web_search: Option<Option<aiw_core::api::WebSearchMode>>,
}

async fn list_session_queue(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult<Vec<aiw_core::api::QueuedMessage>> {
    ok(s.engine.list_queued_messages(&id)?)
}

async fn enqueue_session_message(
    State(s): State<AppState>,
    Path(id): Path<String>,
    IsOwner(owner): IsOwner,
    Json(b): Json<QueueMessageBody>,
) -> ApiResult<aiw_core::api::QueuedMessage> {
    let origin = aiw_engine::RunOrigin { owner, questions: true, secrets: owner };
    ok(s.engine
        .enqueue_message(
            &id,
            aiw_engine::EnqueueMessageInput {
                input: b.input,
                uploads: b.attachments,
                knowledge_collections: b.knowledge_collections,
                thinking: b.thinking,
                web_search: b.web_search,
                origin: Some(origin),
            },
        )
        .await?)
}

async fn update_session_queued_message(
    State(s): State<AppState>,
    Path((id, item_id)): Path<(String, String)>,
    IsOwner(owner): IsOwner,
    Json(b): Json<UpdateQueueMessageBody>,
) -> ApiResult<aiw_core::api::QueuedMessage> {
    ok(s.engine
        .update_queued_message(
            &id,
            &item_id,
            aiw_engine::UpdateQueuedMessageInput {
                input: b.input,
                uploads: b.attachments,
                knowledge_collections: b.knowledge_collections,
                thinking: b.thinking,
                web_search: b.web_search,
                by_owner: owner,
            },
        )
        .await?)
}

async fn delete_session_queued_message(State(s): State<AppState>, Path((id, item_id)): Path<(String, String)>) -> ApiResult<Value> {
    s.engine.delete_queued_message(&id, &item_id)?;
    ok(json!({"ok": true}))
}

async fn send_session_queued_message_now(
    State(s): State<AppState>,
    Path((id, item_id)): Path<(String, String)>,
    IsOwner(owner): IsOwner,
) -> ApiResult<Value> {
    let origin = aiw_engine::RunOrigin { owner, questions: true, secrets: owner };
    ok(json!({
        "run_id": s.engine.send_queued_message_now(&id, &item_id, Some(origin)).await?
    }))
}
#[derive(Deserialize)]
struct CompareBody {
    #[serde(default)]
    input: String,
    #[serde(default)]
    profile_ids: Vec<String>,
    #[serde(default)]
    thinking: Option<aiw_core::api::ThinkingMode>,
    #[serde(default)]
    web_search: Option<aiw_core::api::WebSearchMode>,
    #[serde(default)]
    attachments: Vec<aiw_core::api::AttachmentUpload>,
    #[serde(default)]
    knowledge_collections: Vec<String>,
}
async fn session_compares(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult<Vec<aiw_core::api::CompareGroup>> {
    let e = s.engine.clone();
    let out = tokio::task::spawn_blocking(move || e.session_compares(&id)).await.map_err(Error::other)??;
    ok(out)
}
async fn start_compare(
    State(s): State<AppState>,
    Path(id): Path<String>,
    IsOwner(owner): IsOwner,
    Json(b): Json<CompareBody>,
) -> ApiResult<aiw_core::api::CompareGroup> {
    let origin = aiw_engine::RunOrigin { owner, questions: true, secrets: owner };
    ok(s.engine
        .start_compare(&id, b.input, b.profile_ids, b.thinking, b.web_search, b.attachments, Some(origin), b.knowledge_collections)
        .await?)
}
async fn select_compare_candidate(
    State(s): State<AppState>,
    Path((id, group_id)): Path<(String, String)>,
    Json(b): Json<aiw_core::api::SelectCompareRequest>,
) -> ApiResult<aiw_core::api::CompareResolveResponse> {
    ok(s.engine.select_compare_candidate(&id, &group_id, &b.candidate_id).await?)
}
async fn merge_compare_responses(
    State(s): State<AppState>,
    Path((id, group_id)): Path<(String, String)>,
) -> ApiResult<aiw_core::api::CompareResolveResponse> {
    ok(s.engine.merge_compare_responses(&id, &group_id).await?)
}
async fn get_attachment(State(s): State<AppState>, Path((id, att)): Path<(String, String)>) -> ApiResult<aiw_core::api::AttachmentData> {
    let e = s.engine.clone();
    let out = tokio::task::spawn_blocking(move || e.attachment_data(&id, &att)).await.map_err(Error::other)??;
    ok(out)
}
async fn cancel_run(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult<Value> {
    s.engine.cancel_run(&id)?;
    ok(json!({}))
}
async fn run_events_json(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult<Value> {
    ok(serde_json::to_value(s.engine.run_events(&id)).unwrap_or(Value::Null))
}

#[derive(Deserialize)]
struct EventsQuery {
    /// Resume after this event (same as the `Last-Event-ID` header).
    after: Option<u64>,
}

/// AG-UI event stream: replays what already happened, then follows the live bus until the run ends.
/// A client that already has events up to `seq` N (`Last-Event-ID: N`, which `EventSource` sends by
/// itself when it reconnects, or `?after=N`) gets only the ones after it.
async fn run_events_sse(
    State(s): State<AppState>,
    Path(id): Path<String>,
    Query(q): Query<EventsQuery>,
    headers: axum::http::HeaderMap,
) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    let after = q.after.or_else(|| headers.get("last-event-id").and_then(|h| h.to_str().ok()).and_then(|v| v.trim().parse::<u64>().ok()));
    let rx = s.engine.subscribe();
    let from_seq = after.map_or(0, |a| a.saturating_add(1));
    let (replay, done) = s.engine.run_events_from(&id, from_seq);
    let next_seq = replay.last().map_or(from_seq, |e| e.seq.saturating_add(1));
    // An unknown or already-finished run has nothing to wait for: close the stream instead of keeping it open forever.
    let finished = done || replay.iter().any(|e| e.event.event.is_terminal());
    let to_event = |ev: &aiw_core::events::TimedEvent, seq: u64| {
        Event::default().id(seq.to_string()).data(serde_json::to_string(ev).unwrap_or_default())
    };
    let replay_stream = stream::iter(replay.iter().map(|e| Ok(to_event(&e.event, e.seq))).collect::<Vec<_>>());
    let run_id = id.clone();
    let live = tokio_stream::wrappers::BroadcastStream::new(rx)
        .filter_map(move |m| {
            let run_id = run_id.clone();
            async move {
                match m {
                    Ok(m) if m.run_id == run_id && m.seq >= next_seq => Some(m),
                    _ => None,
                }
            }
        })
        // The terminal event is delivered and the stream ends right behind it (the `None` marker),
        // instead of waiting for one more event of the run that never comes.
        .flat_map(|m| {
            let last = m.event.event.is_terminal();
            stream::iter(if last { vec![Some(m), None] } else { vec![Some(m)] })
        })
        .take_while(|m| futures::future::ready(m.is_some()))
        .filter_map(futures::future::ready)
        .map(move |m| Ok(to_event(&m.event, m.seq)));
    let stream: std::pin::Pin<Box<dyn Stream<Item = Result<Event, Infallible>> + Send>> =
        if finished { Box::pin(replay_stream) } else { Box::pin(replay_stream.chain(live)) };
    Sse::new(stream).keep_alive(KeepAlive::new().interval(Duration::from_secs(15)))
}

/// Workspace-level topic invalidation stream (`GET /api/events`).
/// Carries only lightweight topic names and timestamps; owner-only topics (`browser`,
/// `browser_view`, `channels`, `contexts`, `mesh`) are filtered out when the caller does not hold `FULL` access.
async fn workspace_events_sse(State(s): State<AppState>, IsOwner(owner): IsOwner) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    let rx = s.engine.subscribe_workspace();
    // Send an immediate comment frame so browsers fire EventSource.onopen without waiting for the first event.
    let initial = stream::once(async { Ok::<Event, Infallible>(Event::default().comment("connected")) });
    let live = tokio_stream::wrappers::BroadcastStream::new(rx).filter_map(move |item| async move {
        match item {
            Ok(ev) => {
                if !owner && ev.topic.is_owner_only() {
                    return None;
                }
                let data = serde_json::to_string(&ev).unwrap_or_default();
                Some(Ok(Event::default().data(data)))
            }
            Err(tokio_stream::wrappers::errors::BroadcastStreamRecvError::Lagged(_)) => {
                let ts = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_millis() as u64;
                Some(Ok(Event::default().data(json!({ "topic": "*", "ts": ts }).to_string())))
            }
        }
    });
    Sse::new(initial.chain(live)).keep_alive(KeepAlive::new().interval(Duration::from_secs(15)))
}

#[derive(Deserialize)]
struct GatewayCaptureBody {
    enabled: bool,
}

async fn gateway_logs_snapshot(State(s): State<AppState>) -> ApiResult<gateway_logs::GatewayLogSnapshot> {
    ok(s.gateway_logs.snapshot())
}

async fn gateway_logs_clear(State(s): State<AppState>) -> ApiResult<Value> {
    ok(json!({ "cleared": s.gateway_logs.clear() }))
}

async fn gateway_logs_set_capture(State(s): State<AppState>, Json(body): Json<GatewayCaptureBody>) -> ApiResult<Value> {
    let capture_payloads = s.gateway_logs.set_capture_payloads(body.enabled);
    ok(json!({ "capture_payloads": capture_payloads }))
}

/// Live gateway request log stream (`GET /api/gateway/logs/stream`, owner-only `FULL` scope).
async fn gateway_logs_sse(State(s): State<AppState>) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    let rx = s.gateway_logs.subscribe();
    let initial = stream::once(async { Ok::<Event, Infallible>(Event::default().comment("connected")) });
    let store = s.gateway_logs;
    let live = tokio_stream::wrappers::BroadcastStream::new(rx).filter_map(move |item| {
        std::future::ready(match item {
            Ok(stored) => {
                let data = serde_json::to_string(&store.live_entry(stored)).unwrap_or_default();
                Some(Ok(Event::default().data(data)))
            }
            Err(tokio_stream::wrappers::errors::BroadcastStreamRecvError::Lagged(skipped)) => {
                Some(Ok(Event::default().event("lagged").data(json!({ "skipped": skipped }).to_string())))
            }
        })
    });
    Sse::new(initial.chain(live)).keep_alive(KeepAlive::new().interval(Duration::from_secs(15)))
}

/// Trajectories as NDJSON, one session per line. Query: `agent`, `since`, `until`, `status`,
/// `limit`, `rated` (up | down | any), `redact=false` (secrets are masked by default), `exclude_path` (repeatable glob).
async fn traces_export(State(s): State<AppState>, axum::extract::RawQuery(q): axum::extract::RawQuery) -> Result<Response, ApiError> {
    let mut f = aiw_engine::traces::TraceFilter::default();
    let url = reqwest::Url::parse(&format!("http://localhost/?{}", q.unwrap_or_default()))
        .map_err(|_| ApiError::new(Error::Invalid("query non valida".into())))?;
    for (k, v) in url.query_pairs() {
        let v = v.into_owned();
        match k.as_ref() {
            "agent" if !v.is_empty() => f.agent = Some(v),
            "since" if !v.is_empty() => f.since = Some(v),
            "until" if !v.is_empty() => f.until = Some(v),
            "status" if !v.is_empty() => f.status = Some(v),
            "rated" if !v.is_empty() => f.rated = Some(v),
            "limit" if !v.is_empty() => {
                f.limit = Some(v.parse().map_err(|_| ApiError::new(Error::Invalid("limit deve essere un numero intero".into())))?)
            }
            "redact" => f.redact = !matches!(v.as_str(), "false" | "0" | "no"),
            "exclude_path" if !v.is_empty() => f.exclude_paths.push(v),
            _ => {}
        }
    }
    let body = aiw_engine::traces::to_jsonl(&s.engine.export_traces(&f)?)?;
    Ok(([(axum::http::header::CONTENT_TYPE, "application/x-ndjson")], body).into_response())
}

async fn approvals(State(s): State<AppState>) -> ApiResult<Vec<ApprovalRequest>> {
    ok(s.engine.approvals())
}
#[derive(Deserialize)]
struct ApprovalBody {
    decision: String,
    #[serde(default)]
    remember: bool,
}
async fn respond_approval(
    State(s): State<AppState>,
    Path(id): Path<String>,
    IsOwner(owner): IsOwner,
    Json(b): Json<ApprovalBody>,
) -> ApiResult<Value> {
    // A confirmation of a management tool counts only from the owner: a paired device gets 403 and the request stays open.
    s.engine.respond_approval_as(&id, b.decision == "allow", b.remember, owner)?;
    ok(json!({}))
}
/// The questions of the agent (`ask_user`) that wait for the person.
async fn questions(State(s): State<AppState>) -> ApiResult<Vec<Question>> {
    ok(s.engine.questions())
}
/// `POST /api/questions/{id}`: an answer (`{"action":"answer", "selected": …}`) or `{"action":"decline"}`.
/// An answer that does not fit the question is a 400 and the question stays open; a closed one is a 404.
async fn respond_question(State(s): State<AppState>, Path(id): Path<String>, Json(b): Json<QuestionReply>) -> ApiResult<Value> {
    s.engine.respond_question(&id, b)?;
    ok(json!({}))
}
// ------------------------------------------------------------------ live view of the browser (owner only)

/// What the browser shows and who drives it. `no-store`: it names the page in front.
async fn browser_state(State(s): State<AppState>) -> Result<Response, ApiError> {
    Ok(([(axum::http::header::CACHE_CONTROL, "no-store")], Json(s.engine.browser_state().await)).into_response())
}

/// One frame of the page as a data URL (the in-app IPC carries JSON only). Never stored, never cached: `{"running":false}` when
/// no browser runs (this route never starts one), 409 while a window of the site waits for an answer.
async fn browser_frame(State(s): State<AppState>) -> Result<Response, ApiError> {
    browser_frame_response(&s).await
}

async fn browser_frame_response(s: &AppState) -> Result<Response, ApiError> {
    use base64::Engine as _;
    let body = match s.engine.browser_frame().await? {
        None => json!({"running": false}),
        Some(f) => json!({
            "running": true,
            "image": format!("data:image/jpeg;base64,{}", base64::engine::general_purpose::STANDARD.encode(&f.jpeg)),
            "width": f.width,
            "height": f.height,
        }),
    };
    Ok(([(axum::http::header::CACHE_CONTROL, "no-store")], Json(body)).into_response())
}

/// A body read by hand: one that does not fit is refused with a fixed sentence, never with the parser's message, which
/// could quote what the person typed.
fn browser_body(bytes: &[u8]) -> Result<Value, ApiError> {
    serde_json::from_slice(bytes).map_err(|_| ApiError::new(Error::Invalid("richiesta non valida".into())))
}

/// `{"action":"pause"|"resume"|"take"|"give_back"}`: the person's controls. Each change of who drives is one audit row.
async fn browser_control(State(s): State<AppState>, body: axum::body::Bytes) -> Result<Response, ApiError> {
    let b = browser_body(&body)?;
    let action = b.get("action").and_then(Value::as_str).ok_or_else(|| ApiError::new(Error::Invalid("manca `action`".into())))?;
    let state = s.engine.browser_control(action).await?;
    Ok(([(axum::http::header::CACHE_CONTROL, "no-store")], Json(state)).into_response())
}

/// The token of a paired device (and its name), for the routes a phone uses to look. This computer without a token has no use for them.
fn viewer(ctx: &AuthContext) -> Result<(String, String), ApiError> {
    ctx.token.as_ref().map(|t| (t.id.clone(), t.name.clone())).ok_or_else(|| {
        ApiError::new(Error::Invalid("serve un dispositivo accoppiato: da questo computer il browser si vede già dall'app".into()))
    })
}

/// A phone asks to look at the browser; the computer has to say yes (`browser_view_requests`).
async fn browser_view_request(State(s): State<AppState>, axum::Extension(ctx): axum::Extension<AuthContext>) -> ApiResult<Value> {
    let (id, name) = viewer(&ctx)?;
    ok(json!(s.engine.browser_view_request(&id, &name)?))
}

/// Where the phone's request stands: `none`, `pending` or `granted`, and the seconds left.
async fn browser_view_status(State(s): State<AppState>, axum::Extension(ctx): axum::Extension<AuthContext>) -> Result<Response, ApiError> {
    let (id, _) = viewer(&ctx)?;
    Ok(([(axum::http::header::CACHE_CONTROL, "no-store")], Json(json!(s.engine.browser_view_status(&id)))).into_response())
}

/// One frame for a phone that has the computer's yes; 403 otherwise. The same frame as the owner's, never kept.
async fn browser_view_frame(State(s): State<AppState>, axum::Extension(ctx): axum::Extension<AuthContext>) -> Result<Response, ApiError> {
    let (id, _) = viewer(&ctx)?;
    if !s.engine.browser_view_allowed(&id) {
        return Err(ApiError::new(Error::Denied("il computer non ha ancora dato il permesso di vedere il browser".into())));
    }
    browser_frame_response(&s).await
}

/// The requests waiting for a yes on this computer, and the devices that can look now.
async fn browser_view_requests(State(s): State<AppState>) -> Result<Response, ApiError> {
    let body = json!({"requests": s.engine.browser_view_requests(), "viewers": s.engine.browser_view_grants()});
    Ok(([(axum::http::header::CACHE_CONTROL, "no-store")], Json(body)).into_response())
}

async fn browser_view_decide(
    State(s): State<AppState>,
    axum::extract::Path((id, decision)): axum::extract::Path<(String, String)>,
) -> ApiResult<Value> {
    let approve = match decision.as_str() {
        "approve" => true,
        "deny" => false,
        _ => return Err(ApiError::new(Error::Invalid("la risposta è `approve` o `deny`".into()))),
    };
    s.engine.browser_view_decide(&id, approve)?;
    ok(json!({}))
}

/// «Basta»: ends every yes and forgets the requests.
async fn browser_view_revoke(State(s): State<AppState>) -> ApiResult<Value> {
    ok(json!({"ended": s.engine.browser_view_revoke_all()}))
}

/// Click, scroll, key or text of the person in the page. Accepted only while they drive; never logged, never kept.
async fn browser_input(State(s): State<AppState>, body: axum::body::Bytes) -> ApiResult<Value> {
    let input: aiw_engine::BrowserInput =
        serde_json::from_slice(&body).map_err(|_| ApiError::new(Error::Invalid("input non valido".into())))?;
    s.engine.browser_input(input).await?;
    ok(json!({}))
}

/// `{"action":"accept"|"dismiss","text":"…"?}`: the person answers a window of the site.
async fn browser_dialog(State(s): State<AppState>, body: axum::body::Bytes) -> ApiResult<Value> {
    let b = browser_body(&body)?;
    let accept = match b.get("action").and_then(Value::as_str) {
        Some("accept") => true,
        Some("dismiss") => false,
        _ => return Err(ApiError::new(Error::Invalid("`action` deve essere accept o dismiss".into()))),
    };
    let text = b.get("text").and_then(Value::as_str).map(String::from);
    s.engine.browser_dialog(accept, text).await?;
    ok(json!({}))
}

/// The requests for a secret that wait for the person: never a value.
async fn secret_requests(State(s): State<AppState>) -> ApiResult<Vec<SecretRequest>> {
    ok(s.engine.secret_requests())
}
/// The body of `POST /api/secret-requests/{id}`, read by hand: a body that does not fit is refused with a
/// fixed sentence, never with the parser's message, which could quote what was typed.
fn secret_answer(b: &Value) -> Result<SecretAnswer, Error> {
    let action = b.get("action").and_then(Value::as_str).ok_or_else(|| Error::Invalid("manca `action`: usa provide o decline".into()))?;
    let value = match b.get("value") {
        None | Some(Value::Null) => None,
        Some(Value::String(v)) => Some(v.clone()),
        Some(_) => return Err(Error::Invalid("`value` deve essere un testo".into())),
    };
    Ok(SecretAnswer { action: action.into(), value })
}
/// `POST /api/secret-requests/{id}`: `{"action":"provide","value":"…"}` stores the secret where the request said
/// (`{"stored": true}`), `{"action":"decline"}` closes it. This route needs full access (see `scopes.rs`). A value the
/// destination refuses is a 401 or 400 without the value in the message, and the request stays open.
async fn respond_secret_request(
    State(s): State<AppState>,
    Path(id): Path<String>,
    IsOwner(owner): IsOwner,
    Json(b): Json<Value>,
) -> ApiResult<Value> {
    let answer = secret_answer(&b)?;
    let provided = answer.action == "provide";
    s.engine.respond_secret(&id, answer, owner).await?;
    ok(if provided { json!({"stored": true}) } else { json!({}) })
}
async fn webhook(
    State(s): State<AppState>,
    Path(id): Path<String>,
    Query(q): Query<std::collections::HashMap<String, String>>,
    headers: axum::http::HeaderMap,
    body: axum::body::Bytes,
) -> ApiResult<Value> {
    let secret = headers.get("x-aiw-secret").and_then(|h| h.to_str().ok()).map(String::from).or_else(|| q.get("secret").cloned());
    let signature = headers.get("x-hub-signature-256").and_then(|h| h.to_str().ok());
    let run = s.engine.trigger_webhook(&id, secret.as_deref(), signature, &body).await?;
    ok(json!({"run_id": run.id, "status": run.status}))
}

/// Port and LAN exposure of the HTTP listener started by [`serve`] in this process. The router
/// also runs without it (the desktop shell over IPC, tests): then the settings are the reference.
static LISTENER: std::sync::OnceLock<(u16, bool)> = std::sync::OnceLock::new();

fn server_port(s: &AppState) -> u16 {
    match LISTENER.get() {
        Some(&(port, _)) => port,
        None => s.engine.config().effective.get("server.port").and_then(|v| v.as_u64()).unwrap_or(7777) as u16,
    }
}

/// `https` when the listener of this process speaks TLS.
fn scheme(s: &AppState) -> &'static str {
    if s.engine.tls_active() {
        "https"
    } else {
        "http"
    }
}

fn lan_enabled(s: &AppState) -> bool {
    match LISTENER.get() {
        Some(&(_, lan)) => lan,
        None => s.engine.config().effective.get("server.lan").and_then(|v| v.as_bool()).unwrap_or(false),
    }
}

async fn mesh_state(State(s): State<AppState>) -> ApiResult<Value> {
    let address = mesh::lan_ip().filter(|_| lan_enabled(&s)).map(|ip| format!("{}://{ip}:{}", scheme(&s), server_port(&s)));
    ok(json!({
        "discovery": mesh::discovery_running(),
        "address": address,
        "discovered": mesh::discovered(),
        "peers": s.engine.peers(),
    }))
}

#[derive(Deserialize)]
struct MeshPair {
    address: String,
    code: String,
    /// SHA-256 of the other device's certificate (required for an `https://` address).
    #[serde(default)]
    fingerprint: Option<String>,
}
async fn mesh_pair(State(s): State<AppState>, Json(b): Json<MeshPair>) -> ApiResult<PeerDevice> {
    ok(s.engine.pair_with_peer(&b.address, &b.code, b.fingerprint.as_deref()).await?)
}
async fn mesh_remove_peer(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult<Value> {
    s.engine.remove_peer(&id).await?;
    ok(json!({}))
}

/// Pairing link + QR (only for this device: it carries the current code).
async fn pairing_qr(State(s): State<AppState>, req: Request) -> ApiResult<Value> {
    if !is_local(&req) {
        return Err(ApiError::new(Error::Denied("il QR di pairing si mostra solo sul dispositivo stesso".into())));
    }
    if !lan_enabled(&s) {
        return Err(ApiError::new(Error::Invalid("attiva l'accesso dalla LAN (server.lan) per accoppiare altri dispositivi".into())));
    }
    let ip = mesh::lan_ip().ok_or_else(|| ApiError::new(Error::Unsupported("nessuna interfaccia di rete locale".into())))?;
    let (url, svg) = mesh::pairing_qr(
        &format!("{}://{ip}:{}", scheme(&s), server_port(&s)),
        &s.engine.pairing_code(),
        s.engine.tls_fingerprint().as_deref(),
    )
    .map_err(|e| ApiError::new(Error::Runtime(e)))?;
    ok(json!({"url": url, "svg": svg}))
}

// ------------------------------------------------------------------ voice

/// Audio cap plus the base64 overhead of the JSON form used over the app's IPC bridge.
const VOICE_BODY_LIMIT: usize = aiw_engine::voice::MAX_AUDIO_BYTES / 3 * 4 + (1 << 20);

/// The text to read aloud is capped at `MAX_CHARS` characters (up to 4 bytes each) plus the JSON around it.
const SPEECH_BODY_LIMIT: usize = aiw_engine::tts::MAX_CHARS * 4 + (16 << 10);

async fn voice_status(State(s): State<AppState>) -> ApiResult<VoiceStatus> {
    ok(s.engine.voice_status())
}

#[derive(Deserialize, Default)]
struct VoiceQuery {
    language: Option<String>,
}

/// `POST /api/voice/transcribe`: the raw audio (`Content-Type: audio/wav`…), or JSON
/// `{"audio": base64, "mime"?, "language"?}` for the app's IPC bridge, which carries JSON only.
async fn voice_transcribe(State(s): State<AppState>, Query(q): Query<VoiceQuery>, req: Request) -> Response {
    use base64::Engine as _;
    let ct = req.headers().get(axum::http::header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).unwrap_or("audio/wav").to_string();
    let Ok(body) = axum::body::to_bytes(req.into_body(), VOICE_BODY_LIMIT).await else {
        return audio_too_large();
    };
    let invalid = |m: String| ApiError::new(Error::Invalid(m)).into_response();
    let (audio, mime, language) = if ct.starts_with("application/json") {
        let v: Value = match serde_json::from_slice(&body) {
            Ok(v) => v,
            Err(e) => return invalid(format!("JSON non valido: {}", extract::localize(&e.to_string()))),
        };
        let Some(b64) = v["audio"].as_str() else {
            return invalid("manca il campo audio (base64)".into());
        };
        let Ok(audio) = base64::engine::general_purpose::STANDARD.decode(b64.trim()) else {
            return invalid("l'audio non è base64 valido".into());
        };
        (audio, v["mime"].as_str().unwrap_or("audio/wav").to_string(), v["language"].as_str().map(String::from).or(q.language))
    } else {
        (body.to_vec(), ct, q.language)
    };
    match s.engine.transcribe(&audio, &mime, language.as_deref()).await {
        Ok(t) => Json(t).into_response(),
        Err(e) => ApiError::new(e).into_response(),
    }
}

/// What the speech routes accept: the app's own shape and OpenAI's (`input`, `model`).
#[derive(Deserialize, Default)]
#[serde(default)]
struct SpeakBody {
    #[serde(alias = "input")]
    text: String,
    language: Option<String>,
    voice: Option<String>,
    speed: Option<f64>,
    response_format: Option<String>,
}

impl SpeakBody {
    fn request(self) -> aiw_engine::tts::SpeakRequest {
        aiw_engine::tts::SpeakRequest { text: self.text, language: self.language, voice: self.voice, speed: self.speed }
    }
}

/// `POST /api/voice/speak`: `{"text", "language"?, "voice"?, "speed"?}` → `{mime, audio (base64
/// WAV), backend, elapsed_ms}` (JSON because the app's IPC bridge carries JSON only). 422 when no
/// neural engine is active: the app then reads with the system's voices.
async fn voice_speak(State(s): State<AppState>, Json(body): Json<SpeakBody>) -> ApiResult<Speech> {
    use base64::Engine as _;
    let out = s.engine.speak(body.request(), &tokio_util::sync::CancellationToken::new()).await?;
    ok(Speech {
        mime: "audio/wav".into(),
        audio: base64::engine::general_purpose::STANDARD.encode(&out.wav),
        backend: out.backend,
        elapsed_ms: out.elapsed_ms,
    })
}

/// `POST /v1/audio/speech` (OpenAI JSON: `model`, `input`, `voice`, `response_format`, `speed`):
/// other apps and paired devices read text aloud with this device's voice. The answer is a WAV
/// (`response_format` absent or `wav`). Nothing is forwarded to another device.
async fn audio_speech(
    State(s): State<AppState>,
    extract::RequestStarted(started): extract::RequestStarted,
    headers: axum::http::HeaderMap,
    raw: Result<extract::JsonBody, extract::ApiRejection>,
) -> Response {
    let clean_headers = gateway_logs::sanitize_headers(&headers);
    let raw = match raw {
        Ok(v) => v,
        Err(e) => {
            s.gateway_logs.push(
                started,
                gateway_logs::GatewayLogEntry {
                    id: aiw_core::ids::new_id("gwlog"),
                    timestamp: jiff::Timestamp::now().to_string(),
                    protocol: gateway_logs::GatewayProtocol::Audio,
                    method: "POST".into(),
                    path: "/v1/audio/speech".into(),
                    status: e.status().as_u16(),
                    requested_model: None,
                    resolved_model: None,
                    latency_ms: started.elapsed().as_millis() as u64,
                    ttft_ms: None,
                    prompt_tokens: None,
                    completion_tokens: None,
                    tokens_per_sec: None,
                    stream: false,
                    error: Some(e.message().to_string()),
                    headers: clean_headers,
                    request_body: None,
                    response_body: None,
                    truncated: false,
                },
            );
            return e.into_response();
        }
    };
    let raw_val = raw.value();
    let req_preview = gateway_logs::capture_if_enabled(&s.gateway_logs, &raw_val);
    let requested_model = raw_val["model"].as_str().filter(|m| !m.is_empty()).map(String::from);
    let body: SpeakBody = match raw.parse() {
        Ok(b) => b,
        Err(e) => {
            s.gateway_logs.push(
                started,
                gateway_logs::GatewayLogEntry {
                    id: aiw_core::ids::new_id("gwlog"),
                    timestamp: jiff::Timestamp::now().to_string(),
                    protocol: gateway_logs::GatewayProtocol::Audio,
                    method: "POST".into(),
                    path: "/v1/audio/speech".into(),
                    status: e.status().as_u16(),
                    requested_model,
                    resolved_model: None,
                    latency_ms: started.elapsed().as_millis() as u64,
                    ttft_ms: None,
                    prompt_tokens: None,
                    completion_tokens: None,
                    tokens_per_sec: None,
                    stream: false,
                    error: Some(e.message().to_string()),
                    headers: clean_headers,
                    request_body: req_preview,
                    response_body: None,
                    truncated: false,
                },
            );
            return e.into_response();
        }
    };
    if body.response_format.as_deref().is_some_and(|f| !f.eq_ignore_ascii_case("wav")) {
        let msg = "formato non supportato: questo dispositivo produce solo audio WAV (response_format: \"wav\")";
        let err = ApiError::new(Error::Invalid(msg.into()));
        s.gateway_logs.push(
            started,
            gateway_logs::GatewayLogEntry {
                id: aiw_core::ids::new_id("gwlog"),
                timestamp: jiff::Timestamp::now().to_string(),
                protocol: gateway_logs::GatewayProtocol::Audio,
                method: "POST".into(),
                path: "/v1/audio/speech".into(),
                status: err.error.status(),
                requested_model,
                resolved_model: None,
                latency_ms: started.elapsed().as_millis() as u64,
                ttft_ms: None,
                prompt_tokens: None,
                completion_tokens: None,
                tokens_per_sec: None,
                stream: false,
                error: Some(msg.into()),
                headers: clean_headers,
                request_body: req_preview,
                response_body: None,
                truncated: false,
            },
        );
        return err.into_response();
    }
    match s.engine.speak(body.request(), &tokio_util::sync::CancellationToken::new()).await {
        Ok(out) => {
            let wav_len = out.wav.len();
            s.gateway_logs.push(
                started,
                gateway_logs::GatewayLogEntry {
                    id: aiw_core::ids::new_id("gwlog"),
                    timestamp: jiff::Timestamp::now().to_string(),
                    protocol: gateway_logs::GatewayProtocol::Audio,
                    method: "POST".into(),
                    path: "/v1/audio/speech".into(),
                    status: StatusCode::OK.as_u16(),
                    requested_model,
                    resolved_model: None,
                    latency_ms: started.elapsed().as_millis() as u64,
                    ttft_ms: None,
                    prompt_tokens: None,
                    completion_tokens: None,
                    tokens_per_sec: None,
                    stream: false,
                    error: None,
                    headers: clean_headers,
                    request_body: req_preview,
                    response_body: s.gateway_logs.capture_payloads().then(|| format!("[audio/wav; {wav_len} bytes]")),
                    truncated: false,
                },
            );
            ([(axum::http::header::CONTENT_TYPE, "audio/wav")], out.wav).into_response()
        }
        Err(e) => {
            let err = ApiError::new(e);
            s.gateway_logs.push(
                started,
                gateway_logs::GatewayLogEntry {
                    id: aiw_core::ids::new_id("gwlog"),
                    timestamp: jiff::Timestamp::now().to_string(),
                    protocol: gateway_logs::GatewayProtocol::Audio,
                    method: "POST".into(),
                    path: "/v1/audio/speech".into(),
                    status: err.error.status(),
                    requested_model,
                    resolved_model: None,
                    latency_ms: started.elapsed().as_millis() as u64,
                    ttft_ms: None,
                    prompt_tokens: None,
                    completion_tokens: None,
                    tokens_per_sec: None,
                    stream: false,
                    error: Some(err.error.to_string()),
                    headers: clean_headers,
                    request_body: req_preview,
                    response_body: None,
                    truncated: false,
                },
            );
            err.into_response()
        }
    }
}

/// 413 in the API's error shape.
fn audio_too_large() -> Response {
    (
        StatusCode::PAYLOAD_TOO_LARGE,
        Json(json!({"error": format!("l'audio supera il limite di {} MB", aiw_engine::voice::MAX_AUDIO_BYTES >> 20)})),
    )
        .into_response()
}

/// A multipart parsing error in the API's error shape (413 when the size limit was hit).
fn multipart_error(e: axum::extract::multipart::MultipartError) -> Response {
    if e.status() == StatusCode::PAYLOAD_TOO_LARGE {
        return audio_too_large();
    }
    ApiError::new(Error::Invalid("richiesta multipart non valida".into())).into_response()
}

/// `POST /v1/audio/transcriptions` (OpenAI multipart): other apps and paired devices use this
/// device's speech recognition. Such requests are never forwarded to another device.
async fn audio_transcriptions(
    State(s): State<AppState>,
    extract::RequestStarted(started): extract::RequestStarted,
    headers: axum::http::HeaderMap,
    form: Result<axum::extract::Multipart, axum::extract::multipart::MultipartRejection>,
) -> Response {
    let clean_headers = gateway_logs::sanitize_headers(&headers);
    let record = |status: u16, model: Option<String>, err: Option<String>, resp_body: Option<String>| {
        s.gateway_logs.push(
            started,
            gateway_logs::GatewayLogEntry {
                id: aiw_core::ids::new_id("gwlog"),
                timestamp: jiff::Timestamp::now().to_string(),
                protocol: gateway_logs::GatewayProtocol::Audio,
                method: "POST".into(),
                path: "/v1/audio/transcriptions".into(),
                status,
                requested_model: model,
                resolved_model: None,
                latency_ms: started.elapsed().as_millis() as u64,
                ttft_ms: None,
                prompt_tokens: None,
                completion_tokens: None,
                tokens_per_sec: None,
                stream: false,
                error: err,
                headers: clean_headers.clone(),
                request_body: s.gateway_logs.capture_payloads().then(|| "[multipart/form-data; audio]".into()),
                response_body: resp_body,
                truncated: false,
            },
        );
    };
    let Ok(mut form) = form else {
        let msg = "serve una richiesta multipart/form-data con il campo file";
        record(StatusCode::BAD_REQUEST.as_u16(), None, Some(msg.into()), None);
        return ApiError::new(Error::Invalid(msg.into())).into_response();
    };
    let invalid = |m: &str| ApiError::new(Error::Invalid(m.into())).into_response();
    let (mut audio, mut mime, mut language, mut format, mut model) = (None, String::from("audio/wav"), None, String::from("json"), None);
    loop {
        let field = match form.next_field().await {
            Ok(Some(f)) => f,
            Ok(None) => break,
            Err(e) => {
                let res = multipart_error(e);
                record(res.status().as_u16(), model, Some("richiesta multipart non valida".into()), None);
                return res;
            }
        };
        match field.name().unwrap_or_default() {
            "file" => {
                if let Some(ct) = field.content_type() {
                    mime = ct.to_string();
                }
                match field.bytes().await {
                    Ok(b) => audio = Some(b),
                    Err(e) => {
                        let res = multipart_error(e);
                        record(res.status().as_u16(), model, Some("richiesta multipart non valida".into()), None);
                        return res;
                    }
                }
            }
            "model" => {
                if let Ok(t) = field.text().await {
                    if !t.is_empty() {
                        model = Some(t);
                    }
                }
            }
            "language" => match field.text().await {
                Ok(t) => language = Some(t),
                Err(e) => {
                    let res = multipart_error(e);
                    record(res.status().as_u16(), model, Some("richiesta multipart non valida".into()), None);
                    return res;
                }
            },
            "response_format" => match field.text().await {
                Ok(t) => format = t,
                Err(e) => {
                    let res = multipart_error(e);
                    record(res.status().as_u16(), model, Some("richiesta multipart non valida".into()), None);
                    return res;
                }
            },
            _ => {}
        }
    }
    let Some(audio) = audio else {
        record(StatusCode::BAD_REQUEST.as_u16(), model, Some("manca il campo file".into()), None);
        return invalid("manca il campo file");
    };
    if aiw_runtimes::stt::wav_info(&audio).is_some() {
        mime = "audio/wav".into();
    }
    let t = match s.engine.transcribe_for_peer(&audio, &mime, language.as_deref()).await {
        Ok(t) => t,
        Err(e) => {
            let err = ApiError::new(e);
            record(err.error.status(), model, Some(err.error.to_string()), None);
            return err.into_response();
        }
    };
    match format.as_str() {
        "text" => {
            record(StatusCode::OK.as_u16(), model, None, s.gateway_logs.capture_payloads().then(|| t.text.clone()));
            t.text.into_response()
        }
        "verbose_json" => {
            let v = json!({
                "task": "transcribe",
                "language": t.language,
                "duration": t.duration_ms.map(|d| d as f64 / 1000.0),
                "text": t.text
            });
            record(StatusCode::OK.as_u16(), model, None, gateway_logs::capture_if_enabled(&s.gateway_logs, &v));
            Json(v).into_response()
        }
        _ => {
            let v = json!({ "text": t.text });
            record(StatusCode::OK.as_u16(), model, None, gateway_logs::capture_if_enabled(&s.gateway_logs, &v));
            Json(v).into_response()
        }
    }
}

async fn workflows(State(s): State<AppState>) -> ApiResult<Vec<WorkflowDef>> {
    ok(s.engine.workflows()?)
}
async fn workflow_runs(State(s): State<AppState>) -> ApiResult<Vec<WorkflowRun>> {
    ok(s.engine.workflow_runs())
}
async fn save_workflow(State(s): State<AppState>, Path(id): Path<String>, Json(mut w): Json<WorkflowDef>) -> ApiResult<WorkflowDef> {
    w.id = id;
    ok(s.engine.save_workflow(w)?)
}
async fn delete_workflow(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult<Value> {
    ok(json!({"deleted": s.engine.delete_workflow(&id)?}))
}
#[derive(Deserialize, Default)]
struct RunWf {
    #[serde(default)]
    inputs: Map<String, Value>,
    #[serde(default)]
    confirm_kill_switch: bool,
}
async fn run_workflow(
    State(s): State<AppState>,
    IsOwner(owner): IsOwner,
    Path(id): Path<String>,
    body: Option<Json<RunWf>>,
) -> ApiResult<WorkflowRun> {
    let body = body.map(|b| b.0).unwrap_or_default();
    // The kill switch is a hard stop. Only the owner of this computer can confirm a one-off run;
    // a paired device, a webhook, or the assistant cannot set the flag and slip past it.
    let confirm = owner && body.confirm_kill_switch;
    ok(s.engine.run_workflow_with_confirm(&id, body.inputs, "user", confirm).await?)
}
#[derive(Deserialize, Default)]
struct ResumeWf {
    #[serde(default)]
    force: bool,
}
async fn resume_workflow_run(State(s): State<AppState>, Path(id): Path<String>, body: Option<Json<ResumeWf>>) -> ApiResult<WorkflowRun> {
    let force = body.map(|b| b.0.force).unwrap_or(false);
    ok(s.engine.resume_workflow_run(&id, force).await?)
}
async fn cancel_workflow_run(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult<WorkflowRun> {
    ok(s.engine.cancel_workflow_run(&id)?)
}
async fn eval_suites(State(s): State<AppState>) -> ApiResult<Vec<aiw_eval::Suite>> {
    ok(s.engine.eval_suites()?)
}
async fn eval_suite(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult<aiw_eval::Suite> {
    ok(s.engine.eval_suite(&id)?)
}
/// The body is the suite as JSON, or `{"text": "<yaml|json>"}` as the editors send it; the id is the one in the path.
async fn save_eval_suite(State(s): State<AppState>, Path(id): Path<String>, Json(body): Json<Value>) -> ApiResult<aiw_eval::Suite> {
    let mut suite = match body.get("text").and_then(Value::as_str) {
        Some(text) => aiw_eval::Suite::parse(text)?,
        None => aiw_eval::Suite::parse(&body.to_string())?,
    };
    if suite.id != id {
        return Err(ApiError::new(Error::Invalid(format!(
            "l'id della suite (`{}`) non corrisponde a quello dell'indirizzo (`{id}`)",
            suite.id
        ))));
    }
    // A `command` grader runs a shell command with the user's permissions, outside the agent's sandbox and without any
    // confirmation: whoever holds an API token must not be able to write one. Those suites come from files in `~/.aiw/evals`.
    if suite.tasks.iter().flat_map(|t| &t.graders).any(|g| g.kind() == "command") {
        return Err(ApiError::new(Error::Invalid(
            "i grader `command` eseguono comandi con i tuoi permessi: si scrivono solo in un file in ~/.aiw/evals o si lanciano dalla CLI"
                .into(),
        )));
    }
    suite.id = id;
    ok(s.engine.save_eval_suite(suite)?)
}
async fn delete_eval_suite(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult<Value> {
    s.engine.delete_eval_suite(&id)?;
    ok(json!({"deleted": true}))
}
#[derive(Deserialize, Default)]
struct StartEval {
    agent: Option<String>,
    profile: Option<String>,
    repeat: Option<u32>,
}
/// Starts the suite in the background; the answer is the report as it is (`running`), to be polled at `/api/eval-runs/{id}`.
async fn start_eval(
    State(s): State<AppState>,
    axum::Extension(ctx): axum::Extension<AuthContext>,
    Path(id): Path<String>,
    body: Option<Json<StartEval>>,
) -> ApiResult<aiw_eval::EvalReport> {
    if !ctx.full {
        return Err(ApiError::new(Error::Denied("solo il proprietario di questo computer può avviare una valutazione".into())));
    }
    let b = body.map(|b| b.0).unwrap_or_default();
    let suite = s.engine.eval_suite(&id)?;
    let req = aiw_engine::eval::EvalRequest {
        agent: b.agent.filter(|a| !a.is_empty()),
        profile: b.profile.filter(|p| !p.is_empty()),
        repeat: b.repeat,
        ..Default::default()
    };
    ok(s.engine.start_eval(suite, req)?)
}
#[derive(Deserialize)]
struct RewardBody {
    task_id: String,
    output: String,
}
/// Scores an answer with the graders of a task (only the ones that look at the answer): the reward of a
/// reinforcement-learning trainer. Guarded like every other route.
async fn eval_reward(
    State(s): State<AppState>,
    Path(id): Path<String>,
    Json(b): Json<RewardBody>,
) -> ApiResult<aiw_engine::reward::RewardResult> {
    ok(s.engine.reward(&id, &b.task_id, &b.output).await?)
}
async fn agent_routing(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult<aiw_core::api::RoutingStats> {
    ok(s.engine.routing_stats(&id)?)
}
async fn reset_agent_routing(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult<Value> {
    s.engine.reset_routing(&id)?;
    ok(json!({"reset": true}))
}
#[derive(Deserialize)]
struct StartOptimization {
    agent: String,
    variants: Option<u32>,
    profile: Option<String>,
    repeat: Option<u32>,
}
/// Starts the optimization of an agent's prompt in the background; the answer is the record as it is (`running`), to be
/// polled at `/api/prompt-optimizations/{id}`. Nothing is applied to the agent.
async fn start_optimization(
    State(s): State<AppState>,
    Path(id): Path<String>,
    Json(b): Json<StartOptimization>,
) -> ApiResult<PromptOptimization> {
    let suite = s.engine.eval_suite(&id)?;
    let opts =
        aiw_engine::optimize::OptimizeOptions { variants: b.variants, profile: b.profile.filter(|p| !p.is_empty()), repeat: b.repeat };
    ok(s.engine.start_prompt_optimization(suite, &b.agent, opts)?)
}
async fn prompt_optimizations(State(s): State<AppState>) -> ApiResult<Vec<PromptOptimization>> {
    ok(s.engine.prompt_optimizations()?)
}
async fn prompt_optimization(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult<PromptOptimization> {
    ok(s.engine.prompt_optimization(&id)?)
}
#[derive(Deserialize)]
struct ApplyOptimization {
    /// Index in `variants` (from 0).
    variant: usize,
}
/// Saves the prompt of a variant as the system prompt of the agent: the only way a prompt changes, always asked for.
async fn apply_optimization(
    State(s): State<AppState>,
    Path(id): Path<String>,
    Json(b): Json<ApplyOptimization>,
) -> ApiResult<PromptOptimization> {
    ok(s.engine.apply_prompt_optimization(&id, b.variant)?)
}
async fn eval_runs(State(s): State<AppState>) -> ApiResult<Vec<aiw_eval::EvalReport>> {
    ok(s.engine.eval_reports()?)
}
async fn eval_run(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult<aiw_eval::EvalReport> {
    ok(s.engine.eval_report(&id)?)
}
#[derive(Deserialize)]
struct CompareQuery {
    a: String,
    b: String,
}
async fn compare_eval_runs(State(s): State<AppState>, Query(q): Query<CompareQuery>) -> ApiResult<aiw_eval::Comparison> {
    // Only stored reports by id: a path from the network is not read.
    ok(aiw_eval::compare(&s.engine.eval_report(&q.a)?, &s.engine.eval_report(&q.b)?))
}
async fn trainers(State(s): State<AppState>) -> ApiResult<Vec<aiw_runtimes::trainer::TrainerInfo>> {
    ok(s.engine.trainers().await)
}
async fn trainer_install_plan(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult<aiw_runtimes::install::InstallPlan> {
    ok(s.engine.trainer_install_plan(&id).await?)
}
async fn trainer_install_start(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult<aiw_runtimes::install::InstallJob> {
    ok(s.engine.trainer_install_start(&id).await?)
}
async fn trainer_install_status(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult<Option<aiw_runtimes::install::InstallJob>> {
    ok(s.engine.trainer_install_status(&id))
}
async fn train_doctor(State(s): State<AppState>) -> ApiResult<aiw_engine::train::TrainDoctor> {
    ok(s.engine.train_doctor().await)
}
async fn datasets(State(s): State<AppState>) -> ApiResult<Vec<aiw_core::api::DatasetInfo>> {
    let e = s.engine.clone();
    let out = tokio::task::spawn_blocking(move || e.datasets()).await.map_err(Error::other)??;
    ok(out)
}
async fn build_dataset(State(s): State<AppState>, Json(spec): Json<aiw_core::api::DatasetSpec>) -> ApiResult<aiw_core::api::DatasetInfo> {
    let e = s.engine.clone();
    let out = tokio::task::spawn_blocking(move || e.build_dataset(&spec)).await.map_err(Error::other)??;
    ok(out)
}
#[derive(Deserialize)]
struct SftImport {
    name: String,
    jsonl: String,
}

async fn import_sft_dataset(State(s): State<AppState>, Json(input): Json<SftImport>) -> ApiResult<DatasetInfo> {
    let e = s.engine.clone();
    let out = tokio::task::spawn_blocking(move || e.import_sft_dataset(&input.name, &input.jsonl)).await.map_err(Error::other)??;
    ok(out)
}

async fn dataset(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult<aiw_core::api::DatasetInfo> {
    let e = s.engine.clone();
    let out = tokio::task::spawn_blocking(move || e.dataset(&id)).await.map_err(Error::other)??;
    ok(out)
}
async fn delete_dataset(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult<Value> {
    let e = s.engine.clone();
    tokio::task::spawn_blocking(move || e.delete_dataset(&id)).await.map_err(Error::other)??;
    ok(json!({"deleted": true}))
}
async fn train_jobs(State(s): State<AppState>) -> ApiResult<Vec<aiw_core::api::TrainJob>> {
    ok(s.engine.train_jobs()?)
}
async fn start_train_job(State(s): State<AppState>, Json(req): Json<aiw_core::api::TrainJobRequest>) -> ApiResult<aiw_core::api::TrainJob> {
    ok(s.engine.start_train_job(req).await?)
}
async fn train_job(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult<aiw_core::api::TrainJob> {
    ok(s.engine.train_job(&id)?)
}
#[derive(Deserialize)]
struct LogQuery {
    lines: Option<usize>,
}
async fn train_job_log(State(s): State<AppState>, Path(id): Path<String>, Query(q): Query<LogQuery>) -> ApiResult<Value> {
    let lines = q.lines.unwrap_or(aiw_engine::train_jobs::DEFAULT_LOG_LINES).clamp(1, 5000);
    ok(json!({"lines": s.engine.train_job_log(&id, lines)?}))
}
async fn cancel_train_job(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult<aiw_core::api::TrainJob> {
    ok(s.engine.cancel_train_job(&id)?)
}
async fn adapters(State(s): State<AppState>) -> ApiResult<Vec<aiw_core::api::AdapterInfo>> {
    ok(s.engine.adapters()?)
}
async fn adapter(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult<aiw_core::api::AdapterInfo> {
    ok(s.engine.adapter(&id)?)
}
async fn delete_adapter(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult<Value> {
    s.engine.delete_adapter(&id)?;
    ok(json!({"deleted": true}))
}
async fn tools(State(s): State<AppState>) -> ApiResult<Vec<ToolInfo>> {
    ok(s.engine.tools())
}
#[derive(Deserialize)]
struct ToolToggle {
    enabled: bool,
}
async fn set_tool(State(s): State<AppState>, Path(name): Path<String>, Json(b): Json<ToolToggle>) -> ApiResult<Value> {
    s.engine.set_tool_enabled(&name, b.enabled)?;
    ok(json!({}))
}
async fn mcp_servers(State(s): State<AppState>) -> ApiResult<Vec<McpServerInfo>> {
    ok(s.engine.mcp_servers())
}
async fn save_mcp(State(s): State<AppState>, Json(c): Json<McpServerConfig>) -> ApiResult<McpServerInfo> {
    ok(s.engine.save_mcp_server(c).await?)
}
async fn remove_mcp(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult<Value> {
    s.engine.remove_mcp_server(&id).await?;
    ok(json!({}))
}
async fn approve_mcp(State(s): State<AppState>, Path(id): Path<String>, Json(b): Json<McpApproveRequest>) -> ApiResult<McpServerInfo> {
    ok(s.engine.approve_mcp_server(&id, &b.hash).await?)
}
async fn reconnect_mcp(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult<McpServerInfo> {
    ok(s.engine.reconnect_mcp_server(&id).await?)
}
/// Where the browser reaches this engine, for the OAuth redirect address: the `Host` the UI used when
/// it is a local name, else the default local address (in-process shell).
fn oauth_base(req: &Request) -> String {
    let host = req.headers().get("host").and_then(|h| h.to_str().ok()).unwrap_or("");
    if security::is_loopback_host(host) {
        format!("http://{host}")
    } else {
        "http://127.0.0.1:7777".into()
    }
}
async fn mcp_oauth_start(State(s): State<AppState>, Path(id): Path<String>, req: Request) -> ApiResult<McpOAuthStart> {
    ok(s.engine.mcp_oauth_start(&id, &oauth_base(&req)).await?)
}
async fn mcp_oauth_signout(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult<Value> {
    s.engine.mcp_oauth_signout(&id).await?;
    ok(json!({}))
}
fn oauth_page(ok: bool, locale: Locale, text: &str) -> Response {
    let esc = text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    let title = match (ok, locale) {
        (true, Locale::En) => "Sign-in complete",
        (false, Locale::En) => "Sign-in failed",
        (true, Locale::It) => "Accesso completato",
        (false, Locale::It) => "Accesso non riuscito",
    };
    let lang = locale.as_str();
    let status = if ok { StatusCode::OK } else { StatusCode::BAD_REQUEST };
    (
        status,
        [("content-type", "text/html; charset=utf-8")],
        format!(
            "<!doctype html><html lang=\"{lang}\"><meta charset=utf-8><title>{title}</title><body style=\"font-family:sans-serif;margin:3rem\"><h1>{title}</h1><p>{esc}</p></body></html>"
        ),
    )
        .into_response()
}
/// `GET /api/mcp/oauth/callback?code=…&state=…`: the return from the authorization server. It needs no API
/// token (a browser redirect cannot carry one) so it is strictly validated: only from this machine, and only
/// with a `state` this engine issued a moment ago, used once.
async fn mcp_oauth_callback(State(s): State<AppState>, req: Request) -> Response {
    let accept_lang = req.headers().get(axum::http::header::ACCEPT_LANGUAGE).and_then(|v| v.to_str().ok());
    let locale = req.extensions().get::<Locale>().copied().unwrap_or_else(|| s.engine.resolve_locale(accept_lang));
    if !is_local(&req) {
        let msg = match locale {
            Locale::En => "Sign-in callback is only accepted from this device.",
            Locale::It => "Il ritorno dall'accesso è accettato solo da questo dispositivo.",
        };
        return oauth_page(false, locale, msg);
    }
    let query: std::collections::HashMap<String, String> =
        reqwest::Url::parse(&format!("http://local{}", req.uri())).map(|u| u.query_pairs().into_owned().collect()).unwrap_or_default();
    match s
        .engine
        .mcp_oauth_callback(
            query.get("state").map(String::as_str),
            query.get("code").map(String::as_str),
            query.get("error").map(String::as_str),
        )
        .await
    {
        Ok(name) => {
            let msg = match locale {
                Locale::En => format!("You have signed in to server {name}. You can close this tab and return to AI Workspace."),
                Locale::It => format!("Hai effettuato l'accesso al server {name}. Puoi chiudere questa scheda e tornare ad AI Workspace."),
            };
            oauth_page(true, locale, &msg)
        }
        Err(e) => oauth_page(false, locale, &e.to_string()),
    }
}
async fn mcp_prompts(State(s): State<AppState>) -> ApiResult<Vec<McpPromptInfo>> {
    ok(s.engine.mcp_prompts().await)
}
async fn mcp_prompt_get(State(s): State<AppState>, Json(b): Json<McpPromptGetRequest>) -> ApiResult<McpPromptResult> {
    ok(s.engine.mcp_prompt_get(b).await?)
}
async fn mcp_elicitations(State(s): State<AppState>) -> ApiResult<Vec<McpElicitation>> {
    ok(s.engine.mcp_elicitations())
}
async fn respond_mcp_elicitation(
    State(s): State<AppState>,
    Path(id): Path<String>,
    Json(b): Json<McpElicitationAnswer>,
) -> ApiResult<Value> {
    s.engine.respond_mcp_elicitation(&id, b)?;
    ok(json!({}))
}
async fn config(State(s): State<AppState>, RequestLocale(locale): RequestLocale) -> ApiResult<ConfigView> {
    ok(s.engine.config_for(locale))
}
#[derive(Deserialize)]
struct SetConfig {
    layer: String,
    key: String,
    value: Value,
}
async fn set_config(State(s): State<AppState>, RequestLocale(locale): RequestLocale, Json(b): Json<SetConfig>) -> ApiResult<ConfigView> {
    ok(s.engine.set_config_for(&b.layer, &b.key, b.value, locale)?)
}
async fn audit(State(s): State<AppState>) -> ApiResult<Vec<AuditEntry>> {
    ok(s.engine.audit())
}

/// Dispatches one request through the router without a socket (used by the Tauri shell).
pub async fn dispatch(app: Router, method: &str, path: &str, body: Option<Value>) -> (u16, Value) {
    dispatch_with_locale(app, method, path, body, None).await
}

/// Like [`dispatch`], forwarding an optional `Accept-Language` header.
pub async fn dispatch_with_locale(
    app: Router,
    method: &str,
    path: &str,
    body: Option<Value>,
    accept_language: Option<&str>,
) -> (u16, Value) {
    use tower::ServiceExt;
    let mut builder = axum::http::Request::builder().method(method).uri(path);
    if let Some(lang) = accept_language.filter(|s| !s.trim().is_empty()) {
        builder = builder.header(axum::http::header::ACCEPT_LANGUAGE, lang);
    }
    let body = match body {
        Some(v) if !v.is_null() => {
            builder = builder.header("content-type", "application/json");
            Body::from(serde_json::to_vec(&v).unwrap_or_default())
        }
        _ => Body::empty(),
    };
    let req = match builder.body(body) {
        Ok(r) => r,
        Err(e) => return (400, json!({"error": e.to_string()})),
    };
    let Ok(res) = app.oneshot(req).await;
    let status = res.status().as_u16();
    let bytes = axum::body::to_bytes(res.into_body(), 64 << 20).await.unwrap_or_default();
    let v = serde_json::from_slice(&bytes).unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&bytes).into_owned()));
    (status, v)
}

/// Binds and serves until the process stops. LAN exposure follows `server.lan`; when the listener is
/// reachable beyond this computer, `server.tls` decides whether it speaks TLS (see [`tls`]). A TLS
/// setting that cannot be honoured (missing or wrong files) stops the start: the listener never
/// falls back to plain HTTP by itself.
pub async fn serve(engine: Engine, port: u16, lan: bool, ui_dir: Option<PathBuf>) -> std::io::Result<()> {
    let host = if lan { "0.0.0.0" } else { "127.0.0.1" };
    let listener = tokio::net::TcpListener::bind((host, port)).await?;
    let port = listener.local_addr()?.port();
    let material = if lan {
        match engine.tls_material() {
            Ok(m) => m,
            Err(e) => {
                engine.tls_listener_failed(lan, port, e.to_string());
                return Err(std::io::Error::other(format!("TLS non disponibile: {e}")));
            }
        }
    } else {
        if engine.tls_mode() != aiw_engine::tls::TlsMode::Off {
            tracing::info!("server.tls ha effetto solo con l'accesso dalla LAN (server.lan): il server resta su 127.0.0.1 in HTTP");
        }
        None
    };
    let tls_config = match &material {
        Some(m) => match aiw_engine::tls::server_config(m) {
            Ok(c) => Some(std::sync::Arc::new(c)),
            Err(e) => {
                engine.tls_listener_failed(lan, port, e.to_string());
                return Err(std::io::Error::other(format!("TLS non disponibile: {e}")));
            }
        },
        None => None,
    };
    let _ = LISTENER.set((port, lan));
    engine.tls_listener_started(lan, port, material.as_ref());
    engine.set_local_url(format!("http://127.0.0.1:{port}"));
    let scheme = if tls_config.is_some() { "https" } else { "http" };
    tracing::info!("AI Workspace Local in ascolto su {scheme}://{host}:{port} (LAN: {lan}, TLS: {})", tls_config.is_some());
    if lan && tls_config.is_none() {
        tracing::warn!(
            "l'API è raggiungibile dalla rete in HTTP in chiaro: il token e i dati viaggiano senza cifratura. Attiva server.tls"
        );
    }
    if lan {
        mesh::start(&engine, port, tls_config.is_some());
    }
    let app = router(engine, ui_dir);
    match tls_config {
        Some(cfg) => tls::serve(listener, app, cfg).await,
        None => axum::serve(listener, app.into_make_service_with_connect_info::<SocketAddr>()).await,
    }
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_agents;
#[cfg(test)]
mod tests_assistant;
#[cfg(test)]
mod tests_backup;
#[cfg(test)]
mod tests_browser;
#[cfg(test)]
mod tests_channels;
#[cfg(test)]
mod tests_chat_io;
#[cfg(test)]
mod tests_compare;
#[cfg(test)]
mod tests_errors;
#[cfg(test)]
mod tests_eval;
#[cfg(test)]
mod tests_gateway_logs;
#[cfg(test)]
mod tests_harness;
#[cfg(test)]
mod tests_harness_store;
#[cfg(test)]
mod tests_interaction;
#[cfg(test)]
mod tests_kb;
#[cfg(test)]
mod tests_learning;
#[cfg(test)]
mod tests_mcp;
#[cfg(test)]
mod tests_memory;
#[cfg(test)]
mod tests_models;
#[cfg(test)]
mod tests_optimize;
#[cfg(test)]
mod tests_proactive;
#[cfg(test)]
mod tests_prompts;
#[cfg(test)]
mod tests_queue;
#[cfg(test)]
mod tests_recommend;
#[cfg(test)]
mod tests_remote;
#[cfg(test)]
mod tests_responses;
#[cfg(test)]
mod tests_security;
#[cfg(test)]
mod tests_tasks;
#[cfg(test)]
mod tests_temporary;
#[cfg(test)]
mod tests_threads;
#[cfg(test)]
mod tests_tls;
#[cfg(test)]
mod tests_tokens;
#[cfg(test)]
mod tests_traces;
#[cfg(test)]
mod tests_train;
#[cfg(test)]
mod tests_workspace_events;
