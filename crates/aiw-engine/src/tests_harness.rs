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
            Err(Error::Invalid(m)) => assert!(m.contains("secret_found"), "{secret}: {m}"),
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
    assert!(matches!(e.harness_save_version(&id, long, "manuale", None), Err(Error::Invalid(_))));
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
