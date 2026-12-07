//! # Sessions — named work, kept in the project
//!
//! ## THE MODEL
//! - **No shared `default` session.** Every client that omitted a
//!   `session_id` used to attach one persisted row named `default`, and a
//!   stored row's root beat the process cwd — so a server opened in one
//!   project resolved paths against whichever directory first created that
//!   row (in one observed case, a different tree for over three months). An
//!   unnamed client now gets a fresh `<dir>-<8 hex>` session.
//! - **Unnamed sessions are never persisted.** In memory only; nothing
//!   is written for a client that never asked to keep anything.
//! - **Named session state is project state.** `session_init` and
//!   `session_update` persist to `<project_root>/.ivaldi/session.toml`, next
//!   to the journal. The old global `~/.config/ivaldi/sessions.toml` is left
//!   in place, unread — deleting a user's data is their call.
//! - **A stored row never decides `./`.** `./` is the process cwd unless
//!   `session_init` names a directory; a reattached named session keeps the
//!   `./` it was explicitly given (that was an instruction, not a guess).

use super::conversation::{ConversationContext, ConversationMode};
use super::types::{Session, SessionMetadata, SessionStore};
use anyhow::{Context, Result};
use chrono::Utc;
use fs2::FileExt;
use std::fs::{self, OpenOptions};
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};

pub struct SessionManager {
    state_path: PathBuf,
    store: Arc<RwLock<SessionStore>>,
}

impl SessionManager {
    /// The named sessions of the project rooted at `project_root`.
    pub fn for_project(project_root: &Path) -> Self {
        Self::new_with_path(project_root.join(".ivaldi/session.toml"))
    }

    /// Use an explicit state file (tests).
    pub fn new_with_path(state_path: PathBuf) -> Self {
        let manager = Self {
            state_path,
            store: Arc::new(RwLock::new(SessionStore::default())),
        };
        if let Err(e) = manager.reload() {
            // A corrupt state file must not take the server down; it only
            // costs the named sessions, which the warning makes visible.
            tracing::warn!(path = %manager.state_path.display(), error = %e, "session state unreadable; starting with no named sessions");
        }
        manager
    }

    /// The fresh, unpersisted session an unnamed client gets.
    pub fn auto_session(cwd: PathBuf, project_root: PathBuf) -> Session {
        let dir = project_root
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| "session".to_string());
        let hex = uuid::Uuid::new_v4().simple().to_string();
        let now = Utc::now();
        Session {
            id: format!("{}-{}", dir, &hex[..8]),
            cwd,
            project_root,
            created_at: now,
            last_active: now,
            conversations: std::collections::HashMap::new(),
            metadata: SessionMetadata {
                label: Some(dir),
                ..SessionMetadata::default()
            },
        }
    }

    /// Attach the named session `id`, creating it from `current` when absent
    /// (unless `auto_create` is false). `cwd`, when given, becomes `./`; the
    /// caller has already resolved it inside the ceiling.
    pub fn attach(
        &mut self,
        id: &str,
        cwd: Option<PathBuf>,
        current: &Session,
        auto_create: bool,
    ) -> Result<Session> {
        let mut session = match self.get(id) {
            Some(stored) => stored,
            None if !auto_create => anyhow::bail!(
                "Session '{}' is not a named session of this project ({}) and auto_create is false",
                id,
                self.state_path.display()
            ),
            None => Session {
                id: id.to_string(),
                cwd: current.cwd.clone(),
                project_root: current.project_root.clone(),
                created_at: Utc::now(),
                last_active: Utc::now(),
                conversations: std::collections::HashMap::new(),
                // Promoting the current session keeps what the agent set on it.
                metadata: current.metadata.clone(),
            },
        };
        if let Some(cwd) = cwd {
            session.cwd = cwd;
        }
        // The state file lives in this project, so the session does too.
        session.project_root = current.project_root.clone();
        session.last_active = Utc::now();
        self.update_session(session.clone())?;
        Ok(session)
    }

    /// A named session of this project.
    pub fn get(&self, id: &str) -> Option<Session> {
        self.store
            .read()
            .expect("session store lock poisoned")
            .sessions
            .get(id)
            .cloned()
    }

    /// Insert or replace a session and persist it (this makes it named).
    pub fn update_session(&mut self, session: Session) -> Result<()> {
        self.store
            .write()
            .expect("session store lock poisoned")
            .sessions
            .insert(session.id.clone(), session.clone());
        self.persist(&session)
    }

    /// This project's named sessions.
    pub fn list(&self) -> Vec<Session> {
        let store = self.store.read().expect("session store lock poisoned");
        store.sessions.values().cloned().collect()
    }

    /// Track a conversation in a named session. Unnamed sessions are not
    /// persisted, so tracking them writes nothing.
    pub fn track_conversation(
        &mut self,
        session_id: &str,
        conversation_id: &str,
        mode: Option<ConversationMode>,
    ) -> Result<()> {
        let Some(mut session) = self.get(session_id) else {
            return Ok(());
        };
        session
            .conversations
            .entry(conversation_id.to_string())
            .and_modify(|conv| conv.touch())
            .or_insert_with(|| match mode {
                Some(ConversationMode::Incognito) => {
                    ConversationContext::new_incognito(conversation_id)
                }
                _ => ConversationContext::new(conversation_id),
            });
        session.last_active = Utc::now();
        self.update_session(session)
    }

    /// Get a conversation context from a session
    pub fn get_conversation(
        &self,
        session_id: &str,
        conversation_id: &str,
    ) -> Option<ConversationContext> {
        self.get(session_id)
            .and_then(|s| s.conversations.get(conversation_id).cloned())
    }

    fn reload(&self) -> Result<()> {
        if !self.state_path.exists() {
            return Ok(());
        }
        let content =
            fs::read_to_string(&self.state_path).context("Failed to read session state")?;
        let store: SessionStore =
            toml::from_str(&content).context("Failed to parse session state")?;
        *self.store.write().expect("session store lock poisoned") = store;
        Ok(())
    }

    /// Persist one session under an exclusive lock, re-reading the file first:
    /// two servers in the same project share it, and a blind whole-store
    /// write lets the last writer drop the other's rows (observed: two
    /// servers started together, only one row survived).
    fn persist(&self, session: &Session) -> Result<()> {
        if let Some(parent) = self.state_path.parent() {
            fs::create_dir_all(parent)?;
        }
        let lock_path = self.state_path.with_extension("lock");
        let lock = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(&lock_path)
            .context("Failed to open session lock")?;
        lock.lock_exclusive()
            .context("Failed to lock session state")?;

        let result = (|| -> Result<()> {
            self.reload()?;
            let mut store = self.store.write().expect("session store lock poisoned");
            store.sessions.insert(session.id.clone(), session.clone());
            let content =
                toml::to_string_pretty(&*store).context("Failed to serialize sessions")?;
            let tmp_path = self.state_path.with_extension("tmp");
            fs::write(&tmp_path, content)?;
            fs::rename(&tmp_path, &self.state_path)?;
            Ok(())
        })();

        let _ = lock.unlock();
        result
    }
}
