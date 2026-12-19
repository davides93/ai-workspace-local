//! Exportable diagnostics: one JSON document a person can attach to a bug report.
//!
//! **In it**: the version, the operating system and CPU architecture, the hardware as detected, the runtimes found and their
//! state, the settings with every secret masked, the database schema version and how many rows each table has, the checks the
//! app already runs on itself (sandbox, TLS, updates, what fine-tuning can run here), and the last lines of the newest log
//! file when there is one.
//!
//! **Never in it**: the content of chats, documents, memories or mail, and no secret. Settings go through the masking the
//! API already uses (`SECRET_MASK` for every setting the schema marks as secret); on top of that every string of the result,
//! the log lines included, goes through the redactor of the trace export, with the exact values of the secrets this
//! installation stores as the list of things to hide, so a secret that slipped into a path, a log or a URL is masked too.
//! Paths under the home folder are shown as `~` (they would name the person), and so are the computer's and paired devices'
//! names (left out).

use crate::traces::{Redactor, REDACTED};
use crate::Engine;
use aiw_core::api::{McpServerConfig, SECRET_MASK};
use aiw_core::{now_rfc3339, Result};
use serde_json::{json, Value};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Fallback TTL for [`Engine::known_secrets`] cache to pick up config or runtime setting edits.
const SECRETS_CACHE_TTL: Duration = Duration::from_secs(5);

/// All distinct `documents.kind` values inspected by [`Engine::known_secrets`].
const SECRET_DOC_KINDS: [&str; 9] =
    ["mcp", "mcp_oauth", "secret", "peer_token", "model_provider", "remote_agent", "channel", "agent_credential", "workflow"];

pub(crate) struct CachedSecrets {
    pub(crate) doc_revision: u64,
    pub(crate) cached_at: Instant,
    pub(crate) secrets: Arc<Vec<String>>,
}

/// Layout of the document; raised when a field changes meaning.
pub const DIAGNOSTICS_FORMAT: u32 = 1;
/// Lines of the log that are kept.
const LOG_LINES: usize = 200;
/// Only the end of a log file is read: logs can be large.
const LOG_TAIL_BYTES: u64 = 256 * 1024;

fn walk_strings(v: &mut Value, f: &dyn Fn(&str) -> String) {
    match v {
        Value::String(s) => *s = f(s),
        Value::Array(a) => a.iter_mut().for_each(|x| walk_strings(x, f)),
        Value::Object(m) => m.values_mut().for_each(|x| walk_strings(x, f)),
        _ => {}
    }
}

/// The last `max` lines of the newest `*.log` or `*.txt` in `dir`, if any.
fn log_tail(dir: &Path, max: usize) -> Option<(String, Vec<String>)> {
    use std::io::{Read, Seek, SeekFrom};
    let newest = std::fs::read_dir(dir)
        .ok()?
        .filter_map(|e| e.ok())
        .filter(|e| e.path().extension().and_then(|x| x.to_str()).is_some_and(|x| x == "log" || x == "txt"))
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .max_by_key(|(t, _)| *t)?
        .1;
    let mut f = std::fs::File::open(&newest).ok()?;
    let len = f.metadata().ok()?.len();
    f.seek(SeekFrom::Start(len.saturating_sub(LOG_TAIL_BYTES))).ok()?;
    let mut bytes = vec![];
    f.read_to_end(&mut bytes).ok()?;
    let text = String::from_utf8_lossy(&bytes);
    let mut lines: Vec<String> = text.lines().map(String::from).collect();
    if len > LOG_TAIL_BYTES && !lines.is_empty() {
        lines.remove(0); // probably cut in the middle
    }
    let skip = lines.len().saturating_sub(max);
    Some((newest.file_name()?.to_string_lossy().into_owned(), lines.split_off(skip)))
}

/// Masks generic credential patterns (`token=…`, `password: …`, `Bearer`/`Basic …`, credentials in URLs,
/// and known token formats) using `SECRET_MASK`.
pub(crate) fn scrub_line(s: &str) -> String {
    Redactor::apply_patterns(s).replace(REDACTED, SECRET_MASK)
}

impl Engine {
    /// A [`Redactor`] loaded with every secret this installation stores and the consolidated credential patterns.
    pub(crate) fn redactor(&self) -> Redactor {
        Redactor::new(self.known_secrets())
    }

    /// The exact values of the secrets this installation stores: the list the redactor is told to hide.
    ///
    /// Cached on `Inner` keyed by `(Store::doc_revision, 5s TTL)` so warm requests execute zero
    /// SQLite queries and zero disk reads while invalidating immediately on any document write.
    pub(crate) fn known_secrets(&self) -> Vec<String> {
        (*self.known_secrets_arc()).clone()
    }

    pub(crate) fn known_secrets_arc(&self) -> Arc<Vec<String>> {
        let rev = self.0.store.doc_revision();
        {
            let guard = self.0.secrets_cache.lock().unwrap();
            if let Some(entry) = guard.as_ref() {
                if entry.doc_revision == rev && entry.cached_at.elapsed() < SECRETS_CACHE_TTL {
                    return Arc::clone(&entry.secrets);
                }
            }
        }

        let mut out = Vec::new();
        for (kind, doc) in self.0.store.list_docs_by_kinds(&SECRET_DOC_KINDS).unwrap_or_default() {
            match kind.as_str() {
                "mcp" => collect_mcp_secret_values(&doc, &mut out),
                "mcp_oauth" => {
                    crate::mcp_oauth::collect_secret_values_from_doc(&doc, &mut out);
                    collect_secret_strings(&doc, &mut out);
                }
                _ => collect_secret_strings(&doc, &mut out),
            }
        }

        let schema = self.0.config.schema();
        for (k, f) in &schema.properties {
            if f.secret {
                if let Some(s) = self.0.config.get_str(k).filter(|s| !s.is_empty()) {
                    out.push(s);
                }
            }
        }
        // The secret settings of the engines (`api_key`, …): only the fields their manifest marks, as for the app's own settings.
        for m in self.0.runtimes.manifests() {
            let Ok(values) = self.0.runtimes.settings(&m.id) else { continue };
            for k in m.settings.properties.iter().filter(|(_, f)| f.secret).map(|(k, _)| k) {
                if let Some(s) = values.get(k).and_then(Value::as_str).filter(|s| !s.is_empty() && *s != SECRET_MASK) {
                    out.push(s.to_string());
                }
            }
        }
        if !self.0.token.is_empty() {
            out.push(self.0.token.clone());
        }
        out.sort_unstable();
        out.dedup();

        let snapshot = Arc::new(out);
        let mut guard = self.0.secrets_cache.lock().unwrap();
        if guard.as_ref().is_none_or(|existing| existing.doc_revision <= rev) {
            *guard = Some(CachedSecrets { doc_revision: rev, cached_at: Instant::now(), secrets: Arc::clone(&snapshot) });
        }
        snapshot
    }

    /// The diagnostics document. See the module documentation for what is in it and what never is.
    pub async fn diagnostics(&self) -> Result<Value> {
        let doctor = self.train_doctor().await;
        let engine = self.clone();
        tokio::task::spawn_blocking(move || -> Result<Value> {
            let sys = engine.system(false);
            let d = &sys.device;
            let device = json!({
                "os": d.os, "os_version": d.os_version, "arch": d.arch, "form_factor": d.form_factor, "tier": d.tier,
                "cpu": d.cpu, "memory_mb": d.memory_mb, "available_memory_mb": d.available_memory_mb, "accelerators": d.accelerators,
            });
            let runtimes: Vec<Value> = engine
                .runtimes()
                .into_iter()
                .map(|r| {
                    json!({
                        "id": r.id, "kind": r.kind, "status": r.status, "detail": r.status_detail,
                        "loaded_models": r.loaded_models.len(), "accelerators": r.accelerators,
                    })
                })
                .collect();
            let view = engine.config();
            // Settings that name the person's accounts say how many there are, not which.
            let mut effective = view.effective.clone();
            if let Some(v) = effective.get_mut("connectors.mail.imap") {
                *v = json!({ "accounts": v.as_array().map_or(0, |a| a.len()) });
            }
            let tables: serde_json::Map<String, Value> = engine.0.store.table_counts()?.into_iter().map(|(n, c)| (n, json!(c))).collect();
            let tls = engine.tls_status();
            let secrets_at_rest = serde_json::to_value(engine.secrets_at_rest())?;
            let update = engine.update_status();
            let local_models = engine.models().len();
            let logs = log_tail(&engine.0.dirs.logs(), LOG_LINES);

            let mut doc = json!({
                "format": DIAGNOSTICS_FORMAT,
                "generated_at": now_rfc3339(),
                "contents": "Nessun contenuto di chat, documenti, memorie o posta. Segreti mascherati, percorsi della cartella personale come ~.",
                "app": { "version": sys.version, "mode": sys.mode, "uptime_s": sys.uptime_s },
                "system": { "os": std::env::consts::OS, "arch": std::env::consts::ARCH, "device": device },
                "runtimes": runtimes,
                "local_models": local_models,
                "settings": {
                    "effective": effective,
                    "ignored_workspace_keys": view.ignored_workspace_keys,
                    "layers": view.layers.iter().map(|l| json!({"name": l.name, "keys": l.values.keys().collect::<Vec<_>>()})).collect::<Vec<_>>(),
                },
                "database": {
                    "schema_version": engine.0.store.schema_version()?,
                    "expected_schema_version": crate::store::SCHEMA_VERSION,
                    "table_counts": tables,
                },
                "health": {
                    "shell_sandbox": sys.shell_sandbox,
                    "mcp_sandbox": sys.mcp_sandbox,
                    "sandboxed": sys.sandboxed,
                    // Whether the secrets are encrypted on disk, with the counts: never a value.
                    "secrets_at_rest": secrets_at_rest,
                    "tls": { "mode": tls.mode, "active": tls.active, "lan": tls.lan, "port": tls.port, "expires_at": tls.expires_at, "error": tls.error, "names": tls.names.len() },
                    "update": { "current": update.current, "channel": update.channel, "configured": update.configured, "state": update.state, "checked_at": update.checked_at, "error": update.error },
                    "training": { "can_train": doctor.can_train, "advice": doctor.advice },
                },
                "logs": logs.map(|(file, lines)| json!({
                    "file": file,
                    "lines": lines,
                })).unwrap_or(Value::Null),
            });

            // The safety net over the whole document.
            let redactor = engine.redactor();
            let home = dirs::home_dir().map(|h| h.display().to_string()).filter(|h| h.len() > 3);
            walk_strings(&mut doc, &|s| {
                let mut out = redactor.apply(s).replace(REDACTED, SECRET_MASK);
                if let Some(h) = &home {
                    out = out.replace(h.as_str(), "~");
                }
                out
            });
            Ok(doc)
        })
        .await
        .map_err(aiw_core::Error::other)?
    }
}

/// Every string of a stored document under a key that names a secret (and every value of a `secrets` map).
fn collect_secret_strings(v: &Value, out: &mut Vec<String>) {
    match v {
        Value::Object(m) => {
            for (k, x) in m {
                match x {
                    Value::String(s) if !s.is_empty() && (k == "value" || crate::secrets::is_secret_name(k)) => out.push(s.clone()),
                    Value::Object(inner) if k == "secrets" => {
                        out.extend(inner.values().filter_map(|y| y.as_str().filter(|s| !s.is_empty()).map(String::from)))
                    }
                    _ => collect_secret_strings(x, out),
                }
            }
        }
        Value::Array(a) => a.iter().for_each(|x| collect_secret_strings(x, out)),
        _ => {}
    }
}

/// Extracts secret headers/env values and URL credentials from a single `mcp` document.
fn collect_mcp_secret_values(doc: &Value, out: &mut Vec<String>) {
    let Ok(cfg) = serde_json::from_value::<McpServerConfig>(doc.clone()) else {
        return;
    };
    for map in [cfg.headers.as_ref(), cfg.env.as_ref()].into_iter().flatten() {
        for (k, v) in map {
            if crate::secrets::is_secret_name(k) {
                if let Some(s) = v.as_str() {
                    out.push(s.to_string());
                    // `Authorization: Bearer xyz` is quoted by the model without the scheme.
                    if let Some((_, token)) = s.split_once(' ') {
                        out.push(token.to_string());
                    }
                }
            }
        }
    }
    if let Some(u) = cfg.url {
        out.extend(url_credentials(&u));
    }
}

/// The password and user of a `scheme://user:password@host` URL.
fn url_credentials(u: &str) -> Vec<String> {
    let Some(rest) = u.split_once("://").map(|x| x.1) else { return vec![] };
    let Some(auth) = rest.split('/').next().and_then(|a| a.rsplit_once('@')).map(|x| x.0) else { return vec![] };
    auth.split(':').filter(|p| p.len() >= 6).map(String::from).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::EngineOptions;

    #[tokio::test]
    async fn known_secrets_batches_queries_caches_warm_turns_and_invalidates_on_doc_write() {
        let dir = tempfile::tempdir().unwrap();
        let ws = tempfile::tempdir().unwrap();
        let engine = Engine::new(EngineOptions {
            data_dir: Some(dir.path().to_path_buf()),
            workspace_root: Some(ws.path().to_path_buf()),
            offline: true,
            no_tasks: true,
            ..Default::default()
        })
        .await
        .unwrap();

        // Seed multiple secret-bearing document kinds including mcp and mcp_oauth.
        engine
            .0
            .store
            .put_doc(
                "mcp",
                "srv1",
                &json!({
                    "id": "srv1",
                    "name": "Test MCP",
                    "transport": "http",
                    "url": "https://mcpuser:mcppassword123@mcp.example.com/rpc",
                    "headers": { "Authorization": "Bearer mcp-header-secret-token" },
                    "env": { "API_KEY": "mcp-env-secret-value" }
                }),
            )
            .unwrap();
        engine
            .0
            .store
            .put_doc(
                "mcp_oauth",
                "srv1",
                &json!({
                    "client_id": "cid-1",
                    "client_secret": "oauth-client-secret-123",
                    "redirect_uri": "http://127.0.0.1:7777/api/mcp/oauth/callback",
                    "issuer": "https://auth.example.com",
                    "token_endpoint": "https://auth.example.com/token",
                    "resource": "https://mcp.example.com/rpc",
                    "access_token": "oauth-access-token-abc123",
                    "refresh_token": "oauth-refresh-token-xyz789"
                }),
            )
            .unwrap();
        engine.0.store.put_doc("secret", "initial", &json!({ "value": "vault-initial-secret-42" })).unwrap();

        // Remove the on-disk token file to verify `known_secrets` reads `self.0.token` from memory.
        let _ = std::fs::remove_file(engine.0.dirs.root.join("token"));

        // Clear cache and reset query counter to measure cold + warm turns.
        *engine.0.secrets_cache.lock().unwrap() = None;
        engine.0.store.reset_query_count();

        // Cold call: must run exactly 1 batched SQLite query (not 10).
        let cold = engine.known_secrets();
        assert_eq!(engine.0.store.query_count(), 1, "cold known_secrets must execute a single batched SQLite query");
        for expected in [
            engine.0.token.as_str(),
            "vault-initial-secret-42",
            "Bearer mcp-header-secret-token",
            "mcp-header-secret-token",
            "mcp-env-secret-value",
            "mcppassword123",
            "oauth-client-secret-123",
            "oauth-access-token-abc123",
            "oauth-refresh-token-xyz789",
        ] {
            assert!(cold.iter().any(|s| s == expected), "missing expected secret `{expected}` in {cold:?}");
        }

        // Verify deduplication.
        let mut deduped = cold.clone();
        deduped.sort_unstable();
        deduped.dedup();
        assert_eq!(cold.len(), deduped.len(), "known_secrets must be deduplicated");

        // 30 warm turns: must execute 0 additional SQLite queries.
        for _ in 0..30 {
            let warm = engine.known_secrets();
            assert_eq!(warm, cold);
        }
        assert_eq!(engine.0.store.query_count(), 1, "warm turns must execute zero SQLite queries");

        // Immediate invalidation on Store::put_doc.
        engine.0.store.put_doc("secret", "rotated", &json!({ "value": "rotated-secret-9999" })).unwrap();
        let after_put = engine.known_secrets();
        assert!(after_put.iter().any(|s| s == "rotated-secret-9999"), "put_doc must invalidate cache immediately");
        assert_eq!(engine.0.store.query_count(), 2, "only 1 batched query after invalidation");

        // Immediate invalidation on Store::delete_doc.
        assert!(engine.0.store.delete_doc("secret", "rotated").unwrap());
        let after_del = engine.known_secrets();
        assert!(!after_del.iter().any(|s| s == "rotated-secret-9999"), "delete_doc must invalidate cache immediately");
        assert_eq!(engine.0.store.query_count(), 3, "only 1 batched query after delete invalidation");
    }
}
