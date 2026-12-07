//! Sessions: unnamed sessions are fresh and
//! in-memory; named sessions persist in the project's `.ivaldi/session.toml`;
//! a stored row never decides `./`. (Path resolution itself is pinned in
//! `session::scope` unit tests and the server's `tier2_dot_is_cwd` wire tests.)
//!
//! These pin the session rules that were decided once before but never
//! reached the repository, so the regression went unnoticed for months.

use ivaldi_core::session::{ConversationMode, SessionManager};
use std::fs;
use std::path::PathBuf;
use tempfile::TempDir;

fn project() -> (TempDir, PathBuf) {
    let temp = TempDir::new().unwrap();
    let project = temp.path().join("cool-app");
    fs::create_dir_all(&project).unwrap();
    (temp, project)
}

fn state_file(project: &std::path::Path) -> PathBuf {
    project.join(".ivaldi/session.toml")
}

#[test]
fn test_auto_session_id_is_fresh_and_project_named() {
    let (_t, project) = project();
    let a = SessionManager::auto_session(project.clone(), project.clone());
    let b = SessionManager::auto_session(project.clone(), project.clone());
    assert_ne!(
        a.id, b.id,
        "no shared id: each unnamed client is its own session"
    );
    assert!(a.id.starts_with("cool-app-"), "{}", a.id);
    assert_eq!(a.id.len(), "cool-app-".len() + 8, "{}", a.id);
    assert_eq!(a.metadata.label.as_deref(), Some("cool-app"));
    assert_eq!(a.cwd, project);
    assert_eq!(a.project_root, project);
}

#[test]
fn test_ephemeral_session_writes_nothing() {
    let (_t, project) = project();
    let mut manager = SessionManager::for_project(&project);
    let auto = SessionManager::auto_session(project.clone(), project.clone());
    manager
        .track_conversation(&auto.id, "conv-1", Some(ConversationMode::Persist))
        .unwrap();
    assert!(
        !project.join(".ivaldi").exists(),
        "an unnamed session must not litter the project with .ivaldi/"
    );
}

#[test]
fn test_named_session_persists_to_project_state() {
    let (_t, project) = project();
    let mut manager = SessionManager::for_project(&project);
    let auto = SessionManager::auto_session(project.clone(), project.clone());
    let named = manager.attach("feature-x", None, &auto, true).unwrap();
    assert_eq!(named.id, "feature-x");
    assert_eq!(named.cwd, project);
    let content = fs::read_to_string(state_file(&project)).unwrap();
    assert!(content.contains("feature-x"), "{content}");
}

#[test]
fn test_named_session_survives_restart() {
    let (_t, project) = project();
    let auto = SessionManager::auto_session(project.clone(), project.clone());
    SessionManager::for_project(&project)
        .attach("persistent", None, &auto, true)
        .unwrap();
    let restarted = SessionManager::for_project(&project);
    assert!(restarted.list().iter().any(|s| s.id == "persistent"));
}

#[test]
fn test_named_session_root_is_not_clobbered() {
    // The inverse: the process cwd must not clobber a deliberately given ./
    let (_t, project) = project();
    let sub = project.join("sub");
    fs::create_dir_all(&sub).unwrap();
    let auto = SessionManager::auto_session(project.clone(), project.clone());
    SessionManager::for_project(&project)
        .attach("in-sub", Some(sub.clone()), &auto, true)
        .unwrap();

    let fresh = SessionManager::auto_session(project.clone(), project.clone());
    let again = SessionManager::for_project(&project)
        .attach("in-sub", None, &fresh, true)
        .unwrap();
    assert_eq!(
        again.cwd, sub,
        "a reattached named session keeps its given ./"
    );
}

#[test]
fn test_attach_without_auto_create_refuses_unknown() {
    let (_t, project) = project();
    let auto = SessionManager::auto_session(project.clone(), project.clone());
    let err = SessionManager::for_project(&project)
        .attach("nope", None, &auto, false)
        .unwrap_err();
    assert!(err.to_string().contains("auto_create is false"), "{err}");
    assert!(!state_file(&project).exists());
}

#[test]
fn test_concurrent_saves_do_not_lose_sessions() {
    // Two servers in one project share the file; each save re-reads under a
    // lock, so neither drops the other's row.
    let (_t, project) = project();
    let auto = SessionManager::auto_session(project.clone(), project.clone());
    let mut one = SessionManager::for_project(&project);
    let mut two = SessionManager::for_project(&project);
    one.attach("from-one", None, &auto, true).unwrap();
    two.attach("from-two", None, &auto, true).unwrap();
    let content = fs::read_to_string(state_file(&project)).unwrap();
    assert!(
        content.contains("from-one") && content.contains("from-two"),
        "{content}"
    );
}

#[test]
fn test_global_sessions_file_is_never_read() {
    // The old global ~/.config/ivaldi/sessions.toml is left in place, unread.
    // A project manager knows only its own .ivaldi/session.toml.
    let (t, project) = project();
    let global = t.path().join("config/sessions.toml");
    fs::create_dir_all(global.parent().unwrap()).unwrap();
    fs::write(&global, "[sessions.default]\nid = \"default\"\n").unwrap();
    let manager = SessionManager::for_project(&project);
    assert!(manager.list().is_empty());
    assert!(manager.get("default").is_none());
}
