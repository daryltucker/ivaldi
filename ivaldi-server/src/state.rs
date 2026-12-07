use anyhow::Result;
use ivaldi_core::config::GlobalConfig;
use ivaldi_core::policy::PolicyEngine;
use ivaldi_core::session::{PathScope, Session, SessionManager};
use ivaldi_server::cli;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock};

/// Shared application state
///
/// Uses Arc internally to allow cloning for use in multiple async tasks.
#[derive(Clone)]
pub struct ServerState {
    inner: Arc<StateInner>,
}

struct StateInner {
    session_manager: Mutex<SessionManager>,
    /// Always present: from startup the process cwd is `./` and the project
    /// root. `initialize` / `session_init` replace it; nothing ever
    /// leaves the server without one.
    current_session: RwLock<Session>,
    config: GlobalConfig,
    policy_engine: Arc<PolicyEngine>,
    tool_namespace: Option<String>,
    response_mode: cli::ResponseMode,
}

impl ServerState {
    pub fn new(
        config: GlobalConfig,
        tool_namespace: Option<String>,
        response_mode: cli::ResponseMode,
    ) -> Result<Self> {
        // `./` is where the client opened us. Measured in the field:
        // every server process had the right cwd — the old code ignored it in
        // favour of a stored `default` row.
        let cwd = std::env::current_dir()?;
        let session = SessionManager::auto_session(cwd.clone(), cwd.clone());
        let session_manager = SessionManager::for_project(&cwd);

        // Initialize Policy Engine using search hierarchy:
        // 1. Local (./.ivaldi/policies)
        // 2. Global (~/.config/ivaldi/policies)
        // 3. No directory found: the documented default — the permit-all
        //    base policy with no user rules.
        //
        // A directory that EXISTS is a declaration of restrictions, and the
        // load FAILS CLOSED: if the set will not load, the error propagates
        // and the server refuses to start. WHY: a typo'd .cedar file is
        // exactly the moment silence is worst — this site used to log one
        // tracing line and fall back to a permissive engine, so a single
        // garbage file silently disabled every valid `forbid` rule the
        // operator wrote. The README/ACL promise the gate fails
        // closed; guard-first doctrine forbids a silent fallback. The
        // error chain names the offending file (PolicyError::PolicyFile).
        let local_path = Path::new(".ivaldi/policies");
        let policy_path = if local_path.exists() {
            Some(local_path.to_path_buf())
        } else {
            // Check global config directory
            let xdg_config = std::env::var("XDG_CONFIG_HOME")
                .ok()
                .map(std::path::PathBuf::from)
                .or_else(|| {
                    std::env::var("HOME")
                        .ok()
                        .map(|h| std::path::PathBuf::from(h).join(".config"))
                });

            xdg_config
                .map(|p| p.join("ivaldi").join("policies"))
                .filter(|p| p.exists())
        };

        if let Some(ref path) = policy_path {
            tracing::info!(path = ?path, "Policy: loading from file");
        } else {
            tracing::info!(
                "Policy: no policy directory found; using the documented default (ALLOW ALL)"
            );
        }

        // Fail closed at load: an unloadable policy set is a refused start,
        // never a silent allow-all (see the hierarchy comment above).
        let policy_engine = match PolicyEngine::new(policy_path.as_deref()) {
            Ok(engine) => engine,
            Err(e) => {
                let dir = policy_path
                    .as_deref()
                    .map(|p| p.display().to_string())
                    .unwrap_or_else(|| "<policy directory>".to_string());
                return Err(anyhow::Error::new(e).context(format!(
                    "Cedar policy set in '{}' failed to load; refusing to start (fail closed — an unloadable policy set is never allow-all)",
                    dir
                )));
            }
        };

        Ok(Self {
            inner: Arc::new(StateInner {
                session_manager: Mutex::new(session_manager),
                current_session: RwLock::new(session),
                config,
                policy_engine: Arc::new(policy_engine),
                tool_namespace,
                response_mode,
            }),
        })
    }

    pub fn session_manager(&self) -> &Mutex<SessionManager> {
        &self.inner.session_manager
    }

    pub fn config(&self) -> &GlobalConfig {
        &self.inner.config
    }

    pub fn policy_engine(&self) -> &Arc<PolicyEngine> {
        &self.inner.policy_engine
    }

    pub fn set_session(&self, session: Session) {
        let mut guard = self
            .inner
            .current_session
            .write()
            .expect("session state lock poisoned");
        *guard = session;
    }

    /// Mark the current session active now. Called per tool call so
    /// `last_active` means what it says (it used to freeze at creation).
    pub fn touch_session(&self) {
        let mut guard = self
            .inner
            .current_session
            .write()
            .expect("session state lock poisoned");
        guard.last_active = chrono::Utc::now();
    }

    pub fn get_session(&self) -> Session {
        self.inner
            .current_session
            .read()
            .expect("session state lock poisoned")
            .clone()
    }

    /// The client named the project (`initializationOptions.project_root`):
    /// it becomes `./` and the project root, with a fresh unnamed session and
    /// that project's named-session store.
    pub fn set_project_root(&self, project_root: PathBuf) {
        *self
            .inner
            .session_manager
            .lock()
            .expect("session manager mutex poisoned") = SessionManager::for_project(&project_root);
        self.set_session(SessionManager::auto_session(
            project_root.clone(),
            project_root,
        ));
    }

    /// `./` and the ceiling for the current session.
    pub fn scope(&self) -> PathScope {
        PathScope::for_session(&self.get_session())
    }

    pub fn tool_namespace(&self) -> &Option<String> {
        &self.inner.tool_namespace
    }

    pub fn response_mode(&self) -> &cli::ResponseMode {
        &self.inner.response_mode
    }
}
