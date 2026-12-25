//! Harness store (PR 2a): one test per criterion of the specification.

use super::tests::engine;
use super::*;
use crate::tests_isolation::shared;
use aiw_agent::harness_tree::{HarnessRef, HarnessTree};
use std::path::PathBuf;

fn tree(files: &[(&str, &str)]) -> HarnessTree {
    let mut t = HarnessTree::default();
    for (p, c) in files {
        t.insert(p, *c).unwrap();
    }
    t
}

async fn with_agent(prompt: &str) -> (Engine, tempfile::TempDir, tempfile::TempDir, String) {
    let (e, data, ws) = engine(vec![]).await;
    let mut a = shared("scrittore", &["read_file"]);
    a.system_prompt = prompt.into();
    e.save_agent(a).unwrap();
    (e, data, ws, "scrittore".into())
}

fn root(data: &tempfile::TempDir) -> PathBuf {
    data.path().join("harness")
}

#[tokio::test]
async fn import_is_byte_for_byte_the_system_prompt() {
    for prompt in ["Sei utile.\r\nRiga due   \r\n  \u{e8}\u{1f600} \u{301}", ""] {
        let (e, _d, _w, a) = with_agent(prompt).await;
        let id = e.harness_import_agent(&a).unwrap();
        assert_eq!(e.harness_versions(&id).unwrap(), vec![0]);
        assert_eq!(e.harness_active(&id).unwrap(), Some(0));
        let t = e.harness_version(&id, 0).unwrap();
        assert_eq!(t.files.len(), 1);
        assert_eq!(t.files["prompt.md"].as_bytes(), prompt.as_bytes());
    }
}

#[tokio::test]
async fn import_leaves_the_agent_alone_and_a_new_engine_has_no_harness_folder() {
    let (e, d, _w, a) = with_agent("Sei utile.").await;
    assert!(!root(&d).exists());
    let before = e.agent(&a).unwrap();
    e.harness_import_agent(&a).unwrap();
    assert_eq!(e.agent(&a).unwrap(), before);
}

#[tokio::test]
async fn a_second_import_is_a_conflict() {
    let (e, _d, _w, a) = with_agent("Sei utile.").await;
    e.harness_import_agent(&a).unwrap();
    assert!(matches!(e.harness_import_agent(&a), Err(Error::Conflict(_))));
}

#[tokio::test]
async fn a_secret_is_refused_and_nothing_is_left_on_disk() {
    let (e, d, _w, a) = with_agent("Sei utile.").await;
    e.set_config("global", "search.brave_api_key", json!("BRAVEKEY-S3CR3T-111")).unwrap();
    let id = e.harness_import_agent(&a).unwrap();
    let skill = |body: &str| format!("---\nname: tono\ndescription: Il tono\n---\n{body}\n");
    for secret in ["BRAVEKEY-S3CR3T-111", "sk-abcdefghijklmnopqrstuvwxyz0123456789", "scrivi a mario.rossi@example.org"] {
        let t = tree(&[("prompt.md", "usa `tono`"), ("skills/tono/SKILL.md", &skill(secret))]);
        match e.harness_save_version(&id, t, "manuale", None) {
            Err(e) => assert!(e.code() == Some("harness_invalid") && e.to_string().contains("secret_found"), "{secret}: {e:?}"),
            other => panic!("{secret}: {other:?}"),
        }
        assert_eq!(e.harness_versions(&id).unwrap(), vec![0], "{secret}");
    }
    let names: Vec<_> =
        std::fs::read_dir(root(&d).join(&id)).unwrap().map(|x| x.unwrap().file_name().to_string_lossy().to_string()).collect();
    assert!(names.iter().all(|n| n == "v0" || n == "active"), "{names:?}");
}

#[tokio::test]
async fn saving_never_touches_older_versions_and_leaves_no_temp_folder() {
    let (e, d, _w, a) = with_agent("Sei utile.").await;
    let id = e.harness_import_agent(&a).unwrap();
    let v1 = tree(&[("prompt.md", "uno")]);
    assert_eq!(e.harness_save_version(&id, v1.clone(), "manuale", None).unwrap(), 1);
    let parent = Some(HarnessRef { harness_id: id.clone(), version: 1 });
    assert_eq!(e.harness_save_version(&id, tree(&[("prompt.md", "due")]), "manuale", parent).unwrap(), 2);
    assert_eq!(e.harness_version(&id, 1).unwrap(), v1);
    assert_eq!(e.harness_versions(&id).unwrap(), vec![0, 1, 2]);
    assert_eq!(e.harness_active(&id).unwrap(), Some(0), "save does not activate");
    let manifest = std::fs::read_to_string(root(&d).join(&id).join("v2").join("HARNESS.toml")).unwrap();
    assert!(manifest.contains(&format!("parent = \"{id}@v1\"")), "{manifest}");
    for entry in std::fs::read_dir(root(&d).join(&id)).unwrap() {
        assert!(!entry.unwrap().file_name().to_string_lossy().starts_with(".tmp-"));
    }
    let with_manifest = tree(&[("prompt.md", "x"), ("HARNESS.toml", "id = \"x\"")]);
    assert!(matches!(e.harness_save_version(&id, with_manifest, "manuale", None), Err(Error::Invalid(_))));
}

#[tokio::test]
async fn activation_is_checked_and_a_rollback_is_an_activation() {
    let (e, _d, _w, a) = with_agent("Sei utile.").await;
    let id = e.harness_import_agent(&a).unwrap();
    e.harness_save_version(&id, tree(&[("prompt.md", "uno")]), "manuale", None).unwrap();
    assert!(matches!(e.harness_activate(&id, 1, Some(5)), Err(Error::Conflict(_))));
    assert!(matches!(e.harness_activate(&id, 1, None), Err(Error::Conflict(_))));
    assert!(matches!(e.harness_activate(&id, 9, Some(0)), Err(Error::NotFound(_))));
    e.harness_activate(&id, 1, Some(0)).unwrap();
    assert_eq!(e.harness_active(&id).unwrap(), Some(1));
    e.harness_activate(&id, 0, Some(1)).unwrap();
    assert_eq!(e.harness_active(&id).unwrap(), Some(0));
    assert!(e.audit().iter().any(|x| x.action == "harness_activate"));
}

#[tokio::test]
async fn bad_ids_are_not_found_and_a_long_prompt_imports_but_cannot_be_saved() {
    let (e, _d, _w, a) = with_agent(&"a".repeat(6001)).await;
    for bad in ["..", "../x", "hrn_zzzz", "hrn_0123456789abcdef012", ""] {
        assert!(matches!(e.harness_versions(bad), Err(Error::NotFound(_))), "{bad}");
        assert!(matches!(e.harness_activate(bad, 0, None), Err(Error::NotFound(_))), "{bad}");
    }
    let id = e.harness_import_agent(&a).unwrap();
    let long = tree(&[("prompt.md", &"a".repeat(6001))]);
    let refused = e.harness_save_version(&id, long, "manuale", None).unwrap_err();
    assert_eq!((refused.status(), refused.code()), (400, Some("harness_invalid")));
    assert!(matches!(e.harness_save_version(&id, tree(&[("prompt.md", "ok")]), "boh", None), Err(Error::Invalid(_))));
}

#[cfg(unix)]
#[tokio::test]
async fn a_link_in_a_version_is_invalid_on_read() {
    let (e, d, _w, a) = with_agent("Sei utile.").await;
    let id = e.harness_import_agent(&a).unwrap();
    std::os::unix::fs::symlink("/etc/hostname", root(&d).join(&id).join("v0").join("link.md")).unwrap();
    assert!(matches!(e.harness_version(&id, 0), Err(Error::Invalid(_))));
}

#[tokio::test]
async fn the_backup_includes_the_harness_folder() {
    let (e, d, _w, a) = with_agent("Sei utile.").await;
    let id = e.harness_import_agent(&a).unwrap();
    let out = d.path().join("b.tar.gz");
    let m = e.backup_create(&crate::backup::BackupOptions::default(), &out).unwrap();
    assert!(
        m.files.iter().any(|f| f.path == format!("harness/{id}/v0/prompt.md")),
        "{:?}",
        m.files.iter().map(|f| &f.path).collect::<Vec<_>>()
    );
    assert!(m.files.iter().any(|f| f.path == format!("harness/{id}/active")));
}

#[cfg(unix)]
#[tokio::test]
async fn a_link_for_the_harness_or_version_folder_is_invalid() {
    let (e, d, _w, a) = with_agent("Sei utile.").await;
    let id = e.harness_import_agent(&a).unwrap();
    let h = root(&d).join(&id);
    std::os::unix::fs::symlink(h.join("v0"), h.join("v1")).unwrap();
    assert!(matches!(e.harness_version(&id, 1), Err(Error::Invalid(_))));
    assert!(matches!(e.harness_activate(&id, 1, Some(0)), Err(Error::Invalid(_))));
    let other = "hrn_0123456789abcdef0123";
    std::os::unix::fs::symlink(&h, root(&d).join(other)).unwrap();
    assert!(matches!(e.harness_versions(other), Err(Error::Invalid(_))));
    assert!(matches!(e.harness_version(other, 0), Err(Error::Invalid(_))));
}

#[tokio::test]
async fn only_plain_version_folders_count() {
    let (e, d, _w, a) = with_agent("Sei utile.").await;
    let id = e.harness_import_agent(&a).unwrap();
    let h = root(&d).join(&id);
    for name in ["v01", "v+1", "v-1", "v", "v1x", "v00", "x1"] {
        std::fs::create_dir(h.join(name)).unwrap();
    }
    assert_eq!(e.harness_versions(&id).unwrap(), vec![0]);
    assert_eq!(e.harness_save_version(&id, tree(&[("prompt.md", "uno")]), "manuale", None).unwrap(), 1);
}

#[tokio::test]
async fn parent_must_exist_in_the_same_harness_and_import_is_v0_only() {
    let (e, _d, _w, a) = with_agent("Sei utile.").await;
    let id = e.harness_import_agent(&a).unwrap();
    let t = || tree(&[("prompt.md", "uno")]);
    let r = |h: &str, v: u32| Some(HarnessRef { harness_id: h.to_string(), version: v });
    assert!(matches!(e.harness_save_version(&id, t(), "manuale", r(&id, 7)), Err(Error::Invalid(_))));
    assert!(matches!(e.harness_save_version(&id, t(), "manuale", r("hrn_0123456789abcdef0123", 0)), Err(Error::Invalid(_))));
    assert!(matches!(e.harness_save_version(&id, t(), "import", None), Err(Error::Invalid(_))));
    assert_eq!(e.harness_versions(&id).unwrap(), vec![0]);
    assert_eq!(e.harness_save_version(&id, t(), "manuale", r(&id, 0)).unwrap(), 1);
}

// ---- PR 3b: the link to the runner ----

use crate::harness::effective_prompt;
use aiw_agent::harness_tree::{HarnessManifest, Scope};
use aiw_core::api::{AgentHarnessBinding, HarnessMode};

fn bind(mode: HarnessMode, id: &str) -> AgentHarnessBinding {
    AgentHarnessBinding { mode, harness_id: Some(id.into()) }
}

/// A domain harness written by hand (the store has no way to make one yet): `v0` with `prompt` and the manifest, active `0`.
fn domain_harness(d: &tempfile::TempDir, prompt: &str) -> String {
    let id = "hrn_0123456789abcdef0123".to_string();
    let m = HarnessManifest {
        id: id.clone(),
        scope: Scope::Domain,
        agent_id: None,
        domain: Some("ricerca".into()),
        parent: None,
        origin: "import".into(),
    };
    let dir = root(d).join(&id);
    std::fs::create_dir_all(dir.join("v0")).unwrap();
    std::fs::write(dir.join("v0/prompt.md"), prompt).unwrap();
    std::fs::write(dir.join("v0/HARNESS.toml"), m.render().unwrap()).unwrap();
    std::fs::write(dir.join("active"), "0\n").unwrap();
    id
}

#[tokio::test]
async fn an_agent_without_a_binding_never_loads_anything() {
    let (e, d, _w, a) = with_agent("Sei utile.").await;
    let p = e.agent(&a).unwrap();
    assert!(p.harness.is_none());
    let eff = effective_prompt(&p, |_| panic!("load must not be called"));
    assert!(matches!(eff, std::borrow::Cow::Borrowed(_)));
    assert_eq!(eff, "Sei utile.");
    assert_eq!(e.with_harness(p.clone()), p);
    let (s, _) = e.session_agent(&a).unwrap();
    assert_eq!(s.system_prompt, "Sei utile.");
    assert!(!root(&d).exists());
    // A binding in mode `none` is not a binding.
    let off = AgentProfile { harness: Some(AgentHarnessBinding::default()), ..p };
    assert_eq!(effective_prompt(&off, |_| panic!("no load")), "Sei utile.");
}

#[tokio::test]
async fn own_is_identical_after_import_follows_v1_and_the_rollback() {
    let (e, _d, _w, a) = with_agent("Sei utile.\r\n  due  ").await;
    let id = e.harness_import_agent(&a).unwrap();
    e.set_agent_harness(&a, bind(HarnessMode::Own, &id)).unwrap();
    assert_eq!(e.session_agent(&a).unwrap().0.system_prompt, "Sei utile.\r\n  due  ");
    e.harness_save_version(&id, tree(&[("prompt.md", "Nuovo metodo.")]), "manuale", None).unwrap();
    e.harness_activate(&id, 1, Some(0)).unwrap();
    assert_eq!(e.session_agent(&a).unwrap().0.system_prompt, "Nuovo metodo.");
    assert_eq!(e.agent(&a).unwrap().system_prompt, "Sei utile.\r\n  due  ", "the stored agent is untouched");
    e.harness_activate(&id, 0, Some(1)).unwrap();
    assert_eq!(e.session_agent(&a).unwrap().0.system_prompt, "Sei utile.\r\n  due  ");
}

#[tokio::test]
async fn inherit_adds_the_domain_method() {
    let (e, d, _w, a) = with_agent("Sei utile.\n\n").await;
    let id = domain_harness(&d, "\n  Cita sempre l'articolo.  \n");
    e.set_agent_harness(&a, bind(HarnessMode::Inherit, &id)).unwrap();
    assert_eq!(e.session_agent(&a).unwrap().0.system_prompt, "Sei utile.\n\n# Metodo di lavoro (ricerca)\nCita sempre l'articolo.");
}

#[tokio::test]
async fn a_broken_harness_falls_back_to_the_system_prompt() {
    let (e, d, _w, a) = with_agent("Sei utile.").await;
    let id = e.harness_import_agent(&a).unwrap();
    e.harness_save_version(&id, tree(&[("prompt.md", "Uno.")]), "manuale", None).unwrap();
    e.harness_activate(&id, 1, Some(0)).unwrap();
    e.set_agent_harness(&a, bind(HarnessMode::Own, &id)).unwrap();
    let sp = || e.session_agent(&a).unwrap().0.system_prompt;
    assert_eq!(sp(), "Uno.");
    // `active` corrupt.
    std::fs::write(root(&d).join(&id).join("active"), "boh").unwrap();
    assert_eq!(sp(), "Sei utile.");
    // `active` names a removed version.
    std::fs::write(root(&d).join(&id).join("active"), "1\n").unwrap();
    std::fs::remove_dir_all(root(&d).join(&id).join("v1")).unwrap();
    assert_eq!(sp(), "Sei utile.");
    // An empty prompt.md.
    std::fs::write(root(&d).join(&id).join("active"), "0\n").unwrap();
    std::fs::write(root(&d).join(&id).join("v0/prompt.md"), " \n").unwrap();
    assert_eq!(sp(), "Sei utile.");
    // A wrong scope: `inherit` over an agent harness, `own` over a domain harness.
    std::fs::write(root(&d).join(&id).join("v0/prompt.md"), "Ok").unwrap();
    let mut p = e.agent(&a).unwrap();
    p.harness = Some(bind(HarnessMode::Inherit, &id));
    assert_eq!(e.with_harness(p.clone()).system_prompt, "Sei utile.");
    let dom = domain_harness(&d, "Metodo");
    p.harness = Some(bind(HarnessMode::Own, &dom));
    assert_eq!(e.with_harness(p).system_prompt, "Sei utile.");
}

#[tokio::test]
async fn set_agent_harness_checks_and_none_removes_the_field() {
    let (e, d, _w, a) = with_agent("Sei utile.").await;
    assert_eq!(e.agent_harness(&a).unwrap(), AgentHarnessBinding::default());
    assert!(matches!(e.set_agent_harness("fantasma", AgentHarnessBinding::default()), Err(Error::NotFound(_))));
    assert!(matches!(e.set_agent_harness(&a, AgentHarnessBinding { mode: HarnessMode::Own, harness_id: None }), Err(Error::Invalid(_))));
    assert!(matches!(e.set_agent_harness(&a, bind(HarnessMode::Own, "hrn_0123456789abcdef0123")), Err(Error::NotFound(_))));
    let dom = domain_harness(&d, "M");
    assert!(matches!(e.set_agent_harness(&a, bind(HarnessMode::Own, &dom)), Err(Error::Unsupported(_))));
    let id = e.harness_import_agent(&a).unwrap();
    assert!(matches!(e.set_agent_harness(&a, bind(HarnessMode::Inherit, &id)), Err(Error::Unsupported(_))));
    std::fs::remove_file(root(&d).join(&id).join("active")).unwrap();
    assert!(matches!(e.set_agent_harness(&a, bind(HarnessMode::Own, &id)), Err(Error::Unsupported(_))));
    std::fs::write(root(&d).join(&id).join("active"), "0\n").unwrap();
    e.set_agent_harness(&a, bind(HarnessMode::Own, &id)).unwrap();
    assert!(e.audit().iter().any(|x| x.action == "agent.harness"));
    // A save without the field keeps it; `none` removes it from the JSON.
    let mut p = e.agent(&a).unwrap();
    p.harness = None;
    assert_eq!(e.save_agent(p).unwrap().harness, Some(bind(HarnessMode::Own, &id)));
    e.set_agent_harness(&a, AgentHarnessBinding::default()).unwrap();
    assert!(e.agent(&a).unwrap().harness.is_none());
    assert!(serde_json::to_value(e.agent(&a).unwrap()).unwrap().get("harness").is_none());
}

#[test]
fn a_domain_manifest_without_a_domain_has_no_empty_parentheses() {
    let m =
        HarnessManifest { id: "hrn_x".into(), scope: Scope::Domain, agent_id: None, domain: None, parent: None, origin: "import".into() };
    let mut t = HarnessTree::default();
    t.insert("prompt.md", "Metodo.").unwrap();
    let p = AgentProfile { harness: Some(bind(HarnessMode::Inherit, "hrn_x")), system_prompt: "Base.".into(), ..shared("a", &[]) };
    let eff = effective_prompt(&p, |_| Ok((m, t))).into_owned();
    assert_eq!(eff, "Base.\n\n# Metodo di lavoro\nMetodo.");
}

#[tokio::test]
async fn save_agent_checks_an_explicit_binding_and_none_stays_out_of_the_json() {
    let (e, _d, _w, a) = with_agent("Sei utile.").await;
    let id = e.harness_import_agent(&a).unwrap();
    let mut p = e.agent(&a).unwrap();
    p.harness = Some(bind(HarnessMode::Own, "hrn_0123456789abcdef0123"));
    assert!(matches!(e.save_agent(p.clone()), Err(Error::NotFound(_))));
    p.harness = Some(bind(HarnessMode::Inherit, &id));
    assert!(matches!(e.save_agent(p.clone()), Err(Error::Unsupported(_))));
    p.harness = Some(bind(HarnessMode::Own, &id));
    e.save_agent(p.clone()).unwrap();
    assert!(e.audit().iter().any(|x| x.action == "agent.harness"));
    p.harness = Some(AgentHarnessBinding::default());
    assert!(e.save_agent(p).unwrap().harness.is_none());
    assert!(serde_json::to_value(e.agent(&a).unwrap()).unwrap().get("harness").is_none());
}

#[tokio::test]
async fn a_subagent_runs_with_the_prompt_of_its_harness() {
    use aiw_runtimes::ScriptedBackend;
    let (e, _d, _w, a) = with_agent("Prompt originale.").await;
    let backend = ScriptedBackend::new(vec![ScriptedBackend::text_turn("fatto")]);
    e.register_native_runtime("llama-embedded", Arc::new(backend.clone()));
    let id = e.harness_import_agent(&a).unwrap();
    let n = e
        .harness_save_files(
            &id,
            [("prompt.md".to_string(), "Prompt dell'harness.".to_string())].into(),
            "manuale",
            Some(aiw_core::api::HarnessRefInfo { harness_id: id.clone(), version: 0 }),
        )
        .unwrap();
    e.harness_activate(&id, n, Some(0)).unwrap();
    e.set_agent_harness(&a, bind(HarnessMode::Own, &id)).unwrap();
    let parent = e.agent("operator").unwrap();
    let s = e.create_session("operator", None).unwrap();
    let prof = e.profile("default").unwrap();
    let input = e.build_input_at(
        "run-p",
        &s.id,
        parent,
        prof,
        vec![],
        "ciao".into(),
        tokio_util::sync::CancellationToken::new(),
        0,
        Default::default(),
        None,
    );
    let host = crate::host::EngineHost::new(e.clone(), Some(s.id.clone()), None);
    aiw_agent::RunHost::subagent(&host, &input, &a, "lavoro", "sub-1").await.unwrap();
    let reqs = backend.requests.lock().unwrap();
    assert!(reqs[0].messages[0].text().contains("Prompt dell'harness."), "{}", reqs[0].messages[0].text());
}
