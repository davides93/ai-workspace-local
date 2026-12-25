//! A backend that falls back to another one when the first fails before producing output.
//!
//! One mechanism for two cases: a platform system model (Apple Foundation Models) that is not
//! ready or errors on the first request continues on a local model, and a run whose runtime was
//! chosen by the router (`runtime_id: "auto"`) moves on to the next candidate when the chosen one
//! fails with a load error. Never once the first event of the stream has been seen: a reply that
//! has started is not restarted on another model.

use crate::types::{ChatBackend, ChatDelta, ChatRequest, DeltaStream};
use aiw_core::Result;
use async_trait::async_trait;
use futures::future::BoxFuture;
use futures::StreamExt;
use std::sync::{Arc, Mutex, RwLock, Weak};
use tokio_util::sync::CancellationToken;

/// Why a fallback is asked for.
#[derive(Debug, Clone)]
pub struct FallbackAttempt {
    /// 1 for the first fallback.
    pub attempt: usize,
    /// The error of the backend that just failed.
    pub error: String,
}

/// Where the request goes instead.
#[derive(Clone)]
pub struct Fallback {
    pub backend: Arc<dyn ChatBackend>,
    /// Model to send to it.
    pub model: String,
    /// Text put in front of the reply to tell the person what happened (`None`: the caller tells
    /// it some other way, e.g. a run event).
    pub prefix: Option<String>,
    /// True when retrying the same runtime with reduced resources (e.g. lower `gpu_layers` or
    /// context) rather than switching to a different candidate runtime.
    pub in_place: bool,
    /// Optional callback invoked once this fallback backend succeeds (produces its first event
    /// or closes cleanly).
    pub on_success: Option<Arc<dyn Fn() + Send + Sync>>,
}

/// Chooses the backend (and the model to send to it) used when the primary one fails; `None` ends
/// the attempts and the original error is returned.
pub type FallbackResolver = Arc<dyn Fn(FallbackAttempt) -> BoxFuture<'static, Option<Fallback>> + Send + Sync>;

/// What a lease of a [`FallbackBackend`] holds: the lease of whichever backend is active.
type Hold = Mutex<Option<crate::types::Lease>>;

struct ActiveBackend {
    backend: Arc<dyn ChatBackend>,
    /// Model override chosen by a successful fallback switch (`None` while still on primary).
    model: Option<String>,
    /// Leases still out: a switch moves them to the new backend. Weak, so that dropping a lease
    /// releases the backend at once.
    holds: Vec<Weak<Hold>>,
}

pub struct FallbackBackend {
    active: RwLock<ActiveBackend>,
    resolver: FallbackResolver,
    max_fallbacks: usize,
    max_in_place_retries: usize,
}

impl FallbackBackend {
    pub fn new(primary: Arc<dyn ChatBackend>, resolver: FallbackResolver) -> Self {
        let active = RwLock::new(ActiveBackend { backend: primary, model: None, holds: Vec::new() });
        Self { active, resolver, max_fallbacks: 1, max_in_place_retries: 0 }
    }

    /// Most cross-runtime fallbacks for one request (default 1).
    pub fn with_max_fallbacks(mut self, n: usize) -> Self {
        self.max_fallbacks = n;
        self
    }

    /// Most in-place retries (e.g. OOM step-down on the same runtime) per candidate (default 0).
    pub fn with_max_in_place_retries(mut self, n: usize) -> Self {
        self.max_in_place_retries = n;
        self
    }

    fn current_backend(&self) -> (Arc<dyn ChatBackend>, Option<String>) {
        let guard = self.active.read().unwrap();
        (guard.backend.clone(), guard.model.clone())
    }

    /// Makes `backend` the one that serves from now on, leases already handed out included.
    fn switch_to(&self, backend: Arc<dyn ChatBackend>, model: String) {
        let mut active = self.active.write().unwrap();
        active.holds.retain(|hold| match hold.upgrade() {
            Some(hold) => {
                *hold.lock().unwrap() = backend.lease();
                true
            }
            None => false,
        });
        active.backend = backend;
        active.model = Some(model);
    }
}

/// The stream of `backend` once its first event has arrived, or the error that came instead.
async fn first_event(
    backend: &Arc<dyn ChatBackend>,
    req: ChatRequest,
    cancel: CancellationToken,
) -> std::result::Result<Option<DeltaStream>, aiw_core::Error> {
    let mut stream = backend.chat(req, cancel).await?;
    match stream.next().await {
        Some(Ok(first)) => Ok(Some(futures::stream::once(async move { Ok(first) }).chain(stream).boxed())),
        Some(Err(e)) => Err(e),
        // Closed without a single event: nothing to show, let the caller see it.
        None => Ok(None),
    }
}

#[async_trait]
impl ChatBackend for FallbackBackend {
    /// Always `Some`: a run takes its lease before the request that may switch backends.
    fn lease(&self) -> Option<crate::types::Lease> {
        let mut active = self.active.write().unwrap();
        let hold = Arc::new(Hold::new(active.backend.lease()));
        active.holds.retain(|h| h.strong_count() > 0);
        active.holds.push(Arc::downgrade(&hold));
        Some(Box::new(hold))
    }

    async fn list_models(&self) -> Result<Vec<String>> {
        let (backend, _) = self.current_backend();
        backend.list_models().await
    }

    async fn embed(&self, model: &str, texts: &[String]) -> Result<Vec<Vec<f32>>> {
        let (backend, _) = self.current_backend();
        backend.embed(model, texts).await
    }

    async fn chat(&self, req: ChatRequest, cancel: CancellationToken) -> Result<DeltaStream> {
        let (mut backend, override_model) = self.current_backend();
        let mut current = req;
        if let Some(model) = override_model {
            current.model = model;
        }
        let mut prefix: Option<String> = None;
        let mut on_success: Option<Arc<dyn Fn() + Send + Sync>> = None;
        let mut first_error: Option<aiw_core::Error> = None;
        let mut fallbacks_used = 0usize;
        let mut in_place_used = 0usize;
        let mut switched = false;
        loop {
            if cancel.is_cancelled() {
                return Err(first_error.unwrap_or(aiw_core::Error::Cancelled));
            }
            let error = match first_event(&backend, current.clone(), cancel.clone()).await {
                Ok(Some(stream)) => {
                    if switched {
                        self.switch_to(backend.clone(), current.model.clone());
                    }
                    if let Some(cb) = on_success.take() {
                        cb();
                    }
                    return Ok(match prefix {
                        Some(note) => futures::stream::once(async move { Ok(ChatDelta::Text(note)) }).chain(stream).boxed(),
                        None => stream,
                    });
                }
                Ok(None) => {
                    if switched {
                        self.switch_to(backend.clone(), current.model.clone());
                    }
                    if let Some(cb) = on_success.take() {
                        cb();
                    }
                    return Ok(futures::stream::empty().boxed());
                }
                Err(e) => e,
            };
            if cancel.is_cancelled() {
                return Err(first_error.unwrap_or(error));
            }
            let message = error.to_string();
            let first = first_error.get_or_insert(error);
            if fallbacks_used >= self.max_fallbacks && in_place_used >= self.max_in_place_retries {
                break;
            }
            let attempt = fallbacks_used + in_place_used + 1;
            let Some(next) = (self.resolver)(FallbackAttempt { attempt, error: message.clone() }).await else { break };
            if cancel.is_cancelled() {
                return Err(first_error.unwrap_or(aiw_core::Error::Cancelled));
            }
            if next.in_place {
                if in_place_used >= self.max_in_place_retries {
                    break;
                }
                in_place_used += 1;
                tracing::warn!("backend failed ({message}); retrying in place on model {}", next.model);
            } else {
                if fallbacks_used >= self.max_fallbacks {
                    break;
                }
                fallbacks_used += 1;
                in_place_used = 0;
                tracing::warn!("backend failed ({message}); continuing on model {}", next.model);
            }
            let _ = first;
            switched = true;
            current.model = next.model;
            backend = next.backend;
            prefix = next.prefix;
            on_success = next.on_success;
        }
        Err(first_error.unwrap_or_else(|| aiw_core::Error::Runtime("nessun backend disponibile".into())))
    }

    fn availability(&self) -> std::result::Result<(), String> {
        let (backend, _) = self.current_backend();
        backend.availability()
    }

    fn served_context(&self) -> Option<u32> {
        let (backend, _) = self.current_backend();
        backend.served_context()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scripted::ScriptedBackend;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct Failing;
    #[async_trait]
    impl ChatBackend for Failing {
        async fn list_models(&self) -> Result<Vec<String>> {
            Ok(vec![])
        }
        async fn chat(&self, _: ChatRequest, _: CancellationToken) -> Result<DeltaStream> {
            Err(aiw_core::Error::Runtime("boom".into()))
        }
    }

    async fn collect(b: &FallbackBackend) -> Result<String> {
        let mut s = b.chat(ChatRequest::default(), CancellationToken::new()).await?;
        let mut out = String::new();
        while let Some(d) = s.next().await {
            if let ChatDelta::Text(t) = d? {
                out.push_str(&t);
            }
        }
        Ok(out)
    }

    fn resolver(text: &'static str) -> FallbackResolver {
        Arc::new(move |attempt| {
            Box::pin(async move {
                let b: Arc<dyn ChatBackend> = Arc::new(ScriptedBackend::new(vec![ScriptedBackend::text_turn(text)]));
                Some(Fallback {
                    backend: b,
                    model: "local".to_string(),
                    prefix: Some(format!("[Modello di sistema non disponibile ({}): risposta di un modello locale]\n\n", attempt.error)),
                    in_place: false,
                    on_success: None,
                })
            })
        })
    }

    #[tokio::test]
    async fn falls_back_when_primary_fails() {
        let b = FallbackBackend::new(Arc::new(Failing), resolver("ciao"));
        let out = collect(&b).await.unwrap();
        assert!(out.contains("ciao") && out.contains("boom"));
    }

    #[tokio::test]
    async fn keeps_primary_when_it_works() {
        let p: Arc<dyn ChatBackend> = Arc::new(ScriptedBackend::new(vec![ScriptedBackend::text_turn("primo")]));
        let b = FallbackBackend::new(p, resolver("secondo"));
        assert_eq!(collect(&b).await.unwrap(), "primo");
    }

    #[tokio::test]
    async fn reports_original_error_without_fallback() {
        let r: FallbackResolver = Arc::new(|_| Box::pin(async { None }));
        let b = FallbackBackend::new(Arc::new(Failing), r);
        assert!(collect(&b).await.is_err());
    }

    struct CtxBackend {
        ctx: Option<u32>,
        avail: std::result::Result<(), String>,
        inner: Option<ScriptedBackend>,
    }

    #[async_trait]
    impl ChatBackend for CtxBackend {
        async fn list_models(&self) -> Result<Vec<String>> {
            Ok(vec![])
        }
        async fn chat(&self, req: ChatRequest, cancel: CancellationToken) -> Result<DeltaStream> {
            match &self.inner {
                Some(s) => s.chat(req, cancel).await,
                None => Err(aiw_core::Error::Runtime("out of memory".into())),
            }
        }
        fn availability(&self) -> std::result::Result<(), String> {
            self.avail.clone()
        }
        fn served_context(&self) -> Option<u32> {
            self.ctx
        }
    }

    #[tokio::test]
    async fn fallback_updates_active_served_context_and_availability() {
        let primary = Arc::new(CtxBackend { ctx: Some(16384), avail: Err("primary unavailable".into()), inner: None });
        let backup = Arc::new(CtxBackend {
            ctx: Some(4096),
            avail: Ok(()),
            inner: Some(ScriptedBackend::new(vec![ScriptedBackend::text_turn("primo turno"), ScriptedBackend::text_turn("secondo turno")])),
        });
        let backup_clone = backup.clone();
        let resolver: FallbackResolver = Arc::new(move |_| {
            let b = backup_clone.clone();
            Box::pin(async move { Some(Fallback { backend: b, model: "small".into(), prefix: None, in_place: false, on_success: None }) })
        });
        let fb = FallbackBackend::new(primary, resolver);
        assert_eq!(fb.served_context(), Some(16384));
        assert!(fb.availability().is_err());

        // First turn triggers fallback and updates active backend immediately.
        assert_eq!(collect(&fb).await.unwrap(), "primo turno");
        assert_eq!(fb.served_context(), Some(4096));
        assert!(fb.availability().is_ok());

        // Second turn runs directly on the active fallback backend without re-hitting primary.
        assert_eq!(collect(&fb).await.unwrap(), "secondo turno");
        assert_eq!(fb.served_context(), Some(4096));
    }

    #[tokio::test]
    async fn in_place_retries_do_not_consume_cross_runtime_fallback_budget() {
        let step = Arc::new(AtomicUsize::new(0));
        let success_calls = Arc::new(AtomicUsize::new(0));
        let step_c = step.clone();
        let success_c = success_calls.clone();
        let resolver: FallbackResolver = Arc::new(move |_| {
            let n = step_c.fetch_add(1, Ordering::SeqCst);
            let s = success_c.clone();
            Box::pin(async move {
                if n < 3 {
                    // Three failing in-place step-downs: none should trigger on_success or consume max_fallbacks.
                    let on_success: Arc<dyn Fn() + Send + Sync> = Arc::new(move || {
                        s.fetch_add(1, Ordering::SeqCst);
                    });
                    Some(Fallback {
                        backend: Arc::new(Failing),
                        model: "primary".into(),
                        prefix: None,
                        in_place: true,
                        on_success: Some(on_success),
                    })
                } else {
                    // Fourth retry switches to the backup runtime (consumes 1 cross-runtime fallback).
                    let on_success: Arc<dyn Fn() + Send + Sync> = Arc::new(move || {
                        s.fetch_add(1, Ordering::SeqCst);
                    });
                    Some(Fallback {
                        backend: Arc::new(ScriptedBackend::new(vec![ScriptedBackend::text_turn("backup ok")])),
                        model: "backup".into(),
                        prefix: None,
                        in_place: false,
                        on_success: Some(on_success),
                    })
                }
            })
        });
        let fb = FallbackBackend::new(Arc::new(Failing), resolver).with_max_fallbacks(1).with_max_in_place_retries(5);
        assert_eq!(collect(&fb).await.unwrap(), "backup ok");
        assert_eq!(step.load(Ordering::SeqCst), 4);
        assert_eq!(success_calls.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn in_place_retries_work_when_max_fallbacks_is_zero() {
        let step = Arc::new(AtomicUsize::new(0));
        let success_calls = Arc::new(AtomicUsize::new(0));
        let step_c = step.clone();
        let success_c = success_calls.clone();
        let resolver: FallbackResolver = Arc::new(move |_| {
            let n = step_c.fetch_add(1, Ordering::SeqCst);
            let s = success_c.clone();
            Box::pin(async move {
                let on_success: Arc<dyn Fn() + Send + Sync> = Arc::new(move || {
                    s.fetch_add(1, Ordering::SeqCst);
                });
                let backend: Arc<dyn ChatBackend> = if n == 0 {
                    Arc::new(CtxBackend { ctx: Some(4096), avail: Ok(()), inner: None })
                } else {
                    Arc::new(CtxBackend {
                        ctx: Some(2048),
                        avail: Ok(()),
                        inner: Some(ScriptedBackend::new(vec![ScriptedBackend::text_turn("stepped down")])),
                    })
                };
                Some(Fallback { backend, model: "local".into(), prefix: None, in_place: true, on_success: Some(on_success) })
            })
        });
        let primary = Arc::new(CtxBackend { ctx: Some(8192), avail: Ok(()), inner: None });
        let fb = FallbackBackend::new(primary, resolver).with_max_fallbacks(0).with_max_in_place_retries(4);
        assert_eq!(collect(&fb).await.unwrap(), "stepped down");
        assert_eq!(fb.served_context(), Some(2048));
        assert_eq!(success_calls.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn cancellation_stops_in_place_retries_immediately() {
        let cancel = CancellationToken::new();
        let calls = Arc::new(AtomicUsize::new(0));
        let cancel_c = cancel.clone();
        let calls_c = calls.clone();
        let resolver: FallbackResolver = Arc::new(move |_| {
            calls_c.fetch_add(1, Ordering::SeqCst);
            cancel_c.cancel();
            Box::pin(async move {
                Some(Fallback {
                    backend: Arc::new(ScriptedBackend::new(vec![ScriptedBackend::text_turn("should not run")])),
                    model: "local".into(),
                    prefix: None,
                    in_place: true,
                    on_success: None,
                })
            })
        });
        let fb = FallbackBackend::new(Arc::new(Failing), resolver).with_max_fallbacks(0).with_max_in_place_retries(4);
        let err = fb.chat(ChatRequest::default(), cancel).await.err().expect("cancelled run must fail");
        assert!(err.to_string().contains("boom"), "{err}");
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }
}
