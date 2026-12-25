//! Tauri 2 shell for every platform (ADR 0001). The engine runs in-process; the UI talks to it
//! through `aiw_request`, dispatched by the same axum router used by `aiw serve` (ADR 0002), and
//! receives AG-UI run events as `aiw://run-event` Tauri events.

use aiw_engine::{Engine, EngineOptions};
use serde_json::{json, Value};
use std::sync::Arc;
mod background;
#[cfg(desktop)]
mod desktop;

use tauri::{Emitter, Manager, RunEvent};

#[cfg(all(feature = "mas", feature = "computer-use"))]
compile_error!("`mas` (App Sandbox) cannot be combined with `computer-use`: the sandbox forbids synthetic input and screen control");

struct Shell {
    engine: Engine,
    router: aiw_server::AxumRouter,
}

#[tauri::command]
async fn aiw_request(
    state: tauri::State<'_, Shell>,
    method: String,
    path: String,
    body: Option<Value>,
    locale: Option<String>,
) -> Result<Value, String> {
    let (status, body) = aiw_server::dispatch_with_locale(state.router.clone(), &method, &path, body, locale.as_deref()).await;
    Ok(json!({ "status": status, "body": body }))
}

#[tauri::command]
fn aiw_run_events(state: tauri::State<'_, Shell>, run_id: String, after: Option<u64>) -> Vec<Value> {
    let from_seq = after.map_or(0, |a| a.saturating_add(1));
    let (events, _) = state.engine.run_events_from(&run_id, from_seq);
    events.into_iter().map(|e| json!({ "seq": e.seq, "event": e.event })).collect()
}

/// The "browser" button of the chat: shows the native browser again (mobile and Mac App Store), on the
/// page it has. `false` when this device has no in-app browser.
#[tauri::command]
async fn aiw_browser_show(state: tauri::State<'_, Shell>) -> Result<bool, String> {
    state.engine.browser().show_webview().await.map_err(|e| e.to_string())
}

/// The folders of the computer the person handed to the agents: opens the macOS panel and adds what is chosen
/// (Mac App Store build). Only this command and `aiw_folders_remove` change the list: no route of the API, setting,
/// tool or model reaches them, so the agents cannot widen their own access. Every call is the person's click.
#[tauri::command]
async fn aiw_folders_add(state: tauri::State<'_, Shell>, message: String, prompt: String) -> Result<Value, String> {
    let engine = state.engine.clone();
    let added = tauri::async_runtime::spawn_blocking(move || engine.add_folders(&message, &prompt))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())?;
    serde_json::to_value(added).map_err(|e| e.to_string())
}

/// Takes a folder off the list and gives up its permission.
#[tauri::command]
fn aiw_folders_remove(state: tauri::State<'_, Shell>, id: String) -> Result<Value, String> {
    let info = state.engine.remove_folder(&id).map_err(|e| e.to_string())?;
    serde_json::to_value(info).map_err(|e| e.to_string())
}

/// Where the agents work on a phone and in the sandboxed Mac App Store build: inside the app's own container.
#[cfg(mobile)]
pub(crate) fn mobile_workspace(app: &tauri::AppHandle<tauri::Wry>, data_dir: &std::path::Path) -> std::path::PathBuf {
    app.path().document_dir().unwrap_or_else(|_| data_dir.join("workspace")).join("AIW-Workspace")
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let filter = aiw_core::QUIET_LOG_TARGETS
        .iter()
        .fold(tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()), |f, d| {
            f.add_directive(d.parse().expect("a valid log directive"))
        });
    let _ = tracing_subscriber::fmt().with_env_filter(filter).try_init();
    let builder = tauri::Builder::default();
    // Registered first, as the plugin requires: a second launch focuses the window that is already
    // there (possibly hidden in the tray). macOS opens one instance per app by itself.
    #[cfg(any(target_os = "windows", target_os = "linux"))]
    let builder = builder.plugin(tauri_plugin_single_instance::init(|app, _argv, _cwd| desktop::show_main(app)));
    #[cfg(desktop)]
    let builder = builder.plugin(tauri_plugin_notification::init());
    // Start at login, minimised to the tray. Not in the Mac App Store build (App Sandbox).
    #[cfg(all(desktop, not(feature = "mas")))]
    let builder = builder
        .plugin(tauri_plugin_autostart::init(tauri_plugin_autostart::MacosLauncher::LaunchAgent, Some(vec![desktop::MINIMIZED_ARG])));
    #[cfg(desktop)]
    let builder = builder.on_window_event(desktop::on_window_event);
    let app = builder
        .plugin(tauri_plugin_aiw_native::init())
        .setup(|app| {
            let data_dir = app.path().app_data_dir()?;
            // Mac App Store build: App Sandbox, no external programs (see the `mas` feature).
            let sandboxed = cfg!(feature = "mas");
            // Desktop: agents work in ~/AIW-Workspace by default (changeable in Settings); mobile and the
            // sandboxed Mac App Store build: inside the app's own container.
            #[cfg(mobile)]
            let workspace_root = Some(mobile_workspace(app.handle(), &data_dir));
            #[cfg(not(mobile))]
            let workspace_root = if sandboxed {
                Some(app.path().document_dir().unwrap_or_else(|_| data_dir.join("workspace")).join("AIW-Workspace"))
            } else {
                None
            };
            let engine = tauri::async_runtime::block_on(Engine::new(EngineOptions {
                data_dir: Some(data_dir),
                workspace_root,
                mode: "embedded".into(),
                sandboxed,
                // The key of the secrets at rest lives in the system keychain. Not in the Mac App Store build: the keychain
                // under the App Sandbox (entitlements, access groups) was never tried, so there the secrets stay as they are
                // and the state says so. On a phone `Keychain::System` itself answers "not used" (no store is built there).
                keychain: if sandboxed {
                    aiw_engine::vault::Keychain::Without(
                        "la versione dell'App Store (sandbox) non usa il portachiavi: non è mai stato provato".into(),
                    )
                } else {
                    aiw_engine::vault::Keychain::System
                },
                ..Default::default()
            }))
            .map_err(|e| Box::<dyn std::error::Error>::from(e.to_string()))?;
            // Mac App Store build: the folders the person handed to the agents (security-scoped bookmarks) are reopened
            // before anything can start a run, the channels included: a Telegram message at launch finds them.
            #[cfg(all(target_os = "macos", feature = "mas"))]
            engine.set_folder_bridge(Arc::new(tauri_plugin_aiw_native::macos_folders::MacFolders::new()));
            // Telegram, Slack and email channels that the person turned on (on a phone they stay off unless the app is
            // in the foreground: see `Engine::set_channels_foreground`).
            // (inside the runtime: the connectors are tasks)
            tauri::async_runtime::block_on(async { engine.channels_start() });

            // Platform-native models (Apple Foundation Models, Gemini Nano, LiteRT-LM) become runtimes.
            let native = app.state::<tauri_plugin_aiw_native::NativeLlm<tauri::Wry>>();
            match native.availability() {
                Ok(list) => {
                    for rt in list.iter().filter(|r| !r.available) {
                        tracing::info!("native runtime {} not available: {}", rt.id, rt.detail.as_deref().unwrap_or("-"));
                    }
                    for rt in list.into_iter().filter(|r| r.available) {
                        let bridge: Arc<dyn tauri_plugin_aiw_native::NativeGenerate> = Arc::new(NativeHandle(app.handle().clone()));
                        let backend =
                            Arc::new(tauri_plugin_aiw_native::NativeBackend::new(rt.id.clone(), bridge).with_context(rt.context_tokens));
                        if rt.id == "apple-fm" {
                            // Not ready / refused / failing: continue on a downloaded local model.
                            engine.register_system_runtime(&rt.id, backend);
                        } else {
                            engine.register_native_runtime(&rt.id, backend);
                        }
                    }
                }
                Err(e) => tracing::warn!("native runtimes unavailable: {e}"),
            }

            // iOS / iPadOS: dictation and voice mode use the system speech recognizer (no whisper.cpp there).
            #[cfg(target_os = "ios")]
            engine.register_native_stt(Arc::new(NativeSpeech(app.handle().clone())));

            // App Sandbox cannot launch/control Chrome. Use an isolated native WebView, as on mobile.
            #[cfg(any(mobile, all(target_os = "macos", feature = "mas")))]
            engine.browser().set_webview(Arc::new(WebViewHandle(app.handle().clone())));

            // Forward the run-event bus to the webview.
            let handle = app.handle().clone();
            let mut rx = engine.subscribe();
            tauri::async_runtime::spawn(async move {
                loop {
                    match rx.recv().await {
                        Ok(m) => {
                            let _ = handle.emit("aiw://run-event", &m);
                        }
                        Err(tokio::sync::broadcast::error::RecvError::Lagged(n)) => tracing::warn!("UI lagged {n} events"),
                        Err(_) => break,
                    }
                }
            });

            // Forward workspace invalidation events to the webview.
            let handle = app.handle().clone();
            let mut ws_rx = engine.subscribe_workspace();
            tauri::async_runtime::spawn(async move {
                loop {
                    match ws_rx.recv().await {
                        Ok(ev) => {
                            let _ = handle.emit("aiw://workspace-event", &ev);
                        }
                        Err(tokio::sync::broadcast::error::RecvError::Lagged(n)) => {
                            tracing::warn!("UI lagged {n} workspace events");
                            let ts =
                                std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_millis() as u64;
                            let _ = handle.emit("aiw://workspace-event", serde_json::json!({ "topic": "*", "ts": ts }));
                        }
                        Err(_) => break,
                    }
                }
            });

            // Optional LAN/browser access (Settings → "Accesso dalla LAN").
            let cfg = engine.config().effective;
            if cfg.get("server.lan").and_then(|v| v.as_bool()).unwrap_or(false) {
                let port = cfg.get("server.port").and_then(|v| v.as_u64()).unwrap_or(7777) as u16;
                let e2 = engine.clone();
                let ui = app.path().resource_dir().ok().map(|d| d.join("ui"));
                tauri::async_runtime::spawn(async move {
                    if let Err(err) = aiw_server::serve(e2, port, true, ui).await {
                        tracing::warn!("LAN server not started: {err}");
                    }
                });
            }

            let router = aiw_server::router(engine.clone(), None);
            #[cfg(desktop)]
            desktop::setup(app, &engine);
            #[cfg(mobile)]
            background::setup(app.handle(), &engine);
            app.manage(Shell { engine, router });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            aiw_request,
            aiw_run_events,
            aiw_browser_show,
            aiw_folders_add,
            aiw_folders_remove,
            background::aiw_background
        ])
        .build(tauri::generate_context!())
        .expect("error while building AI Workspace Local");

    app.run(|handle, event| {
        // macOS: a click on the Dock icon while the window is hidden in the tray brings it back.
        #[cfg(target_os = "macos")]
        if let RunEvent::Reopen { has_visible_windows: false, .. } = event {
            desktop::show_main(handle);
            return;
        }
        if let RunEvent::ExitRequested { .. } = event {
            // Stop sidecars (llama-server, vLLM…) started by the app.
            if let Some(shell) = handle.try_state::<Shell>() {
                let engine = shell.engine.clone();
                tauri::async_runtime::block_on(async move {
                    engine.kill().await;
                });
            }
        }
    });
}

/// Adapter between the browser tools and the plugin's in-app WebView.
#[cfg(any(mobile, all(target_os = "macos", feature = "mas")))]
struct WebViewHandle(tauri::AppHandle<tauri::Wry>);

#[cfg(any(mobile, all(target_os = "macos", feature = "mas")))]
impl WebViewHandle {
    fn call(&self, method: &str, payload: serde_json::Value) -> aiw_core::Result<serde_json::Value> {
        self.0.state::<tauri_plugin_aiw_native::NativeLlm<tauri::Wry>>().browser_call(method, payload)
    }
}

#[cfg(any(mobile, all(target_os = "macos", feature = "mas")))]
impl aiw_tools::webview::WebViewBridge for WebViewHandle {
    fn configure(&self, proxy_port: u16) -> aiw_core::Result<()> {
        self.call("browserConfigure", serde_json::json!({ "proxyPort": proxy_port })).map(|_| ())
    }
    fn navigate(&self, url: &str) -> aiw_core::Result<String> {
        let v = self.call("browserNavigate", serde_json::json!({ "url": url }))?;
        Ok(v["url"].as_str().unwrap_or(url).to_string())
    }
    fn eval(&self, js: &str) -> aiw_core::Result<serde_json::Value> {
        let v = self.call("browserEval", serde_json::json!({ "js": js }))?;
        Ok(v["value"].clone())
    }
    fn screenshot(&self) -> aiw_core::Result<String> {
        let v = self.call("browserScreenshot", serde_json::json!({}))?;
        Ok(v["dataUrl"].as_str().unwrap_or_default().to_string())
    }
    fn close(&self) {
        let _ = self.call("browserClose", serde_json::json!({}));
    }
    fn show(&self) -> aiw_core::Result<()> {
        self.call("browserShow", serde_json::json!({})).map(|_| ())
    }
}

/// Adapter so the engine can call the plugin without knowing the Tauri runtime type.
#[cfg(target_os = "ios")]
struct NativeSpeech(tauri::AppHandle<tauri::Wry>);

#[cfg(target_os = "ios")]
impl aiw_engine::voice::NativeStt for NativeSpeech {
    fn transcribe(&self, wav: &[u8], language: Option<&str>) -> aiw_core::Result<String> {
        self.0.state::<tauri_plugin_aiw_native::NativeLlm<tauri::Wry>>().transcribe(wav, language)
    }
}

struct NativeHandle(tauri::AppHandle<tauri::Wry>);

impl tauri_plugin_aiw_native::NativeGenerate for NativeHandle {
    fn generate(
        &self,
        args: tauri_plugin_aiw_native::GenerateArgs,
        cancel: tokio_util::sync::CancellationToken,
        on_event: Box<dyn Fn(tauri_plugin_aiw_native::NativeEvent) + Send + Sync>,
    ) -> aiw_core::Result<()> {
        let native = self.0.state::<tauri_plugin_aiw_native::NativeLlm<tauri::Wry>>();
        tauri_plugin_aiw_native::NativeGenerate::generate(native.inner(), args, cancel, on_event)
    }
}
