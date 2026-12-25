//! Agentic layer (architecture §5): the agent loop and its policy, hooks, skills and helpers.

pub mod a2ui;
pub mod budget;
pub mod code;
pub mod fallback;
pub mod harness_tree;
pub mod hooks;
pub mod internal;
pub mod narrow;
pub mod policy;
pub mod roles;
pub mod runner;
pub mod schema;
pub mod shellparse;
pub mod skills;
pub mod team;
pub mod think;
pub mod thinking;

pub use budget::RunBudget;
pub use hooks::{CompiledHooks, HookConfig};
pub use internal::{internal_tools, InternalTool};
pub use narrow::{narrow_sandbox, narrow_tools, narrow_tools_delegating};
pub use policy::{Decision, Policy, PolicyRule};
pub use runner::{
    summary_history_msgs, to_msgs, user_msg, AgentRunner, Checkpoint, CompactionResult, HybridConfig, KbToolResult, RunEnd, RunHost,
    RunInput, RunOutcome, UserExtra, CITATIONS_EVENT, CLOUD_BUDGET_EVENT, ESCALATION_EVENT, INSTRUCTION_NAME,
};
pub use skills::Skill;

#[cfg(test)]
mod tests_roles;

#[cfg(test)]
pub(crate) mod tests_support {
    pub use super::tests::TestHost;
    pub use super::tests::{input, setup};
}

#[cfg(test)]
mod tests {
    use super::*;
    use aiw_core::api::{AgentProfile, ApprovalRequest, AuditEntry, ChatMessage, InferenceParams, InferenceProfile};
    use aiw_core::events::AgEvent;
    use aiw_core::Result;
    use aiw_runtimes::{ChatBackend, ChatDelta, ScriptedBackend};
    use aiw_tools::{ToolContext, ToolRegistry};
    use async_trait::async_trait;
    use serde_json::json;
    use std::collections::HashSet;
    use std::sync::{Arc, Mutex};

    pub struct TestHost {
        pub(crate) backend: ScriptedBackend,
        tools: Arc<ToolRegistry>,
        pub(crate) events: Mutex<Vec<AgEvent>>,
        /// Pause inside `subagent`, to tell parallel runs from sequential ones.
        pub(crate) subagent_delay_ms: std::sync::atomic::AtomicU64,
        /// The run ids the runner gave to the sub-agents.
        pub(crate) sub_runs: Mutex<Vec<String>>,
        approve: bool,
        audits: Mutex<Vec<AuditEntry>>,
        /// Tests that need a backend which can fail put it here instead of the scripted one.
        pub(crate) replacement: Mutex<Option<Arc<dyn ChatBackend>>>,
        /// Backends by model name (roles tests): a profile whose model is listed gets its own.
        pub(crate) by_model: Mutex<std::collections::HashMap<String, ScriptedBackend>>,
        /// Models whose backend cannot be started.
        pub(crate) unavailable: Mutex<HashSet<String>>,
        /// Tools the host refuses before anything else (`refuse_tool`), with the reason it gives.
        pub(crate) refused: Mutex<std::collections::HashMap<String, String>>,
        /// What the host answers at the turn boundaries, in order (`checkpoint`); an empty queue answers «nothing».
        pub(crate) checkpoints: Mutex<std::collections::VecDeque<crate::Checkpoint>>,
        /// How many messages the run had produced at each boundary it was asked at.
        pub(crate) boundaries: Mutex<Vec<usize>>,
        /// Additional runtime IDs (e.g. non-loopback sidecars) that this test host treats as remote.
        pub(crate) remote_runtimes: Mutex<HashSet<String>>,
        /// Runtime IDs that advertise `"grammar"` capability in this test host.
        pub(crate) grammar_runtimes: Mutex<HashSet<String>>,
        /// Approval requests received by `approve`.
        pub(crate) approval_requests: Mutex<Vec<ApprovalRequest>>,
    }

    #[async_trait]
    impl RunHost for TestHost {
        fn emit(&self, _run_id: &str, ev: AgEvent) {
            self.events.lock().unwrap().push(ev);
        }
        async fn approve(&self, req: ApprovalRequest) -> bool {
            self.approval_requests.lock().unwrap().push(req);
            self.approve
        }
        fn audit(&self, e: AuditEntry) {
            self.audits.lock().unwrap().push(e);
        }
        fn is_remote_runtime(&self, runtime_id: &str) -> bool {
            matches!(runtime_id, "remote-openai" | "aiw-peer") || self.remote_runtimes.lock().unwrap().contains(runtime_id)
        }
        fn supports_grammar(&self, runtime_id: &str) -> bool {
            self.grammar_runtimes.lock().unwrap().contains(runtime_id)
        }
        async fn backend(&self, p: &InferenceProfile) -> Result<Arc<dyn ChatBackend>> {
            if self.unavailable.lock().unwrap().contains(&p.model) {
                return Err(aiw_core::Error::Runtime(format!("{} non parte", p.model)));
            }
            if let Some(b) = self.by_model.lock().unwrap().get(&p.model).cloned() {
                return Ok(Arc::new(b));
            }
            if let Some(b) = self.replacement.lock().unwrap().clone() {
                return Ok(b);
            }
            Ok(Arc::new(self.backend.clone()))
        }
        fn tools(&self) -> Arc<ToolRegistry> {
            self.tools.clone()
        }
        fn skills(&self) -> Vec<Skill> {
            vec![]
        }
        async fn subagent(&self, _p: &RunInput, agent: &str, task: &str, run_id: &str) -> Result<String> {
            self.sub_runs.lock().unwrap().push(run_id.to_string());
            let delay = self.subagent_delay_ms.load(std::sync::atomic::Ordering::Relaxed);
            if delay > 0 {
                tokio::time::sleep(std::time::Duration::from_millis(delay)).await;
            }
            Ok(format!("{agent} ha svolto: {task}"))
        }
        fn refuse_tool(&self, _run_id: &str, tool: &str) -> Option<String> {
            self.refused.lock().unwrap().get(tool).cloned()
        }
        async fn checkpoint(&self, _input: &RunInput, new_messages: &[aiw_core::api::ChatMessage]) -> crate::Checkpoint {
            self.boundaries.lock().unwrap().push(new_messages.len());
            self.checkpoints.lock().unwrap().pop_front().unwrap_or_default()
        }
    }

    pub fn setup(turns: Vec<Vec<ChatDelta>>, approve: bool) -> (Arc<TestHost>, tempfile::TempDir) {
        let reg = ToolRegistry::default();
        for t in aiw_tools::fs::tools() {
            reg.register(t);
        }
        reg.register(Arc::new(aiw_tools::shell::ShellTool));
        let host = Arc::new(TestHost {
            backend: ScriptedBackend::new(turns),
            tools: Arc::new(reg),
            events: Mutex::new(vec![]),
            subagent_delay_ms: Default::default(),
            sub_runs: Default::default(),
            approve,
            audits: Mutex::new(vec![]),
            replacement: Mutex::new(None),
            by_model: Default::default(),
            unavailable: Default::default(),
            refused: Default::default(),
            checkpoints: Default::default(),
            boundaries: Default::default(),
            remote_runtimes: Default::default(),
            grammar_runtimes: Default::default(),
            approval_requests: Default::default(),
        });
        (host, tempfile::tempdir().unwrap())
    }

    pub fn input(dir: &std::path::Path, mode: &str) -> RunInput {
        RunInput {
            run_id: "run_1".into(),
            thread_id: "ses_1".into(),
            agent: AgentProfile {
                id: "op".into(),
                name: "Operatore".into(),
                description: String::new(),
                inference_profile: "p".into(),
                system_prompt: String::new(),
                tools: vec!["*".into()],
                mode: mode.into(),
                sandbox: "workspace-write".into(),
                max_turns: 8,
                output_schema: None,
                budget: None,
                candidate_profiles: vec![],
                roles: None,
                knowledge: vec![],
                delegate_tools: vec![],
                isolation: None,
                harness: None,
                inference_overrides: None,
            },
            profile: InferenceProfile {
                id: "p".into(),
                name: "p".into(),
                description: None,
                runtime_id: "scripted".into(),
                model: "scripted".into(),
                params: InferenceParams { context: Some(8192), ..Default::default() },
            },
            history: vec![],
            history_seqs: vec![],
            user_msg_seq: 0,
            user_input: "Fai il lavoro".into(),
            user_extra: Default::default(),
            system_extra: vec![],
            tool_ctx: ToolContext::new("run_1", dir.to_path_buf()),
            policy: Policy::new(mode, vec![], true),
            hooks: vec![],
            compact_at: 0.8,
            depth: 0,
            session_allow: Arc::new(Mutex::new(HashSet::new())),
            subagents: vec![("planner".into(), "pianifica".into())],
            max_parallel_subagents: 3,
            budget: Arc::new(RunBudget::unlimited()),
            in_team: false,
            shared: Default::default(),
            root_run: "run_1".into(),
            thinking: None,
            web_search: None,
            roles: None,
            hybrid: None,
            knowledge_collections: None,
            response_format: None,
        }
    }

    /// Did the run ask the person to confirm a tool call (an `aiw.approval_request` event)?
    fn asked_for_a_confirmation(h: &TestHost) -> bool {
        h.events.lock().unwrap().iter().any(|e| matches!(e, AgEvent::Custom { name, .. } if name == "aiw.approval_request"))
    }

    fn types(h: &TestHost) -> Vec<String> {
        h.events.lock().unwrap().iter().map(|e| serde_json::to_value(e).unwrap()["type"].as_str().unwrap().to_string()).collect()
    }

    #[tokio::test]
    async fn the_host_may_stop_a_run_between_two_turns_and_the_run_ends_clean() {
        let (host, dir) = setup(
            vec![
                ScriptedBackend::tool_turn("c1", "list_dir", json!({"path": "."})),
                ScriptedBackend::tool_turn("c2", "list_dir", json!({"path": "."})),
                ScriptedBackend::text_turn("non arriva"),
            ],
            true,
        );
        // Nothing at the first boundary, a stop at the second.
        host.checkpoints
            .lock()
            .unwrap()
            .extend([crate::Checkpoint::default(), crate::Checkpoint { stop: Some("pausa".into()), instructions: vec![] }]);
        let (out, res) = AgentRunner::run_partial(input(dir.path(), "ask"), host.clone()).await;
        res.unwrap();
        assert_eq!(out.ended, crate::RunEnd::Stopped);
        // The first step is whole (its call and its answer), the second never started: no model call after the stop.
        assert_eq!(out.new_messages.iter().map(|m| m.role.as_str()).collect::<Vec<_>>(), ["user", "assistant", "tool"]);
        assert_eq!(host.backend.requests.lock().unwrap().len(), 1);
        assert_eq!(*host.boundaries.lock().unwrap(), vec![1, 3], "asked at the start (user message only) and after the first step");
        let events = host.events.lock().unwrap();
        assert!(events.iter().any(|e| matches!(e, AgEvent::Custom { name, value } if name == "aiw.stopped" && value["reason"] == "pausa")));
        assert!(matches!(events.last(), Some(AgEvent::RunFinished { .. })), "it ends as a finished run, not an error");
    }

    #[tokio::test]
    async fn what_the_person_said_meanwhile_reaches_the_model_as_a_stored_user_message() {
        let (host, dir) = setup(
            vec![ScriptedBackend::tool_turn("c1", "list_dir", json!({"path": "."})), ScriptedBackend::text_turn("Fatto, in tono formale.")],
            true,
        );
        host.checkpoints
            .lock()
            .unwrap()
            .extend([crate::Checkpoint::default(), crate::Checkpoint { stop: None, instructions: vec!["  Sii formale  ".into()] }]);
        let out = AgentRunner::run(input(dir.path(), "ask"), host.clone()).await.unwrap();
        assert_eq!(out.ended, crate::RunEnd::Finished);
        let note = out.new_messages.iter().find(|m| m.name.as_deref() == Some(crate::INSTRUCTION_NAME)).expect("the instruction is stored");
        assert_eq!((note.role.as_str(), note.content.as_str()), ("user", "[Istruzione dell'utente, arrivata mentre lavoravi] Sii formale"));
        let reqs = host.backend.requests.lock().unwrap();
        let last = reqs[1].messages.last().unwrap().text();
        assert!(last.contains("Sii formale"), "{last}");
    }

    #[tokio::test]
    async fn a_run_asks_the_host_only_at_the_top_level_and_the_ending_says_why() {
        // A sub-agent run (depth > 0) is never stopped from outside the way a task is.
        let (host, dir) = setup(vec![ScriptedBackend::text_turn("Ciao.")], true);
        let mut sub = input(dir.path(), "ask");
        sub.depth = 1;
        host.checkpoints.lock().unwrap().push_back(crate::Checkpoint { stop: Some("pausa".into()), instructions: vec![] });
        let out = AgentRunner::run(sub, host.clone()).await.unwrap();
        assert_eq!(out.ended, crate::RunEnd::Finished);
        assert!(host.boundaries.lock().unwrap().is_empty());
        // The ending that is not a plain answer says so: the turn limit and the budget.
        let (host, dir) = setup(vec![ScriptedBackend::tool_turn("c1", "list_dir", json!({"path": "."}))], true);
        let mut limited = input(dir.path(), "ask");
        limited.agent.max_turns = 1;
        assert_eq!(AgentRunner::run(limited, host).await.unwrap().ended, crate::RunEnd::TurnLimit);
        let (host, dir) = setup(vec![ScriptedBackend::text_turn("mai")], true);
        let mut spent = input(dir.path(), "ask");
        spent.budget = std::sync::Arc::new(crate::RunBudget::new(None, Some(0), None));
        assert_eq!(AgentRunner::run(spent, host).await.unwrap().ended, crate::RunEnd::Budget);
    }

    #[tokio::test]
    async fn read_tool_then_answer() {
        let (host, dir) = setup(
            vec![ScriptedBackend::tool_turn("c1", "list_dir", json!({"path": "."})), ScriptedBackend::text_turn("La cartella è vuota.")],
            true,
        );
        std::fs::write(dir.path().join("a.txt"), "x").unwrap();
        let out = AgentRunner::run(input(dir.path(), "ask"), host.clone()).await.unwrap();
        assert_eq!(out.final_text, "La cartella è vuota.");
        assert_eq!(out.new_messages.iter().map(|m| m.role.as_str()).collect::<Vec<_>>(), vec!["user", "assistant", "tool", "assistant"]);
        assert!(out.new_messages[2].content.contains("a.txt"));
        let t = types(&host);
        assert_eq!(t.first().unwrap(), "RUN_STARTED");
        assert_eq!(t.last().unwrap(), "RUN_FINISHED");
        for needed in [
            "TOOL_CALL_START",
            "TOOL_CALL_ARGS",
            "TOOL_CALL_END",
            "TOOL_CALL_RESULT",
            "TEXT_MESSAGE_START",
            "TEXT_MESSAGE_CONTENT",
            "TEXT_MESSAGE_END",
            "STATE_SNAPSHOT",
        ] {
            assert!(t.contains(&needed.to_string()), "missing {needed}: {t:?}");
        }
        // the tool definitions were sent to the model
        let reqs = host.backend.requests.lock().unwrap();
        assert!(reqs[0].tools.iter().any(|t| t.function.name == "list_dir"));
        assert!(reqs[1].messages.iter().any(|m| m.role == "tool"));
    }

    #[tokio::test]
    async fn writes_need_approval_in_ask_mode() {
        let turns = || {
            vec![
                ScriptedBackend::tool_turn("c1", "write_file", json!({"path": "out.txt", "content": "ciao"})),
                ScriptedBackend::text_turn("ok"),
            ]
        };
        let (host, dir) = setup(turns(), false);
        AgentRunner::run(input(dir.path(), "ask"), host.clone()).await.unwrap();
        assert!(!dir.path().join("out.txt").exists(), "denied write must not happen");
        assert!(types(&host).contains(&"CUSTOM".to_string()), "approval request emitted");
        assert!(host.audits.lock().unwrap().iter().any(|a| a.decision.as_deref() == Some("rejected")));

        let (host, dir) = setup(turns(), true);
        AgentRunner::run(input(dir.path(), "ask"), host.clone()).await.unwrap();
        assert_eq!(std::fs::read_to_string(dir.path().join("out.txt")).unwrap(), "ciao");
    }

    #[tokio::test]
    async fn plan_mode_denies_side_effects_without_asking() {
        let (host, dir) = setup(
            vec![ScriptedBackend::tool_turn("c1", "shell", json!({"command": "touch x"})), ScriptedBackend::text_turn("Ecco il piano")],
            true,
        );
        let out = AgentRunner::run(input(dir.path(), "plan"), host.clone()).await.unwrap();
        assert!(out.new_messages[2].content.contains("Negato dalla policy"));
        assert!(!dir.path().join("x").exists());
        assert!(!host.events.lock().unwrap().iter().any(|e| matches!(e, AgEvent::Custom { name, .. } if name == "aiw.approval_request")));
    }

    #[tokio::test]
    async fn a_tool_the_host_refuses_is_denied_before_the_policy_asks_anybody() {
        let turns = || {
            vec![
                ScriptedBackend::tool_turn("c1", "write_file", json!({"path": "out.txt", "content": "ciao"})),
                ScriptedBackend::text_turn("ok"),
            ]
        };
        // `ask` mode would open a confirmation (the host says yes to it): the refusal comes first, nobody is asked.
        let (host, dir) = setup(turns(), true);
        host.refused.lock().unwrap().insert("write_file".into(), "Qui non si può.".into());
        let out = AgentRunner::run(input(dir.path(), "ask"), host.clone()).await.unwrap();
        assert!(!dir.path().join("out.txt").exists(), "the refused call did not run");
        assert_eq!(out.new_messages[2].content, "ERRORE: Negato: Qui non si può.");
        // A refusal is final: the self-check at the end of the run does not hand it back with «correggi la chiamata e riprova».
        assert_eq!(out.final_text, "ok");
        assert!(
            !out.new_messages.iter().any(|m| m.content.contains("Controllo automatico")),
            "{:?}",
            out.new_messages.iter().map(|m| &m.content).collect::<Vec<_>>()
        );
        assert!(!asked_for_a_confirmation(&host), "no approval request: {:?}", types(&host));
        {
            let audits = host.audits.lock().unwrap();
            let mine: Vec<_> = audits.iter().filter(|a| a.tool.as_deref() == Some("write_file")).collect();
            assert_eq!(mine.len(), 1, "{mine:?}");
            assert_eq!((mine[0].decision.as_deref(), mine[0].detail.as_str()), (Some("deny"), "Qui non si può."));
        }

        // The same call, not refused: the confirmation is asked and the file is written (the refusal changes nothing else).
        let (host, dir) = setup(turns(), true);
        AgentRunner::run(input(dir.path(), "ask"), host.clone()).await.unwrap();
        assert!(asked_for_a_confirmation(&host));
        assert_eq!(std::fs::read_to_string(dir.path().join("out.txt")).unwrap(), "ciao");
    }

    #[tokio::test]
    async fn the_refusal_of_one_tool_leaves_the_other_tools_alone() {
        let (host, dir) = setup(
            vec![
                ScriptedBackend::tool_turn("c1", "shell", json!({"command": "echo no"})),
                ScriptedBackend::tool_turn("c2", "list_dir", json!({"path": "."})),
                ScriptedBackend::text_turn("fatto"),
            ],
            true,
        );
        std::fs::write(dir.path().join("a.txt"), "x").unwrap();
        host.refused.lock().unwrap().insert("shell".into(), "Niente shell.".into());
        let out = AgentRunner::run(input(dir.path(), "ask"), host.clone()).await.unwrap();
        let tools: Vec<&str> = out.new_messages.iter().filter(|m| m.role == "tool").map(|m| m.content.as_str()).collect();
        assert_eq!(tools.len(), 2, "{tools:?}");
        assert_eq!(tools[0], "ERRORE: Negato: Niente shell.");
        assert!(tools[1].contains("a.txt"), "{}", tools[1]);
        assert_eq!(out.final_text, "fatto");
    }

    #[tokio::test]
    async fn todo_and_subagent_and_text_fallback() {
        let turns = vec![
            ScriptedBackend::tool_turn("c1", "todo", json!({"todos": [{"content": "Leggere", "status": "in_progress"}]})),
            ScriptedBackend::tool_turn("c2", "agent", json!({"agent": "planner", "task": "fai un piano"})),
            vec![
                ChatDelta::Text(
                    "<think>uso un tool</think>Controllo.<tool_call>{\"name\": \"list_dir\", \"arguments\": {\"path\": \".\"}}</tool_call>"
                        .into(),
                ),
                ChatDelta::Done { finish_reason: Some("stop".into()) },
            ],
            ScriptedBackend::text_turn("Finito"),
        ];
        let (host, dir) = setup(turns, true);
        let out = AgentRunner::run(input(dir.path(), "ask"), host.clone()).await.unwrap();
        assert_eq!(out.final_text, "Finito");
        let evs = host.events.lock().unwrap();
        assert!(evs
            .iter()
            .any(|e| matches!(e, AgEvent::StateSnapshot { snapshot } if snapshot.todos.as_ref().map(|t| t.len()) == Some(1))));
        assert!(evs.iter().any(|e| matches!(e, AgEvent::SubagentFinished { result: Some(r), .. } if r.contains("planner ha svolto"))));
        assert!(evs.iter().any(|e| matches!(e, AgEvent::ReasoningMessageContent { delta, .. } if delta.contains("uso un tool"))));
        assert!(out.new_messages.iter().any(|m| m.role == "tool" && m.name.as_deref() == Some("list_dir")), "text tool call executed");
    }

    #[tokio::test]
    async fn apple_style_text_calls_run_and_are_not_shown() {
        let turns = vec![
            vec![
                ChatDelta::Text("{tool_".into()),
                ChatDelta::Text("call}{\"name\": \"list_dir\", \"path\": \".\"}".into()),
                ChatDelta::Done { finish_reason: Some("stop".into()) },
            ],
            // Bare JSON call, no tag at all.
            vec![
                ChatDelta::Text("{\"name\": \"list_dir\", \"arguments\": {\"path\": \".\"}}".into()),
                ChatDelta::Done { finish_reason: Some("stop".into()) },
            ],
            ScriptedBackend::text_turn("Finito"),
        ];
        let (host, dir) = setup(turns, true);
        let out = AgentRunner::run(input(dir.path(), "ask"), host.clone()).await.unwrap();
        assert_eq!(out.final_text, "Finito");
        assert_eq!(out.new_messages.iter().filter(|m| m.role == "tool" && m.name.as_deref() == Some("list_dir")).count(), 2);
        let evs = host.events.lock().unwrap();
        assert!(!evs
            .iter()
            .any(|e| matches!(e, AgEvent::TextMessageContent { delta, .. } if delta.contains("tool_call") || delta.contains("\"name\""))));
    }

    #[tokio::test]
    async fn render_ui_emits_a2ui_messages() {
        let ui = json!({"surfaceId": "scelta", "components": [
            {"id": "root", "component": "Column", "children": ["q", "ok"]},
            {"id": "q", "component": "ChoicePicker", "label": "Formato", "options": [{"label": "PDF", "value": "pdf"}], "value": {"path": "/fmt"}},
            {"id": "ok", "component": "Button", "label": "Avanti", "action": {"event": {"name": "scegli", "context": {"fmt": {"path": "/fmt"}}}}}
        ], "data": {"fmt": ["pdf"]}});
        let turns = vec![
            ScriptedBackend::tool_turn("c1", "render_ui", json!({"components": [{"id": "x", "component": "Text", "text": "no root"}]})),
            ScriptedBackend::tool_turn("c2", "render_ui", ui),
            ScriptedBackend::text_turn("Scegli il formato."),
        ];
        let (host, dir) = setup(turns, true);
        let out = AgentRunner::run(input(dir.path(), "ask"), host.clone()).await.unwrap();
        assert_eq!(out.final_text, "Scegli il formato.");
        let tools: Vec<&ChatMessage> = out.new_messages.iter().filter(|m| m.role == "tool").collect();
        assert!(tools[0].content.starts_with("ERRORE") && tools[0].content.contains("root"), "{}", tools[0].content);
        assert!(tools[1].content.contains("mostrata all'utente"));
        let evs = host.events.lock().unwrap();
        let surface = evs.iter().find_map(|e| match e {
            AgEvent::Custom { name, value } if name == a2ui::EVENT => Some(value.clone()),
            _ => None,
        });
        let surface = surface.expect("a2ui event");
        assert_eq!(surface["surfaceId"], "scelta");
        assert_eq!(surface["messages"].as_array().unwrap().len(), 3);
        // the tool is offered and documented in the system prompt
        let reqs = host.backend.requests.lock().unwrap();
        assert!(reqs[0].tools.iter().any(|t| t.function.name == "render_ui"));
        assert!(reqs[0].messages[0].text().contains("A2UI"));
    }

    #[tokio::test]
    async fn code_mode_runs_tools_through_policy() {
        let script = r#"
            let listing = tool("list_dir", #{path: "."});
            let n = listing.split("\n").filter(|l| l.contains(".txt")).len();
            let w = "ok";
            try { tool("write_file", #{path: "x.txt", content: "no"}); } catch (e) { w = `${e}`; }
            `txt: ${n}; scrittura: ${w}`
        "#;
        let turns = vec![ScriptedBackend::tool_turn("c1", "code", json!({"script": script})), ScriptedBackend::text_turn("Fatto")];
        let (host, dir) = setup(turns, true);
        std::fs::write(dir.path().join("a.txt"), "1").unwrap();
        std::fs::write(dir.path().join("b.txt"), "2").unwrap();
        // Plan mode: reads are allowed, the write inside the script is denied by policy.
        let out = AgentRunner::run(input(dir.path(), "plan"), host.clone()).await.unwrap();
        let result = out.new_messages.iter().find(|m| m.role == "tool").unwrap();
        assert!(result.content.contains("txt: 2"), "{}", result.content);
        assert!(result.content.contains("Negato dalla policy"), "{}", result.content);
        assert!(!dir.path().join("x.txt").exists());
        let evs = host.events.lock().unwrap();
        let nested: Vec<String> = evs
            .iter()
            .filter_map(|e| match e {
                AgEvent::ToolCallStart { tool_call_name, .. } => Some(tool_call_name.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(nested, vec!["code", "list_dir", "write_file"]);
    }

    #[tokio::test]
    async fn self_check_hands_back_unretried_errors() {
        let turns = vec![
            ScriptedBackend::tool_turn("c1", "write_file", json!({"path": "note.md", "content": "- nuova"})),
            ScriptedBackend::text_turn("Fatto, ho aggiunto la riga."),
            ScriptedBackend::tool_turn("c2", "write_file", json!({"path": "note.md", "content": "- nuova", "append": true})),
            ScriptedBackend::text_turn("Ora la riga è in fondo al file."),
        ];
        let (host, dir) = setup(turns, true);
        std::fs::write(dir.path().join("note.md"), "Note:\n").unwrap();
        let mut inp = input(dir.path(), "auto");
        inp.tool_ctx.require_read_before_overwrite = true;
        let out = AgentRunner::run(inp, host.clone()).await.unwrap();
        assert_eq!(out.final_text, "Ora la riga è in fondo al file.");
        assert_eq!(std::fs::read_to_string(dir.path().join("note.md")).unwrap(), "Note:\n- nuova");
        let note = out.new_messages.iter().find(|m| m.name.as_deref() == Some(runner::SELF_CHECK_NAME)).expect("self-check note");
        assert_eq!(note.role, "user");
        assert!(note.content.contains("write_file"));
        assert!(host.events.lock().unwrap().iter().any(|e| matches!(e, AgEvent::Custom { name, .. } if name == "aiw.self_check")));
    }

    fn thinking_of(host: &TestHost) -> Vec<Option<(bool, bool)>> {
        host.backend.requests.lock().unwrap().iter().map(|r| r.thinking.map(|t| (t.enabled, t.deep))).collect()
    }

    #[tokio::test]
    async fn auto_thinks_on_the_first_call_and_not_after_successful_tool_results() {
        let turns = vec![ScriptedBackend::tool_turn("c1", "list_dir", json!({"path": "."})), ScriptedBackend::text_turn("Vuota.")];
        let (host, dir) = setup(turns, true);
        let mut inp = input(dir.path(), "ask");
        inp.thinking = Some(aiw_core::api::ThinkingMode::Auto);
        AgentRunner::run(inp, host.clone()).await.unwrap();
        assert_eq!(thinking_of(&host), vec![Some((true, false)), Some((false, false))]);
    }

    #[tokio::test]
    async fn auto_thinks_again_after_a_tool_error_and_a_failed_self_check() {
        let turns = vec![
            ScriptedBackend::tool_turn("c1", "write_file", json!({"path": "note.md", "content": "- nuova"})),
            ScriptedBackend::text_turn("Fatto, ho aggiunto la riga."),
            ScriptedBackend::tool_turn("c2", "write_file", json!({"path": "note.md", "content": "- nuova", "append": true})),
            ScriptedBackend::text_turn("Ora la riga è in fondo al file."),
        ];
        let (host, dir) = setup(turns, true);
        std::fs::write(dir.path().join("note.md"), "Note:\n").unwrap();
        let mut inp = input(dir.path(), "auto");
        inp.tool_ctx.require_read_before_overwrite = true;
        inp.thinking = Some(aiw_core::api::ThinkingMode::Auto);
        AgentRunner::run(inp, host.clone()).await.unwrap();
        // 1 first call · 2 after the tool error · 3 after the failed self-check · 4 after a good result
        assert_eq!(thinking_of(&host), vec![Some((true, false)), Some((true, false)), Some((true, false)), Some((false, false))]);
    }

    #[tokio::test]
    async fn off_and_deep_do_not_depend_on_the_turn_and_no_mode_sends_nothing() {
        for (mode, want) in [
            (Some(aiw_core::api::ThinkingMode::Off), Some((false, false))),
            (Some(aiw_core::api::ThinkingMode::Deep), Some((true, true))),
            (None, None),
        ] {
            let turns = vec![ScriptedBackend::tool_turn("c1", "list_dir", json!({"path": "."})), ScriptedBackend::text_turn("Vuota.")];
            let (host, dir) = setup(turns, true);
            let mut inp = input(dir.path(), "ask");
            inp.thinking = mode;
            AgentRunner::run(inp, host.clone()).await.unwrap();
            assert_eq!(thinking_of(&host), vec![want, want], "{mode:?}");
        }
    }

    /// Returns images like `browser_screenshot` and the `computer_*` tools do.
    struct FakeShot;
    #[async_trait]
    impl aiw_tools::Tool for FakeShot {
        fn name(&self) -> &str {
            "fake_screenshot"
        }
        fn description(&self) -> &str {
            "screenshot finto"
        }
        fn parameters(&self) -> serde_json::Value {
            json!({"type": "object", "properties": {}})
        }
        fn risk(&self) -> aiw_tools::Risk {
            aiw_tools::Risk::Read
        }
        async fn call(&self, _args: serde_json::Value, _ctx: &ToolContext) -> Result<aiw_tools::ToolOutput> {
            Ok(aiw_tools::ToolOutput {
                content: "Screenshot allegato.".into(),
                images: vec![
                    "data:image/png;base64,iVBORw0KGgo=".into(),
                    "data:image/jpeg;base64,/9j/4AAQ".into(),
                    "https://example.org/not-a-data-url.png".into(),
                ],
                is_error: false,
            })
        }
    }

    /// Cancels the run, as the kill switch or the stop button would, while it executes.
    struct Canceller;
    #[async_trait]
    impl aiw_tools::Tool for Canceller {
        fn name(&self) -> &str {
            "stopper"
        }
        fn description(&self) -> &str {
            "annulla il run"
        }
        fn parameters(&self) -> serde_json::Value {
            json!({"type": "object", "properties": {}})
        }
        fn risk(&self) -> aiw_tools::Risk {
            aiw_tools::Risk::Write
        }
        async fn call(&self, _args: serde_json::Value, ctx: &ToolContext) -> Result<aiw_tools::ToolOutput> {
            ctx.cancel.cancel();
            Ok(aiw_tools::ToolOutput::text("fatto"))
        }
    }

    /// A backend whose turns may break half way.
    struct Flaky(Mutex<std::collections::VecDeque<Vec<Result<ChatDelta>>>>);
    #[async_trait]
    impl ChatBackend for Flaky {
        async fn list_models(&self) -> Result<Vec<String>> {
            Ok(vec!["flaky".into()])
        }
        async fn chat(
            &self,
            _req: aiw_runtimes::ChatRequest,
            _cancel: tokio_util::sync::CancellationToken,
        ) -> Result<aiw_runtimes::DeltaStream> {
            use futures::StreamExt;
            let turn = self.0.lock().unwrap().pop_front().unwrap_or_default();
            Ok(futures::stream::iter(turn).boxed())
        }
    }

    fn image_values(h: &TestHost) -> Vec<(usize, serde_json::Value)> {
        h.events
            .lock()
            .unwrap()
            .iter()
            .enumerate()
            .filter_map(|(i, e)| match e {
                AgEvent::Custom { name, value } if name == "aiw.image" => Some((i, value.clone())),
                _ => None,
            })
            .collect()
    }

    #[tokio::test]
    async fn tool_images_reach_the_ui_as_aiw_image_events() {
        let (host, dir) = setup(
            vec![ScriptedBackend::tool_turn("c1", "fake_screenshot", json!({})), ScriptedBackend::text_turn("Vedo la pagina.")],
            true,
        );
        host.tools.register(Arc::new(FakeShot));
        AgentRunner::run(input(dir.path(), "ask"), host.clone()).await.unwrap();

        let imgs = image_values(&host);
        assert_eq!(imgs.len(), 2, "one event per data URL image, the plain URL is skipped: {imgs:?}");
        assert_eq!(imgs[0].1, json!({"toolCallId": "c1", "mime": "image/png", "data": "iVBORw0KGgo="}));
        assert_eq!(imgs[1].1, json!({"toolCallId": "c1", "mime": "image/jpeg", "data": "/9j/4AAQ"}));
        // Right after the TOOL_CALL_RESULT of that call.
        let evs = host.events.lock().unwrap();
        let result_at = evs.iter().position(|e| matches!(e, AgEvent::ToolCallResult { tool_call_id, .. } if tool_call_id == "c1")).unwrap();
        assert_eq!((imgs[0].0, imgs[1].0), (result_at + 1, result_at + 2));
        // The model still gets the images as a message of its own.
        let reqs = host.backend.requests.lock().unwrap();
        let last = reqs[1].messages.last().unwrap();
        assert!(matches!(&last.content, Some(aiw_runtimes::MsgContent::Parts(p)) if p.len() >= 3), "{:?}", last.content);
    }

    #[tokio::test]
    async fn images_from_code_mode_calls_are_emitted_for_the_nested_call() {
        let script = r#"let r = tool("fake_screenshot", #{}); r"#;
        let (host, dir) =
            setup(vec![ScriptedBackend::tool_turn("c1", "code", json!({"script": script})), ScriptedBackend::text_turn("Ok")], true);
        host.tools.register(Arc::new(FakeShot));
        AgentRunner::run(input(dir.path(), "ask"), host.clone()).await.unwrap();
        let nested_id = host
            .events
            .lock()
            .unwrap()
            .iter()
            .find_map(|e| match e {
                AgEvent::ToolCallStart { tool_call_id, tool_call_name, .. } if tool_call_name == "fake_screenshot" => {
                    Some(tool_call_id.clone())
                }
                _ => None,
            })
            .expect("nested call");
        let imgs = image_values(&host);
        assert_eq!(imgs.len(), 2, "{imgs:?}");
        assert!(imgs.iter().all(|(_, v)| v["toolCallId"] == nested_id.as_str()));
    }

    #[tokio::test]
    async fn a_refusal_of_the_tool_itself_is_final_and_the_self_check_does_not_hand_it_back() {
        // `list_dir` on a folder outside the workspace is refused by the tool («è fuori dal workspace»), as in the
        // Mac App Store build, where the workspace is the app's own folder and Downloads is not part of it.
        let (host, dir) = setup(
            vec![
                ScriptedBackend::tool_turn("c1", "list_dir", json!({"path": "/"})),
                ScriptedBackend::text_turn("Non posso guardare fuori dalla cartella di lavoro."),
            ],
            true,
        );
        let out = AgentRunner::run(input(dir.path(), "ask"), host.clone()).await.unwrap();
        let tool = out.new_messages.iter().find(|m| m.role == "tool").unwrap().content.clone();
        assert!(tool.starts_with("ERRORE: Negato: ") && tool.contains("fuori dal workspace"), "{tool}");
        // A refusal is final: no note «Controllo automatico…» and no extra model turn to «correct» it.
        assert_eq!(out.final_text, "Non posso guardare fuori dalla cartella di lavoro.");
        let all: Vec<&str> = out.new_messages.iter().map(|m| m.content.as_str()).collect();
        assert!(!all.iter().any(|c| c.contains("Controllo automatico")), "{all:?}");
    }

    #[tokio::test]
    async fn a_failed_run_hands_back_what_it_did() {
        let (host, dir) = setup(vec![], true);
        std::fs::write(dir.path().join("a.txt"), "x").unwrap();
        *host.replacement.lock().unwrap() = Some(Arc::new(Flaky(Mutex::new(
            vec![
                ScriptedBackend::tool_turn("c1", "list_dir", json!({"path": "."})).into_iter().map(Ok).collect(),
                // The second turn dies after a few words.
                vec![
                    Ok(ChatDelta::Text("Ho letto la cartella e sto per".into())),
                    Err(aiw_core::Error::Runtime("connessione persa".into())),
                ],
            ]
            .into(),
        ))));
        let (out, res) = AgentRunner::run_partial(input(dir.path(), "ask"), host.clone()).await;
        assert!(matches!(res, Err(aiw_core::Error::Runtime(_))), "{res:?}");
        let roles: Vec<&str> = out.new_messages.iter().map(|m| m.role.as_str()).collect();
        assert_eq!(roles, vec!["user", "assistant", "tool", "assistant"], "{:?}", out.new_messages);
        assert!(out.new_messages[2].content.contains("a.txt"));
        assert_eq!(out.new_messages[3].content, "Ho letto la cartella e sto per");
        assert!(out.new_messages[3].tool_calls.is_none());
        {
            let evs = host.events.lock().unwrap();
            assert!(matches!(evs.last(), Some(AgEvent::RunError { code: Some(c), .. }) if c == "runtime"), "{:?}", evs.last());
        }
        // `run` keeps its contract: just the error.
        *host.replacement.lock().unwrap() = Some(Arc::new(Flaky(Mutex::new(vec![vec![Err(aiw_core::Error::Runtime("x".into()))]].into()))));
        assert!(AgentRunner::run(input(dir.path(), "ask"), host.clone()).await.is_err());
    }

    #[tokio::test]
    async fn a_cancelled_run_answers_every_tool_call_it_left_open() {
        let (host, dir) = setup(vec![], true);
        host.tools.register(Arc::new(Canceller));
        let both = vec![
            ChatDelta::ToolCall { index: 0, id: Some("s".into()), name: Some("stopper".into()), arguments: "{}".into() },
            ChatDelta::ToolCall { index: 1, id: Some("l".into()), name: Some("list_dir".into()), arguments: "{}".into() },
            ChatDelta::Done { finish_reason: Some("tool_calls".into()) },
        ];
        *host.replacement.lock().unwrap() = Some(Arc::new(Flaky(Mutex::new(vec![both.into_iter().map(Ok).collect()].into()))));
        let (out, res) = AgentRunner::run_partial(input(dir.path(), "auto"), host.clone()).await;
        assert!(matches!(res, Err(aiw_core::Error::Cancelled)), "{res:?}");
        // The assistant asked for two calls: the first ran (and cancelled), the second never did.
        let asked: Vec<String> = out.new_messages[1].tool_calls.as_ref().unwrap().iter().map(|c| c.id.clone()).collect();
        assert_eq!(asked, vec!["s", "l"]);
        let answers: Vec<(String, String)> =
            out.new_messages.iter().filter(|m| m.role == "tool").map(|m| (m.tool_call_id.clone().unwrap(), m.content.clone())).collect();
        assert_eq!(answers.len(), 2, "{answers:?}");
        assert!(answers.iter().any(|(id, c)| id == "s" && c == "fatto"));
        assert!(answers.iter().any(|(id, c)| id == "l" && c.starts_with("ERRORE") && c.contains("interrotto")), "{answers:?}");
        let evs = host.events.lock().unwrap();
        assert!(matches!(evs.last(), Some(AgEvent::RunError { code: Some(c), .. }) if c == "cancelled"));
    }
}

#[cfg(test)]
mod ordering_tests {
    use super::*;
    use aiw_runtimes::{ChatDelta, ScriptedBackend};
    use serde_json::json;

    /// A write followed by a read in the same turn must be executed in that order.
    #[tokio::test]
    async fn write_then_read_in_one_turn_keeps_order() {
        let turn = vec![
            ChatDelta::ToolCall {
                index: 0,
                id: Some("w".into()),
                name: Some("write_file".into()),
                arguments: json!({"path": "x.txt", "content": "1"}).to_string(),
            },
            ChatDelta::ToolCall {
                index: 1,
                id: Some("l".into()),
                name: Some("list_dir".into()),
                arguments: json!({"path": "."}).to_string(),
            },
            ChatDelta::Done { finish_reason: Some("tool_calls".into()) },
        ];
        let (host, dir) = tests_support::setup(vec![turn, ScriptedBackend::text_turn("ok")], true);
        let out = AgentRunner::run(tests_support::input(dir.path(), "auto-edit"), host).await.unwrap();
        let listing = out.new_messages.iter().find(|m| m.name.as_deref() == Some("list_dir")).unwrap();
        assert!(listing.content.contains("x.txt"), "{}", listing.content);
    }
}

#[cfg(all(test, unix))]
mod hook_event_tests {
    use super::*;
    use aiw_core::events::AgEvent;
    use aiw_runtimes::{Msg, ScriptedBackend};
    use serde_json::json;
    use std::sync::Arc;

    fn hook(event: &str, command: String) -> HookConfig {
        HookConfig { event: event.into(), matcher: None, command, timeout_s: 10 }
    }

    fn log_hook(event: &str, file: &std::path::Path) -> HookConfig {
        hook(event, format!("echo {event} >> '{}'", file.display()))
    }

    fn logged(file: &std::path::Path) -> Vec<String> {
        std::fs::read_to_string(file).unwrap_or_default().lines().map(String::from).collect()
    }

    fn delegate_turns() -> Vec<Vec<aiw_runtimes::ChatDelta>> {
        vec![
            ScriptedBackend::tool_turn("c1", "agent", json!({"agent": "planner", "task": "fai un piano"})),
            ScriptedBackend::text_turn("Fine"),
        ]
    }

    #[tokio::test]
    async fn session_and_subagent_hooks_fire_once() {
        let (host, dir) = tests_support::setup(delegate_turns(), true);
        let log = dir.path().join("events.log");
        let mut inp = tests_support::input(dir.path(), "auto");
        inp.hooks = ["SessionStart", "SubagentStart", "SubagentStop"].iter().map(|e| log_hook(e, &log)).collect();
        inp.hooks.push(hook("SessionStart", "echo 'branch main'".into()));
        AgentRunner::run(inp, host.clone()).await.unwrap();
        assert_eq!(logged(&log), vec!["SessionStart", "SubagentStart", "SubagentStop"]);
        // The stdout of a SessionStart hook reaches the system prompt.
        let reqs = host.backend.requests.lock().unwrap();
        let system = reqs[0].messages[0].text();
        assert!(system.contains("# Contesto di avvio sessione") && system.contains("branch main"), "{system}");
    }

    #[tokio::test]
    async fn session_start_does_not_fire_on_a_continued_conversation() {
        let (host, dir) = tests_support::setup(delegate_turns(), true);
        let log = dir.path().join("events.log");
        let mut inp = tests_support::input(dir.path(), "auto");
        inp.hooks = vec![log_hook("SessionStart", &log), log_hook("SubagentStart", &log)];
        inp.history = vec![Msg::user("ciao"), Msg::assistant("ciao a te")];
        AgentRunner::run(inp, host).await.unwrap();
        assert_eq!(logged(&log), vec!["SubagentStart"]);
    }

    #[tokio::test]
    async fn the_subagent_announces_the_id_of_its_run() {
        let (host, dir) = tests_support::setup(delegate_turns(), true);
        AgentRunner::run(tests_support::input(dir.path(), "auto"), host.clone()).await.unwrap();
        let announced: Vec<Option<String>> = host
            .events
            .lock()
            .unwrap()
            .iter()
            .filter_map(|e| match e {
                AgEvent::SubagentStarted { run_id, .. } => Some(run_id.clone()),
                _ => None,
            })
            .collect();
        let used = host.sub_runs.lock().unwrap().clone();
        assert_eq!(used.len(), 1);
        assert!(used[0].starts_with("run_"), "{used:?}");
        assert_eq!(announced, vec![Some(used[0].clone())], "SUBAGENT_STARTED carries the id the host was told to use");
    }

    #[tokio::test]
    async fn a_tool_the_host_refuses_runs_no_hook_and_asks_no_confirmation() {
        let (host, dir) = tests_support::setup(
            vec![
                ScriptedBackend::tool_turn("c1", "write_file", json!({"path": "out.txt", "content": "ciao"})),
                ScriptedBackend::text_turn("ok"),
            ],
            true,
        );
        host.refused.lock().unwrap().insert("write_file".into(), "Qui non si può.".into());
        let log = dir.path().join("events.log");
        let mut inp = tests_support::input(dir.path(), "ask");
        inp.hooks = vec![log_hook("PreToolUse", &log), log_hook("PostToolUse", &log)];
        let out = AgentRunner::run(inp, host.clone()).await.unwrap();
        assert!(logged(&log).is_empty(), "no hook ran: {:?}", logged(&log));
        assert!(!dir.path().join("out.txt").exists());
        assert_eq!(out.new_messages.iter().find(|m| m.role == "tool").unwrap().content, "ERRORE: Negato: Qui non si può.");
        let evs = host.events.lock().unwrap();
        assert!(!evs.iter().any(|e| matches!(e, AgEvent::Custom { name, .. } if name == "aiw.approval_request")), "no approval request");
    }

    #[tokio::test]
    async fn blocking_subagent_start_keeps_the_subagent_from_running() {
        let (host, dir) = tests_support::setup(delegate_turns(), true);
        let log = dir.path().join("events.log");
        let mut inp = tests_support::input(dir.path(), "auto");
        inp.hooks = vec![hook("SubagentStart", "echo vietato >&2; exit 2".into()), log_hook("SubagentStop", &log)];
        let out = AgentRunner::run(inp, host.clone()).await.unwrap();
        let tool = out.new_messages.iter().find(|m| m.role == "tool").unwrap();
        assert!(tool.content.contains("Negato da un hook") && tool.content.contains("vietato"), "{}", tool.content);
        assert!(logged(&log).is_empty());
        let evs = host.events.lock().unwrap();
        assert!(!evs.iter().any(|e| matches!(e, AgEvent::SubagentStarted { .. })));
    }

    #[tokio::test]
    async fn subagent_start_can_rewrite_the_task_and_stop_adds_context() {
        let (host, dir) = tests_support::setup(delegate_turns(), true);
        let mut inp = tests_support::input(dir.path(), "auto");
        inp.hooks = vec![
            hook("SubagentStart", r#"echo '{"updatedInput":{"task":"nuovo compito"},"additionalContext":"extra"}'"#.into()),
            hook("SubagentStop", r#"echo '{"additionalContext":"controllato"}'"#.into()),
        ];
        let out = AgentRunner::run(inp, host).await.unwrap();
        let tool = out.new_messages.iter().find(|m| m.role == "tool").unwrap();
        assert!(
            tool.content.contains("nuovo compito") && tool.content.contains("[contesto aggiunto da un hook]\nextra"),
            "{}",
            tool.content
        );
        assert!(tool.content.ends_with("[hook] controllato"), "{}", tool.content);
    }

    fn long_history() -> Vec<Msg> {
        (0..8).map(|i| if i % 2 == 0 { Msg::user(format!("domanda {i}")) } else { Msg::assistant(format!("risposta {i}")) }).collect()
    }

    #[tokio::test]
    async fn pre_compact_runs_and_can_block_the_compaction() {
        // Without a blocking hook the history is summarised (one extra model call).
        let (host, dir) = tests_support::setup(vec![ScriptedBackend::text_turn("riassunto"), ScriptedBackend::text_turn("ok")], true);
        let log = dir.path().join("events.log");
        let mut inp = tests_support::input(dir.path(), "auto");
        inp.history = long_history();
        inp.compact_at = 0.0001;
        inp.hooks = vec![log_hook("PreCompact", &log)];
        AgentRunner::run(inp, host.clone()).await.unwrap();
        assert_eq!(logged(&log), vec!["PreCompact"]);
        let has = |h: &Arc<tests_support::TestHost>| {
            h.events.lock().unwrap().iter().any(|e| matches!(e, AgEvent::Custom { name, .. } if name == "aiw.compacted"))
        };
        assert!(has(&host));

        // A blocking hook skips it.
        let (host, dir) = tests_support::setup(vec![ScriptedBackend::text_turn("ok")], true);
        let mut inp = tests_support::input(dir.path(), "auto");
        inp.history = long_history();
        inp.compact_at = 0.0001;
        inp.hooks = vec![hook("PreCompact", "exit 2".into())];
        let out = AgentRunner::run(inp, host.clone()).await.unwrap();
        assert_eq!(out.final_text, "ok");
        assert!(!has(&host));
    }

    #[tokio::test]
    async fn compaction_uses_fallback_backend_served_context_on_next_turn() {
        use aiw_runtimes::{ChatBackend, ChatDelta, ChatRequest, DeltaStream, Fallback, FallbackBackend, FallbackResolver};
        use tokio_util::sync::CancellationToken;

        struct CtxBackend {
            ctx: u32,
            inner: Option<ScriptedBackend>,
        }
        #[async_trait::async_trait]
        impl ChatBackend for CtxBackend {
            async fn list_models(&self) -> aiw_core::Result<Vec<String>> {
                Ok(vec![])
            }
            async fn chat(&self, req: ChatRequest, cancel: CancellationToken) -> aiw_core::Result<DeltaStream> {
                match &self.inner {
                    Some(s) => s.chat(req, cancel).await,
                    None => Err(aiw_core::Error::Runtime("out of memory".into())),
                }
            }
            fn served_context(&self) -> Option<u32> {
                Some(self.ctx)
            }
        }

        // Turn 1: primary (16384 ctx) fails with OOM, FallbackBackend switches to backup (4096 ctx)
        // which calls a tool so the runner proceeds to turn 2.
        // Turn 2: runner checks `picked.backend.served_context()` -> gets 4096 (not 16384), triggers
        // compaction (extra summary turn), then produces final reply.
        let primary = Arc::new(CtxBackend { ctx: 16384, inner: None });
        let backup = Arc::new(CtxBackend {
            ctx: 4096,
            inner: Some(ScriptedBackend::new(vec![
                vec![
                    ChatDelta::ToolCall { index: 0, id: Some("c1".into()), name: Some("list_dir".into()), arguments: "{}".into() },
                    ChatDelta::Done { finish_reason: Some("tool_calls".into()) },
                ],
                ScriptedBackend::text_turn("riassunto"),
                ScriptedBackend::text_turn("fatto"),
            ])),
        });
        let backup_clone = backup.clone();
        let resolver: FallbackResolver = Arc::new(move |_| {
            let b = backup_clone.clone();
            Box::pin(async move { Some(Fallback { backend: b, model: "backup".into(), prefix: None, in_place: false, on_success: None }) })
        });
        let fb: Arc<dyn ChatBackend> = Arc::new(FallbackBackend::new(primary, resolver));

        let (host, dir) = tests_support::setup(vec![], true);
        *host.replacement.lock().unwrap() = Some(fb.clone());
        let mut inp = tests_support::input(dir.path(), "auto");
        inp.profile.params.context = Some(16384);
        // ~3400 estimated tokens: below 0.8 * 16384 (so turn 1 does NOT compact),
        // but above 0.8 * 4096 (so turn 2 MUST compact once FallbackBackend switches to ctx 4096),
        // while keeping the older slice within a single budgeted summarizer chunk.
        inp.history = (0..6)
            .map(|i| {
                let text = format!("messaggio {i} {}", "parola ".repeat(240));
                if i % 2 == 0 {
                    Msg::user(text)
                } else {
                    Msg::assistant(text)
                }
            })
            .collect();
        inp.compact_at = 0.8;

        let out = AgentRunner::run(inp, host.clone()).await.unwrap();
        assert_eq!(out.final_text, "fatto");
        assert_eq!(fb.served_context(), Some(4096));
        let compacted = host.events.lock().unwrap().iter().any(|e| matches!(e, AgEvent::Custom { name, .. } if name == "aiw.compacted"));
        assert!(compacted, "turn 2 must compact using the fallback backend's smaller served_context");
    }
}

#[cfg(test)]
mod parallel_subagent_tests {
    use super::*;
    use aiw_runtimes::{ChatDelta, ScriptedBackend};
    use serde_json::json;
    use std::sync::atomic::Ordering;
    use std::time::{Duration, Instant};

    fn two_agents() -> Vec<ChatDelta> {
        let call = |index: usize, id: &str, task: &str| ChatDelta::ToolCall {
            index,
            id: Some(id.into()),
            name: Some("agent".into()),
            arguments: json!({"agent": "planner", "task": task}).to_string(),
        };
        vec![call(0, "a", "primo"), call(1, "b", "secondo"), ChatDelta::Done { finish_reason: Some("tool_calls".into()) }]
    }

    const DELAY_MS: u64 = 400;

    async fn run_with_limit(limit: usize) -> (Duration, Vec<String>) {
        let (host, dir) = tests_support::setup(vec![two_agents(), ScriptedBackend::text_turn("Fatto")], true);
        host.subagent_delay_ms.store(DELAY_MS, Ordering::Relaxed);
        let mut inp = tests_support::input(dir.path(), "auto");
        inp.max_parallel_subagents = limit;
        let start = Instant::now();
        let out = AgentRunner::run(inp, host).await.unwrap();
        let tools = out.new_messages.iter().filter(|m| m.role == "tool").map(|m| m.content.clone()).collect();
        (start.elapsed(), tools)
    }

    #[tokio::test]
    async fn consecutive_agent_calls_run_in_parallel_and_keep_their_order() {
        let (elapsed, results) = run_with_limit(3).await;
        assert!(elapsed < Duration::from_millis(DELAY_MS * 8 / 5), "{elapsed:?}");
        assert_eq!(results, vec!["planner ha svolto: primo", "planner ha svolto: secondo"]);
    }

    #[tokio::test]
    async fn the_limit_serialises_subagents() {
        let (elapsed, results) = run_with_limit(1).await;
        assert!(elapsed >= Duration::from_millis(DELAY_MS * 2), "{elapsed:?}");
        assert_eq!(results, vec!["planner ha svolto: primo", "planner ha svolto: secondo"]);
    }
}

#[cfg(test)]
mod structured_output_tests {
    use super::*;
    use aiw_core::events::AgEvent;
    use aiw_runtimes::ScriptedBackend;
    use serde_json::json;

    fn with_schema(dir: &std::path::Path) -> RunInput {
        let mut inp = tests_support::input(dir, "auto");
        inp.agent.output_schema = Some(json!({"type": "object", "properties": {"totale": {"type": "integer"}}, "required": ["totale"]}));
        inp
    }

    fn custom(host: &tests_support::TestHost, wanted: &str) -> bool {
        host.events.lock().unwrap().iter().any(|e| matches!(e, AgEvent::Custom { name, .. } if name == wanted))
    }

    #[tokio::test]
    async fn a_valid_answer_becomes_structured_output() {
        let (host, dir) = tests_support::setup(vec![ScriptedBackend::text_turn("Ecco:\n```json\n{\"totale\": 3}\n```")], true);
        let out = AgentRunner::run(with_schema(dir.path()), host.clone()).await.unwrap();
        assert_eq!(out.structured, Some(json!({"totale": 3})));
        assert_eq!(out.final_text, r#"{"totale":3}"#);
        let finished = host.events.lock().unwrap().iter().find_map(|e| match e {
            AgEvent::RunFinished { result, .. } => result.clone(),
            _ => None,
        });
        assert_eq!(finished, Some(json!({"text": r#"{"totale":3}"#, "json": {"totale": 3}})));
        assert!(host.backend.requests.lock().unwrap()[0].messages[0].text().contains("# Formato della risposta finale"));
    }

    #[tokio::test]
    async fn an_invalid_answer_is_handed_back_once() {
        let (host, dir) = tests_support::setup(
            vec![ScriptedBackend::text_turn("{\"totale\": \"tre\"}"), ScriptedBackend::text_turn("{\"totale\": 3}")],
            true,
        );
        let out = AgentRunner::run(with_schema(dir.path()), host.clone()).await.unwrap();
        assert_eq!(out.structured, Some(json!({"totale": 3})));
        let note = out.new_messages.iter().find(|m| m.name.as_deref() == Some(runner::FORMAT_CHECK_NAME)).expect("format-check note");
        assert!(note.role == "user" && note.content.contains("$.totale"), "{}", note.content);
        assert!(custom(&host, "aiw.format_check") && !custom(&host, "aiw.format_error"));
    }

    #[tokio::test]
    async fn a_second_failure_keeps_the_text_and_reports_the_error() {
        let (host, dir) =
            tests_support::setup(vec![ScriptedBackend::text_turn("non è json"), ScriptedBackend::text_turn("ancora no")], true);
        let out = AgentRunner::run(with_schema(dir.path()), host.clone()).await.unwrap();
        assert_eq!((out.final_text.as_str(), out.structured), ("ancora no", None));
        assert!(custom(&host, "aiw.format_check") && custom(&host, "aiw.format_error"));
    }

    #[tokio::test]
    async fn without_a_schema_nothing_changes() {
        let (host, dir) = tests_support::setup(vec![ScriptedBackend::text_turn("testo libero")], true);
        let out = AgentRunner::run(tests_support::input(dir.path(), "auto"), host.clone()).await.unwrap();
        assert_eq!((out.final_text.as_str(), out.structured), ("testo libero", None));
        assert!(!custom(&host, "aiw.format_check"));
    }

    #[tokio::test]
    async fn grammar_capable_runtime_receives_response_format_without_tools() {
        let (host, dir) = tests_support::setup(vec![ScriptedBackend::text_turn(r#"{"totale": 7}"#)], true);
        host.grammar_runtimes.lock().unwrap().insert("llama-server".into());
        let mut inp = with_schema(dir.path());
        inp.profile.runtime_id = "llama-server".into();
        inp.agent.tools.clear();
        let out = AgentRunner::run(inp, host.clone()).await.unwrap();
        assert_eq!(out.structured, Some(json!({"totale": 7})));
        assert!(!custom(&host, "aiw.format_check"));
        let reqs = host.backend.requests.lock().unwrap();
        assert_eq!(reqs.len(), 1);
        assert!(matches!(reqs[0].response_format, Some(aiw_runtimes::ResponseFormat::JsonSchema { .. })));
    }

    #[tokio::test]
    async fn tool_turns_do_not_attach_response_format_grammar() {
        let (host, dir) = tests_support::setup(
            vec![ScriptedBackend::tool_turn("c1", "list_dir", json!({"path": "."})), ScriptedBackend::text_turn(r#"{"totale": 2}"#)],
            true,
        );
        host.grammar_runtimes.lock().unwrap().insert("llama-server".into());
        let mut inp = with_schema(dir.path());
        inp.profile.runtime_id = "llama-server".into();
        let out = AgentRunner::run(inp, host.clone()).await.unwrap();
        assert_eq!(out.structured, Some(json!({"totale": 2})));
        let reqs = host.backend.requests.lock().unwrap();
        assert_eq!(reqs.len(), 2);
        // Tools are offered on both turns, so response_format grammar must not be attached.
        assert!(reqs[0].response_format.is_none());
        assert!(reqs[1].response_format.is_none());
    }

    #[tokio::test]
    async fn runtime_without_grammar_falls_back_to_prompt_and_retry() {
        let (host, dir) =
            tests_support::setup(vec![ScriptedBackend::text_turn("non json"), ScriptedBackend::text_turn(r#"{"totale": 9}"#)], true);
        let mut inp = with_schema(dir.path());
        inp.agent.tools.clear();
        let out = AgentRunner::run(inp, host.clone()).await.unwrap();
        assert_eq!(out.structured, Some(json!({"totale": 9})));
        assert!(custom(&host, "aiw.format_check"));
        let reqs = host.backend.requests.lock().unwrap();
        assert!(reqs.iter().all(|r| r.response_format.is_none()));
    }

    #[tokio::test]
    async fn backend_rejecting_response_format_falls_back_cleanly() {
        use aiw_runtimes::{ChatBackend, ChatRequest, DeltaStream};
        use async_trait::async_trait;
        use std::sync::{Arc, Mutex};
        use tokio_util::sync::CancellationToken;

        struct RejectGrammarBackend {
            seen: Mutex<Vec<Option<aiw_runtimes::ResponseFormat>>>,
        }
        #[async_trait]
        impl ChatBackend for RejectGrammarBackend {
            async fn list_models(&self) -> aiw_core::Result<Vec<String>> {
                Ok(vec!["m".into()])
            }
            async fn chat(&self, req: ChatRequest, _cancel: CancellationToken) -> aiw_core::Result<DeltaStream> {
                self.seen.lock().unwrap().push(req.response_format.clone());
                if req.response_format.is_some() {
                    return Err(aiw_core::Error::Runtime("unsupported grammar keyword".into()));
                }
                let deltas = ScriptedBackend::text_turn(r#"{"totale": 4}"#).into_iter().map(Ok);
                Ok(Box::pin(futures::stream::iter(deltas)))
            }
        }

        let (host, dir) = tests_support::setup(vec![], true);
        let backend = Arc::new(RejectGrammarBackend { seen: Mutex::new(vec![]) });
        *host.replacement.lock().unwrap() = Some(backend.clone());
        host.grammar_runtimes.lock().unwrap().insert("llama-server".into());
        let mut inp = with_schema(dir.path());
        inp.profile.runtime_id = "llama-server".into();
        inp.agent.tools.clear();

        let out = AgentRunner::run(inp, host.clone()).await.unwrap();
        assert_eq!(out.structured, Some(json!({"totale": 4})));
        let seen = backend.seen.lock().unwrap();
        assert_eq!(seen.len(), 2);
        assert!(seen[0].is_some());
        assert!(seen[1].is_none());
    }

    #[tokio::test]
    async fn session_response_format_overrides_agent_output_schema() {
        let (host, dir) = tests_support::setup(vec![ScriptedBackend::text_turn(r#"{"any_key": "ok"}"#)], true);
        host.grammar_runtimes.lock().unwrap().insert("llama-server".into());
        let mut inp = with_schema(dir.path());
        inp.profile.runtime_id = "llama-server".into();
        inp.agent.tools.clear();
        inp.response_format = Some(aiw_runtimes::ResponseFormat::JsonObject);

        let out = AgentRunner::run(inp, host.clone()).await.unwrap();
        assert_eq!(out.structured, Some(json!({"any_key": "ok"})));
        let reqs = host.backend.requests.lock().unwrap();
        assert_eq!(reqs[0].response_format, Some(aiw_runtimes::ResponseFormat::JsonObject));
    }
}

#[cfg(test)]
mod budget_tests {
    use super::*;
    use aiw_core::events::AgEvent;
    use aiw_core::Result;
    use aiw_runtimes::{ChatBackend, ScriptedBackend};
    use aiw_tools::ToolRegistry;
    use async_trait::async_trait;
    use serde_json::json;
    use std::sync::Arc;

    /// Like the test host, but a delegated task really runs as a child run that shares the budget.
    struct NestingHost {
        inner: Arc<tests_support::TestHost>,
        dir: std::path::PathBuf,
    }

    #[async_trait]
    impl RunHost for NestingHost {
        fn emit(&self, run_id: &str, ev: AgEvent) {
            self.inner.emit(run_id, ev)
        }
        async fn approve(&self, req: aiw_core::api::ApprovalRequest) -> bool {
            self.inner.approve(req).await
        }
        fn audit(&self, e: aiw_core::api::AuditEntry) {
            self.inner.audit(e)
        }
        async fn backend(&self, p: &aiw_core::api::InferenceProfile) -> Result<Arc<dyn ChatBackend>> {
            self.inner.backend(p).await
        }
        fn tools(&self) -> Arc<ToolRegistry> {
            self.inner.tools()
        }
        fn skills(&self) -> Vec<Skill> {
            vec![]
        }
        async fn subagent(&self, parent: &RunInput, _agent: &str, task: &str, run_id: &str) -> Result<String> {
            let mut child = tests_support::input(&self.dir, "auto");
            child.run_id = run_id.into();
            child.depth = parent.depth + 1;
            child.user_input = task.into();
            child.budget = parent.budget.clone();
            let host: Arc<dyn RunHost> = Arc::new(NestingHost { inner: self.inner.clone(), dir: self.dir.clone() });
            Ok(AgentRunner::run(child, host).await?.final_text)
        }
    }

    fn budget_events(h: &tests_support::TestHost) -> usize {
        h.events.lock().unwrap().iter().filter(|e| matches!(e, AgEvent::Custom { name, .. } if name == "aiw.budget_exceeded")).count()
    }

    #[tokio::test]
    async fn a_child_spends_the_budget_of_its_parent() {
        // Parent: turn 1 delegates. Child: wants to keep listing for many turns. Two model calls in
        // total are allowed, so the child stops after one and the parent has nothing left either.
        let mut turns = vec![ScriptedBackend::tool_turn("p1", "agent", json!({"agent": "planner", "task": "elenca"}))];
        turns.extend((0..3).map(|i| ScriptedBackend::tool_turn(&format!("c{i}"), "list_dir", json!({"path": "."}))));
        turns.push(ScriptedBackend::text_turn("mai raggiunto"));
        let (host, dir) = tests_support::setup(turns, true);
        let nesting: Arc<NestingHost> = Arc::new(NestingHost { inner: host.clone(), dir: dir.path().to_path_buf() });
        let mut inp = tests_support::input(dir.path(), "auto");
        inp.budget = Arc::new(RunBudget::new(None, Some(2), None));
        let out = AgentRunner::run(inp, nesting).await.unwrap();
        assert_eq!(host.backend.requests.lock().unwrap().len(), 2, "no model call past the budget");
        assert!(out.final_text.contains("Budget del run esaurito") && out.final_text.contains("2 turni"), "{}", out.final_text);
        let child_result = out.new_messages.iter().find(|m| m.role == "tool").unwrap();
        assert!(child_result.content.contains("Budget del run esaurito"), "{}", child_result.content);
        assert_eq!(budget_events(&host), 2, "child and parent both report it");
        assert!(matches!(host.events.lock().unwrap().last(), Some(AgEvent::RunFinished { .. })), "ends normally, not as an error");
    }

    #[tokio::test]
    async fn the_token_budget_counts_prompt_and_completion() {
        // Every scripted text turn reports 10 + 5 tokens.
        let turns = vec![
            ScriptedBackend::tool_turn("a", "list_dir", json!({"path": "."})),
            ScriptedBackend::text_turn("passo uno"),
            ScriptedBackend::text_turn("mai raggiunto"),
        ];
        // The first (tool) turn reports no usage, so only the second counts; a limit of 15 is
        // reached right after it and the final answer is kept.
        let (host, dir) = tests_support::setup(turns, true);
        let mut inp = tests_support::input(dir.path(), "auto");
        inp.budget = Arc::new(RunBudget::new(Some(15), None, None));
        let budget = inp.budget.clone();
        let out = AgentRunner::run(inp, host.clone()).await.unwrap();
        assert_eq!(out.final_text, "passo uno");
        assert_eq!((budget.used_tokens(), budget.used_turns()), (15, 2));
        assert_eq!(budget_events(&host), 0, "the run finished by itself before the next turn");
    }

    #[tokio::test]
    async fn an_exhausted_budget_keeps_the_last_text() {
        let turns = vec![
            vec![
                aiw_runtimes::ChatDelta::Text("Sto lavorando.".into()),
                aiw_runtimes::ChatDelta::ToolCall { index: 0, id: Some("a".into()), name: Some("list_dir".into()), arguments: "{}".into() },
                aiw_runtimes::ChatDelta::Done { finish_reason: Some("tool_calls".into()) },
            ],
            ScriptedBackend::text_turn("mai raggiunto"),
        ];
        let (host, dir) = tests_support::setup(turns, true);
        let mut inp = tests_support::input(dir.path(), "auto");
        inp.budget = Arc::new(RunBudget::new(None, Some(1), None));
        let out = AgentRunner::run(inp, host.clone()).await.unwrap();
        assert!(out.final_text.starts_with("Sto lavorando.") && out.final_text.contains("Budget del run esaurito"), "{}", out.final_text);
        assert_eq!(budget_events(&host), 1);
    }

    struct StubWebSearch {
        available: bool,
    }

    #[async_trait]
    impl aiw_tools::Tool for StubWebSearch {
        fn name(&self) -> &str {
            "web_search"
        }
        fn description(&self) -> &str {
            "stub web search"
        }
        fn parameters(&self) -> serde_json::Value {
            json!({"type": "object", "properties": {"query": {"type": "string"}}, "required": ["query"]})
        }
        fn risk(&self) -> aiw_tools::Risk {
            aiw_tools::Risk::Network
        }
        fn available(&self) -> std::result::Result<(), String> {
            if self.available {
                Ok(())
            } else {
                Err("La ricerca web è spenta".into())
            }
        }
        async fn call(&self, args: serde_json::Value, _ctx: &aiw_tools::ToolContext) -> Result<aiw_tools::ToolOutput> {
            Ok(aiw_tools::ToolOutput::text(format!("results for {}", args["query"].as_str().unwrap_or(""))))
        }
    }

    #[tokio::test]
    async fn web_search_off_excludes_tool_and_denies_invocation() {
        let turns = vec![
            ScriptedBackend::tool_turn("ws1", "web_search", json!({"query": "rust"})),
            ScriptedBackend::text_turn("senza web"),
            ScriptedBackend::text_turn("senza web"),
        ];
        let (host, dir) = tests_support::setup(turns, true);
        host.tools().register(Arc::new(StubWebSearch { available: true }));
        let mut inp = tests_support::input(dir.path(), "auto");
        inp.agent.tools = vec!["*".into()];
        inp.web_search = Some(aiw_core::api::WebSearchMode::Off);
        let out = AgentRunner::run(inp, host.clone()).await.unwrap();
        assert_eq!(out.final_text, "senza web");
        let reqs = host.backend.requests.lock().unwrap();
        assert!(!reqs[0].tools.iter().any(|t| t.function.name == "web_search"), "web_search must not be in tool specs when off");
        let tool_msg = out.new_messages.iter().find(|m| m.role == "tool").unwrap();
        assert!(tool_msg.content.contains("non è abilitato"), "{}", tool_msg.content);
    }

    #[tokio::test]
    async fn web_search_on_exposes_tool_when_the_agent_lists_it() {
        let turns = vec![ScriptedBackend::tool_turn("ws1", "web_search", json!({"query": "news"})), ScriptedBackend::text_turn("fatto")];
        let (host, dir) = tests_support::setup(turns, true);
        host.tools().register(Arc::new(StubWebSearch { available: true }));
        let mut inp = tests_support::input(dir.path(), "auto");
        inp.agent.tools = vec!["agent".into(), "todo".into(), "web_search".into()];
        inp.web_search = Some(aiw_core::api::WebSearchMode::On);
        let out = AgentRunner::run(inp, host.clone()).await.unwrap();
        assert_eq!(out.final_text, "fatto");
        let reqs = host.backend.requests.lock().unwrap();
        assert!(reqs[0].tools.iter().any(|t| t.function.name == "web_search"), "web_search must be exposed when on");
        let sys = reqs[0].messages[0].text();
        assert!(sys.contains("# Ricerca web") && sys.contains("web_search"), "system prompt should include web search instruction");
        let tool_msg = out.new_messages.iter().find(|m| m.role == "tool").unwrap();
        assert!(tool_msg.content.contains("results for news"), "{}", tool_msg.content);
    }

    #[tokio::test]
    async fn web_search_on_does_not_widen_the_agent_allowlist() {
        let (host, dir) = tests_support::setup(vec![ScriptedBackend::text_turn("locale")], true);
        host.tools().register(Arc::new(StubWebSearch { available: true }));
        let mut inp = tests_support::input(dir.path(), "auto");
        inp.agent.tools = vec!["agent".into(), "todo".into()];
        inp.web_search = Some(aiw_core::api::WebSearchMode::On);
        let out = AgentRunner::run(inp, host.clone()).await.unwrap();
        assert_eq!(out.final_text, "locale");
        let reqs = host.backend.requests.lock().unwrap();
        assert!(!reqs[0].tools.iter().any(|t| t.function.name == "web_search"), "`on` must not grant web_search to an agent that lacks it");
        assert!(!reqs[0].messages[0].text().contains("# Ricerca web"));
    }

    #[tokio::test]
    async fn web_search_on_still_respects_unavailable_tool() {
        let (host, dir) = tests_support::setup(vec![ScriptedBackend::text_turn("locale")], true);
        host.tools().register(Arc::new(StubWebSearch { available: false }));
        let mut inp = tests_support::input(dir.path(), "auto");
        inp.agent.tools = vec!["*".into()];
        inp.web_search = Some(aiw_core::api::WebSearchMode::On);
        let out = AgentRunner::run(inp, host.clone()).await.unwrap();
        assert_eq!(out.final_text, "locale");
        let reqs = host.backend.requests.lock().unwrap();
        assert!(!reqs[0].tools.iter().any(|t| t.function.name == "web_search"), "unavailable web_search must remain hidden");
        let sys = reqs[0].messages[0].text();
        assert!(!sys.contains("# Ricerca web"), "system prompt must omit search instruction when unavailable");
    }
}
