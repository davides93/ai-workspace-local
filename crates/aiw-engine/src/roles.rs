//! Model roles of an agent run (`AgentProfile.roles`): turns the agent's setting into the
//! [`RolePlan`] the loop uses. `auto` is decided by [`crate::adviser::plan_auto_roles`] from the
//! device class; a custom plan names a profile for each role. Whatever the choice, two roles that
//! would make a single-model runtime swap models are collapsed to one model
//! ([`aiw_agent::roles::collapse_single_model_conflicts`]) and the reason goes in the run events.

use crate::adviser::{self, CloudPlanner, MainModel, PeerPlanner, RolePick};
use crate::router::SessionRoutingPolicy;
use crate::{defaults, router, Engine};
use aiw_agent::roles::{collapse_single_model_conflicts, RoleModel, RolePlan};
use aiw_agent::HybridConfig;
use aiw_core::api::{AgentProfile, AgentRoles, InferenceProfile, ModelRole, ThinkingMode};
use std::collections::BTreeMap;

/// Models the name of which says they reason (a paired device's gateway only lists names).
fn name_reasons(model: &str) -> bool {
    let l = model.to_lowercase();
    ["qwen3", "deepseek-r1", "gpt-oss", "think", "o1", "o3", "o4", "r1", "reasoner"].iter().any(|k| l.contains(k))
}

impl Engine {
    /// True when the session routing policy and global cloud egress gate allow remote/cloud routing.
    pub(crate) fn routing_allows_remote(&self, policy: SessionRoutingPolicy) -> bool {
        policy.allows_remote()
    }

    /// Cloud roles/triggers allowed by the effective configuration.
    pub(crate) fn routing_cloud_roles(&self) -> Vec<String> {
        self.0
            .config
            .get("routing.cloud_roles")
            .and_then(|v| serde_json::from_value::<Vec<String>>(v).ok())
            .unwrap_or_else(|| aiw_core::config::VALID_CLOUD_ROLES.iter().map(|s| (*s).to_string()).collect())
    }

    /// Builds an [`InferenceProfile`] targeting `remote-openai` with the mapped cloud model for
    /// `task_hint` (`plan`, `vision`, `long_context`, `chat`, `agent`, `reasoning`), when the
    /// session routing policy allows remote calls and `remote-openai` is reachable with a
    /// configured cloud model.
    pub(crate) fn cloud_model_profile(&self, task_hint: &str, policy: SessionRoutingPolicy) -> Option<InferenceProfile> {
        if !self.routing_allows_remote(policy) {
            return None;
        }
        let info = self.0.runtimes.info("remote-openai").ok()?;
        if info.status != "running" {
            return None;
        }
        let model = router::cloud_model_for(&info, Some(task_hint))?;
        let ctx = router::remote_max_context(&info).unwrap_or(128_000);
        let mut p = defaults::profile(format!("{} ({task_hint})", info.name), "remote-openai", &model, ctx, true);
        p.id = format!("cloud:{task_hint}");
        p.name = format!("Cloud: {model}");
        Some(p)
    }

    /// Hybrid escalation configuration passed into `RunInput` for pre-turn vision and long-context
    /// checks and cloud budget enforcement.
    pub(crate) fn hybrid_config(&self, base_profile: &InferenceProfile, policy: SessionRoutingPolicy) -> Option<HybridConfig> {
        if !policy.allows_remote() {
            return None;
        }
        let cloud_roles = self.routing_cloud_roles();
        let local_supports_vision = base_profile.runtime_id == "remote-openai"
            || (self.runtime_supports_vision(&base_profile.runtime_id).unwrap_or(true)
                && self
                    .0
                    .models
                    .read()
                    .unwrap()
                    .iter()
                    .any(|m| m.id == base_profile.model && m.capabilities.iter().any(|c| c == "vision")));
        let vision_profile = if cloud_roles.iter().any(|r| r == "vision") { self.cloud_model_profile("vision", policy) } else { None };
        let long_context_profile =
            if cloud_roles.iter().any(|r| r == "long_context") { self.cloud_model_profile("long_context", policy) } else { None };
        Some(HybridConfig { mode: policy.mode_str().to_string(), cloud_roles, local_supports_vision, vision_profile, long_context_profile })
    }

    /// The model plan of a run of `agent` whose own model is `base`; `None` when the agent has no
    /// `roles` (one model for everything, as before).
    pub(crate) fn resolve_roles(
        &self,
        agent: &AgentProfile,
        base: &InferenceProfile,
        policy: SessionRoutingPolicy,
        session_id: Option<&str>,
    ) -> Option<RolePlan> {
        let roles = agent.roles.as_ref()?;
        let mut plan = RolePlan {
            base_can_reason: self.can_reason(base),
            mode: match roles {
                AgentRoles::Auto(_) => "auto".into(),
                AgentRoles::Custom(_) => "custom".into(),
            },
            ..Default::default()
        };
        let mut picks: BTreeMap<ModelRole, RoleModel> = BTreeMap::new();
        match roles {
            AgentRoles::Auto(_) => {
                plan.check_enabled = true;
                let main = MainModel { runtime_id: base.runtime_id.clone(), model: base.model.clone() };
                let peer = if self.routing_allows_remote(policy) { self.peer_planner() } else { None };
                let auto = adviser::plan_auto_roles(
                    &self.device(),
                    &self.live_local_models(),
                    &self.catalog_entries(),
                    &defaults::Availability::from_runtimes(&self.0.runtimes.list()),
                    &main,
                    peer.as_ref(),
                    self.cloud_planner(policy).as_ref(),
                );
                plan.notes.extend(auto.notes);
                for (role, pick) in [(ModelRole::Plan, auto.plan), (ModelRole::Act, auto.act), (ModelRole::Summarize, auto.summarize)] {
                    if let Some(p) = pick {
                        picks.insert(role, self.role_model(&p));
                    }
                }
            }
            AgentRoles::Custom(rp) => {
                plan.check_enabled = rp.check.is_some();
                for role in ModelRole::ALL {
                    let Some(id) = rp.get(role).filter(|s| !s.is_empty()) else { continue };
                    match self.profile_routed_for_session(id, session_id) {
                        Ok((p, _)) => {
                            if !policy.allows_remote() && self.is_remote_runtime(&p.runtime_id) {
                                plan.notes.push(format!(
                                    "Il profilo remoto «{id}» del ruolo {} è bloccato dalla modalità Solo locale della sessione: uso il modello dell'agente.",
                                    role.as_str()
                                ));
                                continue;
                            }
                            let can_reason = self.can_reason(&p);
                            picks.insert(role, RoleModel { profile: p, can_reason });
                        }
                        // A profile that is gone must not stop the run: that role uses the agent's own model.
                        Err(e) => plan
                            .notes
                            .push(format!("Il profilo «{id}» del ruolo {} non c'è più ({e}): uso il modello dell'agente.", role.as_str())),
                    }
                }
            }
        }
        let (_, note) = collapse_single_model_conflicts(base, &mut picks, |rt| self.0.runtimes.holds_one_model(rt));
        plan.notes.extend(note);
        for (role, m) in picks {
            plan.set(role, Some(m));
        }
        Some(plan)
    }

    fn can_reason(&self, p: &InferenceProfile) -> bool {
        self.thinking_for(p, Some(ThinkingMode::Auto)).is_some()
            || (matches!(p.runtime_id.as_str(), "aiw-peer" | "remote-openai") && name_reasons(&p.model))
    }

    fn role_model(&self, p: &RolePick) -> RoleModel {
        let mut profile = defaults::profile(p.name.clone(), &p.runtime_id, &p.model, p.context, p.cloud || p.peer);
        profile.id = format!("role:{}", p.model);
        profile.name = p.name.clone();
        let can_reason = self.can_reason(&profile);
        RoleModel { profile, can_reason }
    }

    /// Configured cloud provider that can take the `plan` role when session routing allows it.
    pub(crate) fn cloud_planner(&self, policy: SessionRoutingPolicy) -> Option<CloudPlanner> {
        if !self.routing_allows_remote(policy) {
            return None;
        }
        if !self.routing_cloud_roles().iter().any(|r| r == "plan") {
            return None;
        }
        let info = self.0.runtimes.info("remote-openai").ok()?;
        if info.status != "running" {
            return None;
        }
        let model = router::cloud_model_for(&info, Some("plan"))?;
        let context = router::remote_max_context(&info).unwrap_or(128_000);
        Some(CloudPlanner { runtime_id: "remote-openai".into(), name: info.name, model, context })
    }

    /// The paired device that could take the `plan` role: online, with a model on its gateway, and
    /// the `aiw-peer` runtime pointing at it. The most powerful one if there are several.
    pub(crate) fn peer_planner(&self) -> Option<PeerPlanner> {
        let gateway = self.0.runtimes.settings("aiw-peer").ok()?.get("base_url")?.as_str()?.trim_end_matches('/').to_string();
        let rank = |t: &str| ["xs", "s", "m", "l", "xl"].iter().position(|x| *x == t).unwrap_or(0);
        self.peers()
            .into_iter()
            .filter(|p| p.status == "online" && format!("{}/v1", p.address) == gateway)
            .filter_map(|p| {
                let tier = p.hardware.as_ref()?.tier.clone();
                let model = p.shared_runtimes.iter().find(|m| !defaults::looks_like_embedding_model(m))?.clone();
                Some(PeerPlanner { name: p.name, tier, model })
            })
            .max_by_key(|p| rank(&p.tier))
    }
}
