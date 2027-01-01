//! Benchmarks of the paths the app walks all day that need no model: the document search
//! (`kb_search`, keyword ranking over a synthetic corpus), the text chunker, and reading and
//! writing sessions and messages in the store (SQLite in WAL mode, a real file).
//!
//! Run with `cargo bench -p aiw-engine --bench hot_paths`; the CI only compiles it
//! (`cargo bench --no-run`). The numbers depend on the machine: see docs/benchmarks.md.
//! The corpus comes from a fixed-seed generator, so two runs measure the same data.

use aiw_core::api::{
    Attachment, AttachmentKind, AttachmentUpload, AuditEntry, BackgroundTask, ChatImportRequest, ChatMessage, InferenceParams,
    InferenceProfile, KbAddBody, KbCollectionCreate, Proposal, RouteMessageRequest, Session, TaskInstruction, TaskNote,
};
use aiw_core::events::{AgEvent, SeqEvent, TimedEvent};
use aiw_core::paths::DataDirs;
use aiw_engine::kb::chunk_text;
use aiw_engine::store::Store;
use aiw_engine::traces::TraceFilter;
use aiw_engine::{Engine, EngineOptions};
use aiw_runtimes::{ChatBackend, ChatDelta, ChatRequest, DeltaStream};
use async_trait::async_trait;
use base64::Engine as _;
use criterion::{black_box, criterion_group, criterion_main, BatchSize, BenchmarkId, Criterion, Throughput};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Small deterministic generator (xorshift64): the same corpus on every machine.
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

/// Pseudo-words: consonant-vowel syllables. `vocabulary` words, so rare terms exist.
fn vocabulary(rng: &mut Rng, n: usize) -> Vec<String> {
    const C: &[u8] = b"bcdfglmnprstvz";
    const V: &[u8] = b"aeiou";
    (0..n)
        .map(|_| {
            let syllables = 1 + rng.below(3);
            (0..syllables).flat_map(|_| [C[rng.below(C.len())] as char, V[rng.below(V.len())] as char]).collect()
        })
        .collect()
}

/// A document of roughly `bytes` bytes: headings and paragraphs of pseudo-words.
fn document(rng: &mut Rng, vocab: &[String], bytes: usize) -> String {
    let mut out = String::with_capacity(bytes + 200);
    let mut para = 0;
    while out.len() < bytes {
        if para % 5 == 0 {
            out.push_str("## ");
            for _ in 0..4 {
                out.push_str(&vocab[rng.below(vocab.len())]);
                out.push(' ');
            }
            out.push_str("\n\n");
        }
        let sentences = 2 + rng.below(4);
        for _ in 0..sentences {
            let words = 8 + rng.below(12);
            for w in 0..words {
                // Zipf-ish: low indexes are common words.
                let i = rng.below(vocab.len()).min(rng.below(vocab.len()));
                out.push_str(&vocab[i]);
                out.push(if w + 1 == words { '.' } else { ' ' });
            }
            out.push(' ');
        }
        out.push_str("\n\n");
        para += 1;
    }
    out
}

/// Writes `docs` Markdown files of about `bytes` bytes each into `dir`.
fn write_corpus(dir: &std::path::Path, rng: &mut Rng, vocab: &[String], docs: usize, bytes: usize) {
    for i in 0..docs {
        std::fs::write(dir.join(format!("doc-{i:05}.md")), document(rng, vocab, bytes)).unwrap();
    }
}

/// Indexes a folder the way the "add a folder" button does, and waits for the job to finish.
async fn add_folder(engine: &Engine, collection: &str, dir: &std::path::Path) {
    let r = engine
        .kb_add(collection, KbAddBody { files: None, path: Some(dir.to_string_lossy().into_owned()), urls: None }, true)
        .await
        .unwrap();
    engine.kb_wait_idle().await;
    let job = engine.kb_job(&r.job.id).unwrap();
    assert_eq!(job.state, "done", "indexing the synthetic corpus failed: {job:?}");
}

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().unwrap()
}

// ---------------------------------------------------------------------------------------- kb

struct KbFixture {
    engine: Engine,
    _data: tempfile::TempDir,
    _ws: tempfile::TempDir,
    queries: Vec<String>,
}

/// An offline engine with one collection of `docs` documents of about `doc_bytes` bytes each.
fn kb_fixture(rt: &tokio::runtime::Runtime, docs: usize, doc_bytes: usize) -> KbFixture {
    let data = tempfile::tempdir().unwrap();
    let ws = tempfile::tempdir().unwrap();
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    let vocab = vocabulary(&mut rng, 4000);
    let corpus = tempfile::tempdir().unwrap();
    write_corpus(corpus.path(), &mut rng, &vocab, docs, doc_bytes);
    // Queries: a common word, two words, a rare word and a phrase of three.
    let queries = vec![
        vocab[1].clone(),
        format!("{} {}", vocab[10], vocab[20]),
        vocab[3900].clone(),
        format!("{} {} {}", vocab[5], vocab[700], vocab[2500]),
    ];
    let engine = rt.block_on(async {
        let engine = Engine::new(EngineOptions {
            data_dir: Some(data.path().to_path_buf()),
            workspace_root: Some(ws.path().to_path_buf()),
            mode: "embedded".into(),
            offline: true,
            ..Default::default()
        })
        .await
        .unwrap();
        let col = engine.kb_create_collection(KbCollectionCreate { name: "bench".into(), ..Default::default() }).unwrap();
        add_folder(&engine, &col.id, corpus.path()).await;
        engine
    });
    KbFixture { engine, _data: data, _ws: ws, queries }
}

fn kb_search(c: &mut Criterion) {
    let rt = runtime();
    let mut g = c.benchmark_group("kb/search");
    g.sample_size(30);
    // (documents, bytes per document): about 0.4 MB and 4 MB of text.
    for (docs, bytes) in [(200usize, 2_000usize), (1_000, 4_000)] {
        let fx = kb_fixture(&rt, docs, bytes);
        for (n, q) in fx.queries.iter().enumerate() {
            g.bench_with_input(BenchmarkId::new(format!("{docs}_docs"), format!("query_{n}")), q, |b, q| {
                b.iter(|| rt.block_on(fx.engine.kb_search(black_box(q), None, 8)).unwrap())
            });
        }
    }
    g.finish();
}

fn kb_ingest(c: &mut Criterion) {
    let rt = runtime();
    let mut g = c.benchmark_group("kb/ingest");
    g.sample_size(10).measurement_time(Duration::from_secs(10));
    // 50 documents of 4 KB added to an empty collection: reading, chunking, hashing, FTS indexing.
    let corpus = tempfile::tempdir().unwrap();
    let mut rng = Rng(42);
    let vocab = vocabulary(&mut rng, 2000);
    write_corpus(corpus.path(), &mut rng, &vocab, 50, 4_000);
    g.bench_function("50_docs", |b| {
        b.iter_batched(
            || {
                let data = tempfile::tempdir().unwrap();
                let ws = tempfile::tempdir().unwrap();
                let (engine, id) = rt.block_on(async {
                    let e = Engine::new(EngineOptions {
                        data_dir: Some(data.path().to_path_buf()),
                        workspace_root: Some(ws.path().to_path_buf()),
                        mode: "embedded".into(),
                        offline: true,
                        ..Default::default()
                    })
                    .await
                    .unwrap();
                    let col = e.kb_create_collection(KbCollectionCreate { name: "bench".into(), ..Default::default() }).unwrap();
                    (e, col.id)
                });
                (engine, id, data, ws)
            },
            |(engine, id, _data, _ws)| rt.block_on(add_folder(&engine, &id, corpus.path())),
            BatchSize::PerIteration,
        )
    });
    g.finish();
}

fn chunker(c: &mut Criterion) {
    let mut rng = Rng(7);
    let vocab = vocabulary(&mut rng, 3000);
    let mut g = c.benchmark_group("kb/chunk_text");
    for bytes in [10_000usize, 100_000, 1_000_000] {
        let text = document(&mut rng, &vocab, bytes);
        g.throughput(Throughput::Bytes(text.len() as u64));
        g.bench_with_input(BenchmarkId::from_parameter(format!("{}_KB", bytes / 1000)), &text, |b, t| b.iter(|| chunk_text(black_box(t))));
    }
    g.finish();
}

// ------------------------------------------------------------------------------------- store

fn session(i: usize) -> Session {
    Session {
        id: format!("ses_{i:06}"),
        title: format!("Conversazione {i}"),
        agent_id: "operator".into(),
        created_at: "2026-01-01T10:00:00Z".into(),
        updated_at: "2026-01-01T10:00:00Z".into(),
        last_status: Some("succeeded".into()),
        kind: "user".into(),
        parent_id: None,
        fork_message_id: None,
        topic: None,
        pinned_at: None,
        archived_at: None,
        topic_suggestion: None,
        worktree: None,
        channel: None,
        profile: None,
        mode: None,
        routing_mode: None,
        ephemeral: false,
        inference_overrides: None,
        system_prompt: None,
    }
}

fn message(i: usize) -> ChatMessage {
    ChatMessage {
        id: format!("msg_{i:08}"),
        role: if i % 2 == 0 { "user" } else { "assistant" }.into(),
        // About 600 bytes: a typical answer.
        content: format!("Messaggio {i}: ").repeat(40),
        reasoning: None,
        tool_calls: None,
        tool_call_id: None,
        name: None,
        attachments: None,
        error_code: None,
        error_params: None,
        created_at: "2026-01-01T10:00:00Z".into(),
    }
}

fn store(c: &mut Criterion) {
    let dir = tempfile::tempdir().unwrap();
    let st = Store::open(&dir.path().join("bench.db")).unwrap();
    let mut g = c.benchmark_group("store");

    // Write: a session row and its messages, the way a run saves them.
    let mut next = 0usize;
    g.bench_function("upsert_session", |b| {
        b.iter(|| {
            next += 1;
            st.upsert_session(&session(next)).unwrap()
        })
    });
    st.upsert_session(&session(0)).unwrap();
    let mut n = 0usize;
    g.bench_function("append_1_message", |b| {
        b.iter(|| {
            n += 1;
            st.append_messages("ses_000000", &[message(n)]).unwrap()
        })
    });
    for batch in [10usize, 100] {
        g.bench_function(format!("append_{batch}_messages"), |b| {
            b.iter(|| {
                let msgs: Vec<ChatMessage> = (0..batch)
                    .map(|_| {
                        n += 1;
                        message(n)
                    })
                    .collect();
                st.append_messages("ses_000000", &msgs).unwrap()
            })
        });
    }

    // Read: the list of sessions the sidebar shows, and a long conversation.
    for sessions in [100usize, 1_000] {
        let dir = tempfile::tempdir().unwrap();
        let st = Store::open(&dir.path().join("list.db")).unwrap();
        for i in 0..sessions {
            st.upsert_session(&session(i)).unwrap();
        }
        g.bench_with_input(BenchmarkId::new("list_sessions", sessions), &sessions, |b, _| b.iter(|| st.sessions().unwrap()));
    }
    for len in [100usize, 2_000] {
        let dir = tempfile::tempdir().unwrap();
        let st = Store::open(&dir.path().join("read.db")).unwrap();
        st.upsert_session(&session(1)).unwrap();
        let msgs: Vec<ChatMessage> = (0..len).map(message).collect();
        st.append_messages("ses_000001", &msgs).unwrap();
        g.bench_with_input(BenchmarkId::new("read_messages", len), &len, |b, _| b.iter(|| st.messages("ses_000001").unwrap()));
    }

    // Trace & audit queries: seeded with sessions, runs, and audit rows (including rows without run_id).
    {
        let rt = runtime();
        let data = tempfile::tempdir().unwrap();
        let ws = tempfile::tempdir().unwrap();
        let dirs = DataDirs::at(data.path());
        dirs.ensure().unwrap();
        let st = Store::open(&dirs.db_file()).unwrap();
        let sessions_n = 50usize;
        let runs_per_session = 4usize;
        let audits_per_run = 20usize;
        for s_idx in 0..sessions_n {
            let mut s = session(s_idx);
            if s_idx % 2 == 1 {
                s.agent_id = "planner".into();
            }
            st.upsert_session(&s).unwrap();
            st.append_messages(&s.id, &[message(s_idx * 2), message(s_idx * 2 + 1)]).unwrap();
            for r_idx in 0..runs_per_session {
                let run_id = format!("run_{s_idx:04}_{r_idx:02}");
                st.start_run(&run_id, Some(&s.id)).unwrap();
                st.finish_run(&run_id, "succeeded").unwrap();
                for a_idx in 0..audits_per_run {
                    st.add_audit(&AuditEntry {
                        id: format!("aud_{s_idx:04}_{r_idx:02}_{a_idx:03}"),
                        ts: format!("2026-01-01T10:{:02}:{:02}Z", r_idx, a_idx),
                        run_id: Some(run_id.clone()),
                        actor: "agent".into(),
                        action: if a_idx % 5 == 0 { "tool" } else { "note" }.into(),
                        tool: Some("write_file".into()),
                        decision: if a_idx % 5 == 0 { Some("approved".into()) } else { None },
                        detail: "bench".into(),
                    })
                    .unwrap();
                }
            }
        }
        for i in 0..500usize {
            st.add_audit(&AuditEntry {
                id: format!("aud_sys_{i:04}"),
                ts: format!("2026-01-01T09:{:02}:{:02}Z", i / 60, i % 60),
                run_id: None,
                actor: "system".into(),
                action: "channel".into(),
                tool: None,
                decision: None,
                detail: "system event".into(),
            })
            .unwrap();
        }
        g.bench_function("audit_for_run", |b| b.iter(|| black_box(st.audit_for_run("run_0000_00").unwrap())));
        g.bench_function("audit_for_session_runs", |b| b.iter(|| black_box(st.audit_for_session_runs("ses_000000").unwrap())));
        drop(st);

        let engine = rt.block_on(async {
            Engine::new(EngineOptions {
                data_dir: Some(data.path().to_path_buf()),
                workspace_root: Some(ws.path().to_path_buf()),
                mode: "embedded".into(),
                offline: true,
                ..Default::default()
            })
            .await
            .unwrap()
        });
        let single_filter = TraceFilter { session: Some("ses_000000".into()), redact: false, ..Default::default() };
        g.bench_function("export_traces_single_session", |b| b.iter(|| black_box(engine.export_traces(&single_filter).unwrap())));
        let filtered = TraceFilter { agent: Some("operator".into()), redact: false, ..Default::default() };
        g.bench_function("export_traces_filtered_agent", |b| b.iter(|| black_box(engine.export_traces(&filtered).unwrap())));
    }
    g.finish();
}

fn session_images(c: &mut Criterion) {
    let rt = runtime();
    let data = tempfile::tempdir().unwrap();
    let ws = tempfile::tempdir().unwrap();
    let dirs = DataDirs::at(data.path());
    std::fs::create_dir_all(&dirs.root).unwrap();
    {
        let st = Store::open(&dirs.db_file()).unwrap();
        st.upsert_session(&session(1)).unwrap();
        for run_idx in 0..20usize {
            let run_id = format!("run_bench_{run_idx:03}");
            st.start_run(&run_id, Some("ses_000001")).unwrap();
            let evs: Vec<SeqEvent> = (0..500u64)
                .map(|seq| SeqEvent {
                    seq,
                    event: TimedEvent::now(AgEvent::TextMessageContent { message_id: format!("msg_{run_idx}"), delta: "token ".into() }),
                })
                .collect();
            st.save_events(&run_id, &evs).unwrap();
            st.finish_run(&run_id, "completed").unwrap();
        }
    }
    let engine = rt.block_on(async {
        Engine::new(EngineOptions {
            data_dir: Some(data.path().to_path_buf()),
            workspace_root: Some(ws.path().to_path_buf()),
            mode: "embedded".into(),
            offline: true,
            ..Default::default()
        })
        .await
        .unwrap()
    });
    let mut g = c.benchmark_group("session_images");
    g.bench_function("text_only_20_runs_10000_events", |b| b.iter(|| engine.session_images(black_box("ses_000001")).unwrap()));
    g.finish();
}

// ------------------------------------------------------------------------------- inbox_router

struct BenchEmbedChatBackend {
    query_vec: Vec<f32>,
}

#[async_trait]
impl ChatBackend for BenchEmbedChatBackend {
    async fn list_models(&self) -> aiw_core::Result<Vec<String>> {
        Ok(vec!["bench-chat".into()])
    }
    async fn chat(&self, _req: ChatRequest, _cancel: tokio_util::sync::CancellationToken) -> aiw_core::Result<DeltaStream> {
        let stream = futures::stream::once(async { Ok(ChatDelta::Done { finish_reason: Some("stop".into()) }) });
        Ok(Box::pin(stream))
    }
    async fn embed(&self, _model: &str, texts: &[String]) -> aiw_core::Result<Vec<Vec<f32>>> {
        Ok(texts.iter().map(|_| self.query_vec.clone()).collect())
    }
}

struct RouteCleanupGuard {
    engine: Engine,
    run_id: String,
    created_session_id: Option<String>,
}

impl Drop for RouteCleanupGuard {
    fn drop(&mut self) {
        let _ = self.engine.cancel_run(&self.run_id);
        if let Some(id) = self.created_session_id.take() {
            let _ = self.engine.delete_session(&id);
        }
    }
}

fn route_message(c: &mut Criterion) {
    let rt = runtime();
    let data = tempfile::tempdir().unwrap();
    let ws = tempfile::tempdir().unwrap();

    // Seed 200 older non-candidate embedded sessions and 30 recent candidate sessions (100 messages each).
    {
        let st = Store::open(&DataDirs::at(data.path()).db_file()).unwrap();
        let embed_dim = 384usize;
        for i in 0..200usize {
            let mut s = session(1_000 + i);
            s.updated_at = format!("2026-01-01T00:{:02}:{:02}Z", i / 60, i % 60);
            st.upsert_session(&s).unwrap();
            let vec: Vec<f32> = (0..embed_dim).map(|d| if d == (i % embed_dim) { 1.0 } else { 0.01 }).collect();
            st.set_session_embedding(&s.id, "bench-embed", &vec).unwrap();
        }
        for i in 0..30usize {
            let mut s = session(i);
            s.title = format!("Archivio documenti progetto {i}");
            s.updated_at = format!("2026-02-01T12:{:02}:00Z", i);
            st.upsert_session(&s).unwrap();
            st.set_session_summary(&s.id, Some(&format!("Riassunto conversazione progetto {i} sui documenti locali."))).unwrap();
            let vec: Vec<f32> = (0..embed_dim).map(|d| if d == ((i + 1) % embed_dim) { 1.0 } else { 0.01 }).collect();
            st.set_session_embedding(&s.id, "bench-embed", &vec).unwrap();
            let msgs: Vec<ChatMessage> = (0..100usize)
                .map(|m| {
                    let mut msg = message(i * 100 + m);
                    msg.id = format!("msg_c{i:02}_{m:04}");
                    msg
                })
                .collect();
            st.append_messages(&s.id, &msgs).unwrap();
        }
    }

    let query_vec: Vec<f32> = (0..384usize).map(|d| if d == 0 { 1.0 } else { 0.0 }).collect();
    let backend = Arc::new(BenchEmbedChatBackend { query_vec });
    let engine = rt.block_on(async {
        let e = Engine::new(EngineOptions {
            data_dir: Some(data.path().to_path_buf()),
            workspace_root: Some(ws.path().to_path_buf()),
            mode: "embedded".into(),
            offline: true,
            ..Default::default()
        })
        .await
        .unwrap();
        e.register_native_runtime("llama-embedded", backend.clone());
        e.save_profile(InferenceProfile {
            id: "default".into(),
            name: "Bench".into(),
            description: None,
            runtime_id: "llama-embedded".into(),
            model: "bench-chat".into(),
            params: InferenceParams { context: Some(8192), ..Default::default() },
        })
        .unwrap();
        e.use_embedder(Some(backend), "bench-embed");
        e
    });

    let mut g = c.benchmark_group("inbox_router");
    g.bench_function("route_message_30_candidates_100_msgs_200_embedded", |b| {
        b.iter_batched(
            || (),
            |()| {
                let res = rt
                    .block_on(engine.route_message(
                        RouteMessageRequest {
                            input: black_box("Confronta i preventivi dei fornitori Rossi e Nordtech per la fornitura".into()),
                            ..Default::default()
                        },
                        None,
                    ))
                    .unwrap();
                RouteCleanupGuard { engine: engine.clone(), run_id: res.run_id, created_session_id: res.created.then_some(res.session.id) }
            },
            BatchSize::PerIteration,
        )
    });
    g.finish();
}

fn attachments(c: &mut Criterion) {
    let rt = runtime();
    let single_rt = tokio::runtime::Builder::new_multi_thread().worker_threads(1).enable_all().build().unwrap();
    let backend = Arc::new(BenchEmbedChatBackend { query_vec: vec![0.0; 16] });

    let make_engine = |rt: &tokio::runtime::Runtime, data: &std::path::Path, ws: &std::path::Path| -> Engine {
        rt.block_on(async {
            let e = Engine::new(EngineOptions {
                data_dir: Some(data.to_path_buf()),
                workspace_root: Some(ws.to_path_buf()),
                mode: "embedded".into(),
                offline: true,
                ..Default::default()
            })
            .await
            .unwrap();
            e.register_native_runtime("llama-embedded", backend.clone());
            e.save_profile(InferenceProfile {
                id: "default".into(),
                name: "Bench".into(),
                description: None,
                runtime_id: "llama-embedded".into(),
                model: "bench-chat".into(),
                params: InferenceParams { context: Some(8192), ..Default::default() },
            })
            .unwrap();
            e
        })
    };

    async fn wait_run_done(e: &Engine, rid: &str) {
        let _ = e.cancel_run(rid);
        for _ in 0..200 {
            if e.run_done(rid) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }

    let mut g = c.benchmark_group("attachments");
    g.sample_size(10);

    // 1. History hydration with 50 attachments (wall time & single-worker concurrent latency).
    let hist_data = tempfile::tempdir().unwrap();
    let hist_ws = tempfile::tempdir().unwrap();
    let hist_engine = make_engine(&rt, hist_data.path(), hist_ws.path());
    let hist_ses = hist_engine.create_session("operator", None).unwrap();
    {
        let att_dir = DataDirs::at(hist_data.path()).attachments().join(&hist_ses.id);
        std::fs::create_dir_all(&att_dir).unwrap();
        let st = Store::open(&DataDirs::at(hist_data.path()).db_file()).unwrap();
        let mut msgs = Vec::with_capacity(50);
        for i in 0..50usize {
            let att_id = format!("att_{i:020}");
            let name = format!("doc_{i:02}.txt");
            let content = format!("Contenuto allegato {i} ").repeat(64);
            std::fs::write(att_dir.join(format!("{att_id}-{name}")), &content).unwrap();
            msgs.push(ChatMessage {
                id: format!("msg_att_{i:04}"),
                role: "user".into(),
                content: format!("Messaggio {i}"),
                reasoning: None,
                tool_calls: None,
                tool_call_id: None,
                name: None,
                attachments: Some(vec![Attachment {
                    id: att_id,
                    name,
                    mime: "text/plain".into(),
                    size: content.len() as u64,
                    kind: AttachmentKind::Text,
                }]),
                created_at: "2026-01-01T10:00:00Z".into(),
                error_code: None,
                error_params: None,
            });
        }
        st.append_messages(&hist_ses.id, &msgs).unwrap();
    }

    g.bench_function("history_50_attachments_wall", |b| {
        b.iter(|| {
            rt.block_on(async {
                let rid = hist_engine.start_run_attach(&hist_ses.id, black_box("Continua".into()), None, None, vec![]).await.unwrap();
                wait_run_done(&hist_engine, &rid).await;
            })
        })
    });

    g.bench_function("history_50_attachments_single_worker_concurrent", |b| {
        b.iter_custom(|iters| {
            let mut total = Duration::ZERO;
            for _ in 0..iters {
                let elapsed = single_rt.block_on(async {
                    tokio::spawn({
                        let e = hist_engine.clone();
                        let sid = hist_ses.id.clone();
                        async move {
                            let t0 = Instant::now();
                            let bg = tokio::spawn({
                                let e = e.clone();
                                let sid = sid.clone();
                                async move { e.start_run_attach(&sid, "Continua".into(), None, None, vec![]).await.unwrap() }
                            });
                            tokio::task::yield_now().await;
                            black_box(e.session(&sid).unwrap());
                            let concurrent = t0.elapsed();
                            let rid = bg.await.unwrap();
                            wait_run_done(&e, &rid).await;
                            concurrent
                        }
                    })
                    .await
                    .unwrap()
                });
                total += elapsed;
            }
            total
        })
    });

    // 2. 10 MB attachment upload (wall time & single-worker concurrent latency).
    let mut payload_10mb = vec![0x5Au8; 10 << 20];
    payload_10mb[..8].copy_from_slice(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]);
    let encoded_10mb = base64::engine::general_purpose::STANDARD.encode(&payload_10mb);
    let upload_10mb = || vec![AttachmentUpload { name: "grande.png".into(), mime: "image/png".into(), data: encoded_10mb.clone() }];

    let up_data = tempfile::tempdir().unwrap();
    let up_ws = tempfile::tempdir().unwrap();
    let up_engine = make_engine(&rt, up_data.path(), up_ws.path());

    g.bench_function("upload_10mb_wall", |b| {
        b.iter_batched(
            || {
                let s = up_engine.create_session("operator", None).unwrap();
                (s.id, upload_10mb())
            },
            |(sid, uploads)| {
                rt.block_on(async {
                    let rid = up_engine.start_run_attach(&sid, "Guarda".into(), None, None, uploads).await.unwrap();
                    wait_run_done(&up_engine, &rid).await;
                    let _ = up_engine.delete_session(&sid);
                })
            },
            BatchSize::PerIteration,
        )
    });

    g.bench_function("upload_10mb_single_worker_concurrent", |b| {
        b.iter_custom(|iters| {
            let mut total = Duration::ZERO;
            for _ in 0..iters {
                let s = up_engine.create_session("operator", None).unwrap();
                let uploads = upload_10mb();
                let elapsed = single_rt.block_on(async {
                    tokio::spawn({
                        let e = up_engine.clone();
                        let sid = s.id.clone();
                        async move {
                            let t0 = Instant::now();
                            let bg = tokio::spawn({
                                let e = e.clone();
                                let sid = sid.clone();
                                async move { e.start_run_attach(&sid, "Guarda".into(), None, None, uploads).await.unwrap() }
                            });
                            tokio::task::yield_now().await;
                            black_box(e.session(&sid).unwrap());
                            let concurrent = t0.elapsed();
                            let rid = bg.await.unwrap();
                            wait_run_done(&e, &rid).await;
                            let _ = e.delete_session(&sid);
                            concurrent
                        }
                    })
                    .await
                    .unwrap()
                });
                total += elapsed;
            }
            total
        })
    });

    // 3. 10 MB attachment download (wall time & single-worker concurrent latency).
    let dl_data = tempfile::tempdir().unwrap();
    let dl_ws = tempfile::tempdir().unwrap();
    let dl_engine = make_engine(&rt, dl_data.path(), dl_ws.path());
    let dl_ses = dl_engine.create_session("operator", None).unwrap();
    let dl_att_id = rt.block_on(async {
        let rid = dl_engine.start_run_attach(&dl_ses.id, "Salva".into(), None, None, upload_10mb()).await.unwrap();
        wait_run_done(&dl_engine, &rid).await;
        dl_engine.messages(&dl_ses.id).unwrap()[0].attachments.as_ref().unwrap()[0].id.clone()
    });

    g.bench_function("download_10mb_wall", |b| b.iter(|| black_box(dl_engine.attachment_data(&dl_ses.id, &dl_att_id).unwrap())));

    g.bench_function("download_10mb_single_worker_concurrent", |b| {
        b.iter_custom(|iters| {
            let mut total = Duration::ZERO;
            for _ in 0..iters {
                let elapsed = single_rt.block_on(async {
                    tokio::spawn({
                        let e = dl_engine.clone();
                        let sid = dl_ses.id.clone();
                        let att_id = dl_att_id.clone();
                        async move {
                            let t0 = Instant::now();
                            let bg = tokio::spawn({
                                let e = e.clone();
                                let sid = sid.clone();
                                let att_id = att_id.clone();
                                async move { tokio::task::spawn_blocking(move || e.attachment_data(&sid, &att_id)).await.unwrap().unwrap() }
                            });
                            tokio::task::yield_now().await;
                            black_box(e.session(&sid).unwrap());
                            let concurrent = t0.elapsed();
                            black_box(bg.await.unwrap());
                            concurrent
                        }
                    })
                    .await
                    .unwrap()
                });
                total += elapsed;
            }
            total
        })
    });

    g.finish();
}

// ------------------------------------------------------------------------------------ models

fn tiny_gguf() -> Vec<u8> {
    fn kv(b: &mut Vec<u8>, key: &str, ty: u32, val: &[u8]) {
        b.extend((key.len() as u64).to_le_bytes());
        b.extend(key.as_bytes());
        b.extend(ty.to_le_bytes());
        b.extend(val);
    }
    fn string(s: &str) -> Vec<u8> {
        let mut v = (s.len() as u64).to_le_bytes().to_vec();
        v.extend(s.as_bytes());
        v
    }
    let mut b = b"GGUF".to_vec();
    b.extend(3u32.to_le_bytes());
    b.extend(0u64.to_le_bytes());
    b.extend(4u64.to_le_bytes());
    kv(&mut b, "general.architecture", 8, &string("qwen3"));
    kv(&mut b, "general.name", 8, &string("Qwen3 Bench"));
    kv(&mut b, "qwen3.context_length", 4, &40960u32.to_le_bytes());
    kv(&mut b, "general.file_type", 4, &15u32.to_le_bytes());
    b
}

fn models_hot_paths(c: &mut Criterion) {
    let rt = runtime();
    let mut g = c.benchmark_group("models");
    g.sample_size(20);

    // Repeated catalog_with_overlay reads with a valid overlay file.
    let overlay_dir = tempfile::tempdir().unwrap();
    let overlay_path = overlay_dir.path().join(aiw_models::CATALOG_OVERLAY_FILE);
    let mut entry = serde_json::to_value(
        aiw_models::builtin_catalog().into_iter().find(|m| matches!(m.source, aiw_core::api::ModelSource::Hf { .. })).unwrap(),
    )
    .unwrap();
    entry["id"] = "bench-overlay-model".into();
    entry["name"] = "Bench Overlay Model".into();
    std::fs::write(&overlay_path, serde_json::to_string(&vec![entry]).unwrap()).unwrap();
    g.bench_function("catalog_with_overlay", |b| b.iter(|| black_box(aiw_models::catalog_with_overlay(Some(&overlay_path)))));

    // Engine::recommend over 100 synthetic GGUF files.
    let data = tempfile::tempdir().unwrap();
    let ws = tempfile::tempdir().unwrap();
    let engine = rt.block_on(async {
        Engine::new(EngineOptions {
            data_dir: Some(data.path().to_path_buf()),
            workspace_root: Some(ws.path().to_path_buf()),
            mode: "embedded".into(),
            offline: true,
            ..Default::default()
        })
        .await
        .unwrap()
    });
    let gguf = tiny_gguf();
    let models_dir = engine.data_dirs().models();
    for i in 0..100 {
        let p = models_dir.join(format!("grp-{}/m-{i:03}-Q4_K_M.gguf", i / 20));
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, &gguf).unwrap();
    }
    g.bench_function("recommend_100_gguf", |b| b.iter(|| black_box(engine.recommend())));

    // Engine::delete_model when the target model is already in memory alongside 100 GGUF files.
    g.bench_function("delete_model_100_gguf", |b| {
        b.iter_batched(
            || {
                let target = models_dir.join("delete-me-Q4_K_M.gguf");
                std::fs::write(&target, &gguf).unwrap();
                let found = engine.models();
                let id = found.into_iter().find(|m| m.path.as_deref().is_some_and(|p| p.ends_with("delete-me-Q4_K_M.gguf"))).unwrap().id;
                id
            },
            |id| engine.delete_model(black_box(&id)).unwrap(),
            BatchSize::PerIteration,
        )
    });

    g.finish();
}

// ------------------------------------------------------------------------------- memory_semantic

fn memory_semantic_search(c: &mut Criterion) {
    const COUNT: usize = 10_000;
    const DIM: usize = 1_536;

    let rt = runtime();
    let data = tempfile::tempdir().unwrap();
    let ws = tempfile::tempdir().unwrap();
    let db_path = DataDirs::at(data.path()).db_file();

    // Ensure schema is migrated, then bulk-seed 10,000 embedded memories in one transaction.
    {
        let _st = Store::open(&db_path).unwrap();
    }
    {
        let mut conn = rusqlite::Connection::open(&db_path).unwrap();
        let tx = conn.transaction().unwrap();
        {
            let mut st = tx
                .prepare(
                    "INSERT INTO memories (id, text, kind, scope, pinned, created_at, updated_at, status, embedding, embedding_model)
                     VALUES (?1, ?2, 'fact', 'all', 0, '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z', 'active', ?3, 'bench-embed')",
                )
                .unwrap();
            let mut blob = vec![0u8; DIM * 4];
            for i in 0..COUNT {
                // Sparse deterministic unit-ish vector; every 200th row aligns closely with query_vec.
                blob.fill(0);
                let primary = i % DIM;
                blob[primary * 4..(primary + 1) * 4].copy_from_slice(&1.0f32.to_le_bytes());
                if i % 200 == 0 {
                    let score = 0.5 + (i as f32 / COUNT as f32) * 0.5;
                    blob[0..4].copy_from_slice(&score.to_le_bytes());
                }
                let id = format!("mem_{i:06}");
                let text = format!("Nota di memoria numero {i} per il benchmark semantico");
                st.execute(rusqlite::params![id, text, blob]).unwrap();
            }
        }
        tx.commit().unwrap();
    }

    let mut query_vec = vec![0.0f32; DIM];
    query_vec[0] = 1.0;
    let backend = Arc::new(BenchEmbedChatBackend { query_vec });
    let engine = rt.block_on(async {
        let e = Engine::new(EngineOptions {
            data_dir: Some(data.path().to_path_buf()),
            workspace_root: Some(ws.path().to_path_buf()),
            mode: "embedded".into(),
            offline: true,
            ..Default::default()
        })
        .await
        .unwrap();
        e.use_embedder(Some(backend), "bench-embed");
        e
    });

    let mut g = c.benchmark_group("memory/semantic_search");
    g.sample_size(10);
    g.bench_function("10000_memories_1536d", |b| {
        b.iter(|| rt.block_on(engine.memory_search(black_box("progetto documenti"), None, &["active"], 10)).unwrap())
    });
    g.bench_function("concurrent_read_10000_memories_1536d", |b| {
        b.iter(|| {
            rt.block_on(async {
                let search_engine = engine.clone();
                let search = tokio::spawn(async move {
                    search_engine.memory_search(black_box("progetto documenti"), None, &["active"], 10).await.unwrap()
                });
                let read_engine = engine.clone();
                let reader = tokio::spawn(async move {
                    let mut max_wait = Duration::ZERO;
                    for _ in 0..20 {
                        let t0 = std::time::Instant::now();
                        let _ = black_box(read_engine.memory("mem_000000").unwrap());
                        max_wait = max_wait.max(t0.elapsed());
                        tokio::time::sleep(Duration::from_millis(1)).await;
                    }
                    max_wait
                });
                let (hits, max_wait) = tokio::join!(search, reader);
                black_box((hits.unwrap(), max_wait.unwrap()))
            })
        })
    });
    g.finish();
}

// ------------------------------------------------------------------------------ run_lifecycle

fn run_lifecycle(c: &mut Criterion) {
    let rt = runtime();
    let data = tempfile::tempdir().unwrap();
    let ws = tempfile::tempdir().unwrap();
    let backend = Arc::new(BenchEmbedChatBackend { query_vec: vec![1.0; 4] });
    let (engine, session_id) = rt.block_on(async {
        let e = Engine::new(EngineOptions {
            data_dir: Some(data.path().to_path_buf()),
            workspace_root: Some(ws.path().to_path_buf()),
            mode: "embedded".into(),
            offline: true,
            ..Default::default()
        })
        .await
        .unwrap();
        e.register_native_runtime("llama-embedded", backend.clone());
        e.save_profile(InferenceProfile {
            id: "default".into(),
            name: "Bench".into(),
            description: None,
            runtime_id: "llama-embedded".into(),
            model: "bench-chat".into(),
            params: InferenceParams { context: Some(8192), ..Default::default() },
        })
        .unwrap();
        // Enable proactive gating without quiet hours or battery blocks so `tick_gate` reaches the `runs` scan.
        e.set_config("global", "proactive.level", serde_json::json!("propose")).unwrap();
        e.set_config("global", "proactive.quiet_hours", serde_json::json!("")).unwrap();
        e.set_config("global", "proactive.only_on_power", serde_json::json!(false)).unwrap();
        let s = e.create_session("operator", Some("bench".into())).unwrap();
        for i in 0..1_000usize {
            let mut rx = e.subscribe();
            let rid = e.start_run(&s.id, format!("turn {i}")).await.unwrap();
            if !e.run_done(&rid) {
                while let Ok(msg) = rx.recv().await {
                    if msg.run_id == rid && msg.event.event.is_terminal() {
                        break;
                    }
                }
            }
            // Wait until the run is marked done in memory or evicted.
            while !e.run_done(&rid) {
                tokio::task::yield_now().await;
            }
        }
        assert!(e.active_run(&s.id).is_none());
        assert!(e.bench_tick_gate().is_none(), "tick_gate must reach the runs scan");
        (e, s.id)
    });

    let mut g = c.benchmark_group("run_lifecycle");
    g.bench_function("active_run_after_1000_completed", |b| b.iter(|| black_box(engine.active_run(black_box(&session_id)))));
    g.bench_function("tick_gate_after_1000_completed", |b| b.iter(|| black_box(engine.bench_tick_gate())));
    g.finish();
}

// ------------------------------------------------------------------------------ chat_io_bulk

fn chat_io_bulk(c: &mut Criterion) {
    const SESSIONS: usize = 500;
    const MSGS_PER_SESSION: usize = 40; // 20,000 messages total

    let rt = runtime();
    let export_data = tempfile::tempdir().unwrap();
    let export_ws = tempfile::tempdir().unwrap();
    let dirs = DataDirs::at(export_data.path());
    dirs.ensure().unwrap();
    {
        let st = Store::open(&dirs.db_file()).unwrap();
        let mut msg_idx = 0usize;
        for s_idx in 0..SESSIONS {
            let mut s = session(s_idx);
            s.updated_at = format!("2026-01-01T{:02}:{:02}:{:02}Z", (s_idx / 3600) % 24, (s_idx / 60) % 60, s_idx % 60);
            st.upsert_session(&s).unwrap();
            let msgs: Vec<ChatMessage> = (0..MSGS_PER_SESSION)
                .map(|m_idx| {
                    msg_idx += 1;
                    ChatMessage {
                        id: format!("msg_{msg_idx:08}"),
                        role: if m_idx % 2 == 0 { "user" } else { "assistant" }.into(),
                        content: format!("Conversation {s_idx} turn {m_idx}: checking workspace backup throughput."),
                        reasoning: None,
                        tool_calls: None,
                        tool_call_id: None,
                        name: None,
                        attachments: None,
                        error_code: None,
                        error_params: None,
                        created_at: s.updated_at.clone(),
                    }
                })
                .collect();
            st.append_messages(&s.id, &msgs).unwrap();
        }
    }
    let export_engine = rt.block_on(async {
        Engine::new(EngineOptions {
            data_dir: Some(export_data.path().to_path_buf()),
            workspace_root: Some(export_ws.path().to_path_buf()),
            mode: "embedded".into(),
            offline: true,
            ..Default::default()
        })
        .await
        .unwrap()
    });
    let exported = export_engine.export_all_sessions(false).unwrap();
    assert_eq!(exported.session_count, SESSIONS);
    let import_req = ChatImportRequest { content: exported.content, agent_id: Some("operator".into()) };

    let mut g = c.benchmark_group("chat_io_bulk");
    g.sample_size(10).measurement_time(Duration::from_secs(10));
    g.bench_function("export_all_sessions_500x40", |b| {
        b.iter(|| {
            let out = export_engine.export_all_sessions(black_box(false)).unwrap();
            black_box(out.session_count)
        })
    });
    g.bench_function("import_sessions_500x40", |b| {
        b.iter_batched(
            || {
                let data = tempfile::tempdir().unwrap();
                let ws = tempfile::tempdir().unwrap();
                let engine = rt.block_on(async {
                    Engine::new(EngineOptions {
                        data_dir: Some(data.path().to_path_buf()),
                        workspace_root: Some(ws.path().to_path_buf()),
                        mode: "embedded".into(),
                        offline: true,
                        ..Default::default()
                    })
                    .await
                    .unwrap()
                });
                (engine, data, ws)
            },
            |(engine, _data, _ws)| {
                let rep = engine.import_sessions(black_box(&import_req)).unwrap();
                assert_eq!(rep.imported, SESSIONS);
                assert_eq!(rep.failed, 0);
                black_box(rep.imported)
            },
            BatchSize::PerIteration,
        )
    });
    g.finish();
}

// ----------------------------------------------------------------------------- turn_versions

fn turn_versions(c: &mut Criterion) {
    let rt = runtime();
    let mut g = c.benchmark_group("turn_versions");
    g.sample_size(20);

    // Measure `Engine::session_versions` across growing message counts `M` and edited anchor counts `K`
    // with 3 saved snapshots per edited anchor.
    for (msg_count, anchor_count) in [(100usize, 10usize), (400usize, 40usize)] {
        let data = tempfile::tempdir().unwrap();
        let ws = tempfile::tempdir().unwrap();
        let dirs = DataDirs::at(data.path());
        dirs.ensure().unwrap();
        let session_id = "ses_000001";
        {
            let st = Store::open(&dirs.db_file()).unwrap();
            st.upsert_session(&session(1)).unwrap();
            let msgs: Vec<ChatMessage> = (0..msg_count).map(message).collect();
            st.append_messages(session_id, &msgs).unwrap();

            // Even indices are user messages; space `anchor_count` edited anchors across the conversation.
            let step = (msg_count / anchor_count).max(2);
            for (created, idx) in (0..msg_count).step_by(step).take(anchor_count).enumerate() {
                let anchor_idx = idx & !1;
                let anchor_id = &msgs[anchor_idx].id;
                for v in 0..3usize {
                    let mut snap: Vec<ChatMessage> = msgs[anchor_idx..].to_vec();
                    if v < 2 {
                        // Two archived alternative tails + one matching the current live tail on every other anchor.
                        snap[0].content = format!("Versione archiviata {v} per {anchor_id}: {}", snap[0].content);
                    } else if created % 2 == 1 {
                        // Leave half the anchors with an unarchived live tail (`"current"`).
                        snap[0].content = format!("Versione archiviata 2 per {anchor_id}: {}", snap[0].content);
                    }
                    st.save_turn_version(session_id, anchor_id, &snap).unwrap();
                }
            }
        }
        let engine = rt.block_on(async {
            Engine::new(EngineOptions {
                data_dir: Some(data.path().to_path_buf()),
                workspace_root: Some(ws.path().to_path_buf()),
                mode: "embedded".into(),
                offline: true,
                ..Default::default()
            })
            .await
            .unwrap()
        });
        g.bench_with_input(
            BenchmarkId::new("session_versions", format!("{msg_count}_msgs_{anchor_count}_anchors")),
            &session_id,
            |b, sid| b.iter(|| black_box(engine.session_versions(black_box(sid)).unwrap())),
        );
    }
    g.finish();
}

// ------------------------------------------------------------------------- proposals_refresh

fn proposals_refresh(c: &mut Criterion) {
    let rt = runtime();
    let data = tempfile::tempdir().unwrap();
    let ws = tempfile::tempdir().unwrap();
    let dirs = DataDirs::at(data.path());
    dirs.ensure().unwrap();
    {
        let st = Store::open(&dirs.db_file()).unwrap();
        // Seed 10 open proposals (future expiry) so filtered open reads return realistic rows.
        for i in 0..10usize {
            st.proposal_insert(&Proposal {
                id: format!("prp_open_{i:03}"),
                kind: "proposal".into(),
                title: format!("Proposta aperta {i}"),
                noticed: format!("Elemento rilevato {i}"),
                instruction: format!("Controlla elemento {i}"),
                source: format!("bench:open:{i}"),
                agent_id: "operator".into(),
                status: "open".into(),
                created_at: "2026-01-01T10:00:00Z".into(),
                expires_at: "2099-01-01T00:00:00Z".into(),
                decided_at: None,
                run_id: None,
                session_id: None,
            })
            .unwrap();
        }
        // Seed 50 approved proposals backed by non-terminal bg_task records so every iteration refreshes all 50.
        for i in 0..50usize {
            let pid = format!("prp_appr_{i:03}");
            st.proposal_insert(&Proposal {
                id: pid.clone(),
                kind: "proposal".into(),
                title: format!("Proposta approvata {i}"),
                noticed: format!("Elemento approvato {i}"),
                instruction: format!("Esegui attivita {i}"),
                source: format!("bench:approved:{i}"),
                agent_id: "operator".into(),
                status: "approved".into(),
                created_at: "2026-01-01T10:00:00Z".into(),
                expires_at: "2099-01-01T00:00:00Z".into(),
                decided_at: Some("2026-01-01T10:05:00Z".into()),
                run_id: Some(format!("run_appr_{i:03}")),
                session_id: Some(format!("ses_appr_{i:03}")),
            })
            .unwrap();
        }
        // Seed 100 bg_task documents (50 linked to the approved proposals + 50 finished user tasks),
        // each carrying notes and instructions similar to KEEP_FINISHED workloads.
        for i in 0..100usize {
            let linked = i < 50;
            let notes = (0..20usize)
                .map(|n| TaskNote {
                    at: "2026-01-01T10:10:00Z".into(),
                    text: format!("Nota operativa {n} del lavoro {i}: verifica completata sul documento."),
                })
                .collect();
            let instructions = (0..10usize)
                .map(|k| TaskInstruction {
                    id: format!("ins_{i:03}_{k:02}"),
                    text: format!("Istruzione aggiuntiva {k} per il lavoro {i}."),
                    source: "user".into(),
                    created_at: "2026-01-01T10:10:00Z".into(),
                    status: "delivered".into(),
                    delivered_at: Some("2026-01-01T10:11:00Z".into()),
                    delivered_in: Some(1),
                    note: None,
                })
                .collect();
            let task = BackgroundTask {
                id: format!("tsk_{i:03}"),
                title: format!("Lavoro {i}"),
                instruction: format!("Esegui attivita {i}"),
                agent_id: "operator".into(),
                session_id: format!("ses_tsk_{i:03}"),
                origin: if linked { "proposal" } else { "user" }.into(),
                proposal_id: linked.then(|| format!("prp_appr_{i:03}")),
                status: if linked { "paused" } else { "succeeded" }.into(),
                segments: 2,
                notes,
                instructions,
                created_at: "2026-01-01T10:05:00Z".into(),
                updated_at: "2026-01-01T10:15:00Z".into(),
                ..Default::default()
            };
            st.put_doc("bg_task", &task.id, &task).unwrap();
        }
    }
    let engine = rt.block_on(async {
        Engine::new(EngineOptions {
            data_dir: Some(data.path().to_path_buf()),
            workspace_root: Some(ws.path().to_path_buf()),
            mode: "embedded".into(),
            offline: true,
            ..Default::default()
        })
        .await
        .unwrap()
    });
    assert_eq!(engine.proposals(None, None).unwrap().len(), 60);
    assert_eq!(engine.proposals(Some("open"), Some("proposal")).unwrap().len(), 10);

    let mut g = c.benchmark_group("proposals_refresh");
    g.sample_size(20);
    g.bench_function("all_50_approved_100_tasks", |b| b.iter(|| black_box(engine.proposals(None, None).unwrap())));
    g.bench_function("open_proposals_50_approved_100_tasks", |b| {
        b.iter(|| black_box(engine.proposals(Some("open"), Some("proposal")).unwrap()))
    });
    g.finish();
}

criterion_group!(
    benches,
    kb_search,
    kb_ingest,
    chunker,
    store,
    route_message,
    session_images,
    attachments,
    models_hot_paths,
    memory_semantic_search,
    run_lifecycle,
    chat_io_bulk,
    turn_versions,
    proposals_refresh
);
criterion_main!(benches);
