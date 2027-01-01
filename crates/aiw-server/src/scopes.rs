//! Which scope a route needs: the one table the authentication middleware consults.
//!
//! A token carries scopes (`aiw_engine::tokens::Scope`); the owner token and a request from this
//! computer without a token are `full`. Every guarded route (see [`crate::security::is_guarded`])
//! has a minimum scope here:
//!
//! * `Full`: what changes this computer, its secrets or what the assistant may do: machine-level
//!   settings and `config` writes, secrets and provider keys, MCP server / hook / policy / agent /
//!   profile edits, channel and mail configuration, running and installing runtimes, downloads,
//!   training, anything that takes a path on this computer (the documents «path» import checks it
//!   again), token management and TLS, backups and diagnostics.
//! * `Device`: what a paired phone or computer does: chat and sessions, approvals, memories,
//!   knowledge base, voice, the lists of models, agents, workflows and settings (read-only), and the
//!   surfaces of the next three scopes too.
//! * `Gateway`: the OpenAI/Anthropic-compatible `/v1/*` endpoints, for third-party apps.
//! * `A2a` / `Mcp`: `/a2a` and `/mcp` only.
//!
//! A route with no entry is **denied to everything but `full`**; a test walks the routes registered
//! in `lib.rs` and fails when one has no entry, so a new route has to be classified on purpose.

use aiw_engine::tokens::Scope;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Required {
    /// Needs no token (pairing: its own code is the credential).
    Public,
    /// Any valid token, whatever its scope (a token dropping itself).
    AnyToken,
    Scope(Scope),
}

use Required::{AnyToken, Public, Scope as S};
const FULL: Required = S(Scope::Full);
const DEVICE: Required = S(Scope::Device);
const GATEWAY: Required = S(Scope::Gateway);
const A2A: Required = S(Scope::A2a);
const MCP: Required = S(Scope::Mcp);

/// `(methods, path pattern, minimum scope)`; first match wins. `*` matches one path segment, `**`
/// the rest of the path; methods are `|`-separated, `*` is every method (`HEAD` counts as `GET`).
const RULES: &[(&str, &str, Required)] = &[
    // Pairing, and the token dropping itself.
    ("POST", "/api/pair", Public),
    ("DELETE", "/api/auth/token", AnyToken),
    // Token management and TLS: the owner only.
    ("*", "/api/tokens", FULL),
    ("*", "/api/tokens/**", FULL),
    ("*", "/api/tls", FULL),
    ("*", "/api/tls/**", FULL),
    ("*", "/api/security/secrets", FULL),
    // Live gateway request logs: may inspect other clients' traffic and payloads, so the owner only.
    ("*", "/api/gateway/logs", FULL),
    ("*", "/api/gateway/logs/**", FULL),
    // The surfaces of third-party apps and paired computers.
    ("*", "/v1/**", GATEWAY),
    ("*", "/a2a", A2A),
    ("*", "/mcp", MCP),
    // AG-UI: starts an agent with its tools, so a `gateway` token is not enough (same as `/api/sessions/**`).
    ("POST", "/agui/*", DEVICE),
    // System.
    ("GET", "/api/system", DEVICE),
    ("GET", "/api/system/telemetry", DEVICE),
    ("GET", "/api/events", DEVICE),
    ("GET", "/api/containers", DEVICE),
    // The computer of an agent: starts and stops programs here and shows the address of the browser's debugging port.
    ("*", "/api/containers/computers/**", FULL),
    // The folders of this computer handed to the agents: paths of this computer, so the owner only. Read-only:
    // a folder is added in the macOS panel by the shell, there is no route that does it.
    ("*", "/api/folders", FULL),
    ("POST", "/api/kill", DEVICE),
    ("GET", "/api/update", DEVICE),
    ("*", "/api/update/**", FULL),
    // Backup and diagnostics: the owner only (a backup holds every chat and, if asked, the secrets; there is no restore route).
    ("*", "/api/backup", FULL),
    ("*", "/api/backup/**", FULL),
    ("*", "/api/diagnostics", FULL),
    // Harness store: the prompts are the person's, so the owner only, reads included.
    ("*", "/api/harness", FULL),
    ("*", "/api/harness/**", FULL),
    // Runtimes.
    ("GET", "/api/runtimes", DEVICE),
    ("POST", "/api/runtimes/refresh", DEVICE),
    ("*", "/api/runtimes/**", FULL),
    // Models.
    ("GET", "/api/models", DEVICE),
    ("POST", "/api/model-preview", DEVICE),
    ("GET", "/api/models/catalog", DEVICE),
    ("GET", "/api/recommend", DEVICE),
    ("GET", "/api/route", DEVICE),
    ("GET", "/api/models/providers", DEVICE),
    ("GET", "/api/models/search", DEVICE),
    ("GET", "/api/models/remote", DEVICE),
    ("GET", "/api/models/downloads", DEVICE),
    ("*", "/api/models/**", FULL),
    // Profiles, agents, teams, remote agents.
    ("GET", "/api/profiles", DEVICE),
    ("*", "/api/profiles/**", FULL),
    ("GET", "/api/agents", DEVICE),
    ("GET", "/api/agents/*/routing", DEVICE),
    ("*", "/api/agents/**", FULL),
    ("GET", "/api/remote-agents", DEVICE),
    ("*", "/api/remote-agents/**", FULL),
    ("GET", "/api/teams", DEVICE),
    ("GET", "/api/teams/*", DEVICE),
    ("*", "/api/teams/**", FULL),
    // Policy and hooks: what the assistant may do.
    ("GET", "/api/policy", DEVICE),
    ("*", "/api/policy", FULL),
    // Pure: it only tells how a command line is split into simple commands.
    ("POST", "/api/policy/analyze", DEVICE),
    ("*", "/api/hooks", FULL),
    // Sessions and runs.
    ("*", "/api/sessions", DEVICE),
    // All the chats leave (or enter) in one file: the owner only, like the backup.
    ("GET", "/api/sessions/export", FULL),
    ("POST", "/api/sessions/import", FULL),
    ("DELETE", "/api/sessions/*/worktree", FULL),
    ("POST", "/api/sessions/*/worktree/apply", FULL),
    ("*", "/api/sessions/**", DEVICE),
    ("POST", "/api/runs/*/rewind", FULL),
    ("*", "/api/runs/**", DEVICE),
    ("*", "/api/approvals", DEVICE),
    ("*", "/api/approvals/**", DEVICE),
    // Questions of the agent: a paired device answers them like the confirmations. A secret is different: it goes to
    // where the settings, the provider tokens and the connectors are kept, which a device cannot touch (`full`).
    ("GET", "/api/questions", DEVICE),
    ("POST", "/api/questions/*", DEVICE),
    ("GET", "/api/secret-requests", DEVICE),
    ("POST", "/api/secret-requests/*", FULL),
    // The live view of the controlled browser and the human takeover: the page may show a logged-in session (mail, bank),
    // so the owner only. A paired device does not see it nor drive it (the questions it may answer, above, do not give it).
    ("*", "/api/browser", FULL),
    // The one exception: a phone may ASK to look and, once the computer said yes (a `full` route below), get frames of
    // the page. Read-only: no input, no control, no dialog. See `aiw_engine::browser_view`.
    ("GET", "/api/browser/view", DEVICE),
    ("POST", "/api/browser/view/request", DEVICE),
    ("GET", "/api/browser/view/frame", DEVICE),
    ("*", "/api/browser/**", FULL),
    ("*", "/api/proposals", DEVICE),
    ("*", "/api/proposals/**", DEVICE),
    // Background tasks: a paired phone watches them, pauses them, talks to them and resumes them, like the proposals
    // that start them. What they may do is bounded by the same confirmations as any run.
    ("*", "/api/tasks", DEVICE),
    ("*", "/api/tasks/**", DEVICE),
    // Lessons: a paired device may list and reject pending lessons, but approving writes owner-trusted
    // `AGENTS.md` and `skills/<slug>/SKILL.md` files in the data directory, so only the owner (`full`).
    ("GET", "/api/lessons", DEVICE),
    ("POST", "/api/lessons/*/reject", DEVICE),
    ("*", "/api/lessons", FULL),
    ("*", "/api/lessons/**", FULL),
    // Memory and knowledge base (the handlers refuse path imports to anyone who is not local).
    ("*", "/api/memories", DEVICE),
    ("*", "/api/memories/**", DEVICE),
    ("*", "/api/kb/**", DEVICE),
    // Channels and mail: configuration of this computer's accounts.
    ("*", "/api/channels", FULL),
    ("*", "/api/channels/**", FULL),
    // Linking accounts into one conversation is the owner's decision.
    ("*", "/api/contexts", FULL),
    ("*", "/api/contexts/**", FULL),
    // Email drafts: a paired device may look at them and refuse or withdraw one (both only stop an email); writing,
    // changing, deleting and above all sending one is the owner's.
    ("GET", "/api/email-drafts", DEVICE),
    ("GET", "/api/email-drafts/*", DEVICE),
    ("POST", "/api/email-drafts/*/reject", DEVICE),
    ("POST", "/api/email-drafts/*/cancel", DEVICE),
    ("*", "/api/email-drafts", FULL),
    ("*", "/api/email-drafts/**", FULL),
    ("*", "/api/connectors/**", FULL),
    // The proactive assistant.
    ("*", "/api/proactive/**", DEVICE),
    // Workflows.
    ("GET", "/api/workflows", DEVICE),
    ("GET", "/api/workflows/runs", DEVICE),
    ("POST", "/api/workflows/*/run", DEVICE),
    ("*", "/api/workflows/**", FULL),
    // Device mesh: this computer's own paired devices.
    ("*", "/api/mesh", FULL),
    ("*", "/api/mesh/**", FULL),
    ("*", "/api/pairing/qr", FULL),
    // Voice.
    ("*", "/api/voice", DEVICE),
    ("*", "/api/voice/**", DEVICE),
    // Tools and MCP servers.
    ("GET", "/api/tools", DEVICE),
    ("*", "/api/tools/**", FULL),
    ("GET", "/api/mcp/servers", DEVICE),
    ("*", "/api/mcp/servers", FULL),
    ("*", "/api/mcp/servers/**", FULL),
    ("GET", "/api/mcp/prompts", DEVICE),
    ("POST", "/api/mcp/prompts/get", DEVICE),
    // Saved prompt library: a paired device reads it (slash commands), only the owner writes it.
    ("GET", "/api/prompts", DEVICE),
    ("*", "/api/prompts", FULL),
    ("*", "/api/prompts/**", FULL),
    ("GET", "/api/mcp/elicitations", DEVICE),
    ("POST", "/api/mcp/elicitations/*", DEVICE),
    ("*", "/api/mcp/**", FULL),
    // Settings, activity log, exports.
    ("GET", "/api/config", DEVICE),
    ("*", "/api/config", FULL),
    ("GET", "/api/audit", DEVICE),
    ("*", "/api/traces/**", FULL),
    // Evaluation, optimisation, training.
    ("GET", "/api/evals", DEVICE),
    ("GET", "/api/evals/*", DEVICE),
    ("POST", "/api/evals/*/reward", DEVICE),
    // Starting an eval run (`POST /api/evals/*/runs`) can execute unsandboxed `command` graders
    // and `auto`-mode agent runs, so it stays `FULL` along with suite edits and optimisation.
    ("*", "/api/evals/**", FULL),
    ("GET", "/api/prompt-optimizations", DEVICE),
    ("GET", "/api/prompt-optimizations/*", DEVICE),
    ("*", "/api/prompt-optimizations/**", FULL),
    ("GET", "/api/eval-runs", DEVICE),
    ("GET", "/api/eval-runs/**", DEVICE),
    ("GET", "/api/trainers", DEVICE),
    ("*", "/api/trainers/**", FULL),
    ("GET", "/api/train/doctor", DEVICE),
    ("GET", "/api/train/jobs", DEVICE),
    ("GET", "/api/train/jobs/*", DEVICE),
    ("GET", "/api/train/jobs/*/log", DEVICE),
    ("*", "/api/train/**", FULL),
    ("GET", "/api/datasets", DEVICE),
    ("GET", "/api/datasets/*", DEVICE),
    ("*", "/api/datasets", FULL),
    ("*", "/api/datasets/**", FULL),
    ("*", "/api/dataset-import", FULL),
    ("GET", "/api/adapters", DEVICE),
    ("GET", "/api/adapters/*", DEVICE),
    ("*", "/api/adapters/**", FULL),
];

fn matches_pattern(pattern: &str, path: &str) -> bool {
    let mut pat = pattern.split('/');
    let mut seg = path.split('/');
    loop {
        match (pat.next(), seg.next()) {
            (None, None) => return true,
            (Some("**"), _) => return true,
            (Some("*"), Some(s)) if !s.is_empty() => {}
            (Some(p), Some(s)) if p == s => {}
            _ => return false,
        }
    }
}

fn matches_method(methods: &str, method: &str) -> bool {
    let method = if method.eq_ignore_ascii_case("HEAD") { "GET" } else { method };
    methods == "*" || methods.split('|').any(|m| m.eq_ignore_ascii_case(method))
}

/// The scope the route needs, or `None` when the table has no decision for it (the middleware then
/// asks for `full`).
pub(crate) fn required_scope(method: &str, path: &str) -> Option<Required> {
    let path = if path.len() > 1 { path.trim_end_matches('/') } else { path };
    RULES.iter().find(|(m, p, _)| matches_method(m, method) && matches_pattern(p, path)).map(|(_, _, r)| *r)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patterns() {
        assert!(matches_pattern("/api/sessions/*/messages", "/api/sessions/s1/messages"));
        assert!(!matches_pattern("/api/sessions/*/messages", "/api/sessions//messages"));
        assert!(!matches_pattern("/api/sessions/*", "/api/sessions/a/b"));
        assert!(matches_pattern("/api/models/**", "/api/models/hf-cache:org/repo/file.gguf"));
        assert!(matches_pattern("/v1/**", "/v1/chat/completions"));
        assert!(!matches_pattern("/v1/**", "/v2/x"));
        assert!(matches_pattern("/api/tokens/**", "/api/tokens/tok_1/rotate"));
        assert!(!matches_pattern("/api/tokens", "/api/tokens/x"));
    }

    #[test]
    fn harness_store_is_owner_only() {
        for (m, p) in [
            ("GET", "/api/harness"),
            ("GET", "/api/harness/hrn_x"),
            ("POST", "/api/harness/import"),
            ("GET", "/api/harness/hrn_x/versions/0"),
            ("POST", "/api/harness/hrn_x/versions"),
            ("POST", "/api/harness/hrn_x/activate"),
            ("GET", "/api/agents/a/harness"),
            ("PUT", "/api/agents/a/harness"),
        ] {
            assert_eq!(required_scope(m, p), Some(FULL), "{m} {p}");
        }
    }

    #[test]
    fn first_match_wins_and_methods_are_distinguished() {
        assert_eq!(required_scope("GET", "/api/models"), Some(DEVICE));
        assert_eq!(required_scope("DELETE", "/api/models/some/model.gguf"), Some(FULL));
        assert_eq!(required_scope("GET", "/api/models/catalog"), Some(DEVICE));
        assert_eq!(required_scope("PUT", "/api/config"), Some(FULL));
        assert_eq!(required_scope("GET", "/api/config"), Some(DEVICE));
        assert_eq!(required_scope("HEAD", "/api/config"), Some(DEVICE));
        assert_eq!(required_scope("POST", "/api/sessions/s/runs"), Some(DEVICE));
        assert_eq!(required_scope("POST", "/api/sessions/s/worktree/apply"), Some(FULL));
        assert_eq!(required_scope("GET", "/api/sessions/export"), Some(FULL));
        assert_eq!(required_scope("POST", "/api/sessions/import"), Some(FULL));
        assert_eq!(required_scope("GET", "/api/sessions/s/export"), Some(DEVICE));
        assert_eq!(required_scope("POST", "/v1/chat/completions"), Some(GATEWAY));
        assert_eq!(required_scope("POST", "/v1/responses"), Some(GATEWAY));
        assert_eq!(required_scope("GET", "/v1/responses/resp_1"), Some(GATEWAY));
        assert_eq!(required_scope("DELETE", "/v1/responses/resp_1"), Some(GATEWAY));
        assert_eq!(required_scope("POST", "/mcp"), Some(MCP));
        assert_eq!(required_scope("POST", "/api/pair"), Some(Public));
        assert_eq!(required_scope("GET", "/api/tokens/"), Some(FULL), "a trailing slash does not change the decision");
        assert_eq!(required_scope("GET", "/api/lessons"), Some(DEVICE));
        assert_eq!(required_scope("POST", "/api/lessons/les_1/reject"), Some(DEVICE));
        assert_eq!(required_scope("POST", "/api/lessons/les_1/approve"), Some(FULL));
        assert_eq!(required_scope("POST", "/api/lessons/les_1/approve/"), Some(FULL));
        assert_eq!(required_scope("POST", "/api/lessons"), Some(FULL));
        assert_eq!(required_scope("GET", "/api/prompts"), Some(DEVICE));
        assert_eq!(required_scope("POST", "/api/prompts"), Some(FULL));
        assert_eq!(required_scope("PATCH", "/api/prompts/prm_1"), Some(FULL));
        assert_eq!(required_scope("DELETE", "/api/prompts/prm_1"), Some(FULL));
        assert_eq!(required_scope("PATCH", "/api/nothing-here"), None);
    }

    /// Adding or changing an MCP server (it can run a command on this computer), confirming its command
    /// and reconnecting it are the owner's: no paired device, gateway, A2A or MCP token gets there.
    #[test]
    fn mcp_servers_can_only_be_changed_with_the_owner_scope() {
        for (method, path) in [
            ("POST", "/api/mcp/servers"),
            ("PUT", "/api/mcp/servers"),
            ("DELETE", "/api/mcp/servers/s1"),
            ("POST", "/api/mcp/servers/s1/approve"),
            ("POST", "/api/mcp/servers/s1/reconnect"),
            ("POST", "/api/mcp/servers/s1/oauth/start"),
            ("DELETE", "/api/mcp/servers/s1/oauth"),
            ("PUT", "/api/config"),
            ("PUT", "/api/policy"),
        ] {
            assert_eq!(required_scope(method, path), Some(FULL), "{method} {path}");
        }
        // A device may see the list, not change it.
        assert_eq!(required_scope("GET", "/api/mcp/servers"), Some(DEVICE));
        assert_eq!(required_scope("POST", "/api/policy/analyze"), Some(DEVICE));
    }

    /// Starting an evaluation run can execute unsandboxed `command` graders and `auto`-mode agents,
    /// so it requires the owner (`FULL`) scope while read-only routes and answer-only reward stay `DEVICE`.
    #[test]
    fn starting_eval_runs_requires_full_scope() {
        assert_eq!(required_scope("POST", "/api/evals/canary/runs"), Some(FULL));
        assert_eq!(required_scope("PUT", "/api/evals/canary"), Some(FULL));
        assert_eq!(required_scope("DELETE", "/api/evals/canary"), Some(FULL));
        assert_eq!(required_scope("POST", "/api/evals/canary/optimize"), Some(FULL));
        assert_eq!(required_scope("GET", "/api/evals"), Some(DEVICE));
        assert_eq!(required_scope("GET", "/api/evals/canary"), Some(DEVICE));
        assert_eq!(required_scope("GET", "/api/eval-runs"), Some(DEVICE));
        assert_eq!(required_scope("GET", "/api/eval-runs/evr_1"), Some(DEVICE));
        assert_eq!(required_scope("POST", "/api/evals/canary/reward"), Some(DEVICE));
    }

    #[test]
    fn gateway_logs_are_owner_only() {
        for (method, path) in [
            ("GET", "/api/gateway/logs"),
            ("DELETE", "/api/gateway/logs"),
            ("GET", "/api/gateway/logs/stream"),
            ("PUT", "/api/gateway/logs/capture"),
        ] {
            assert_eq!(required_scope(method, path), Some(FULL), "{method} {path}");
        }
    }
}
