use cedar_policy::{
    Authorizer, Context, Decision, Entities, EntityUid, Policy, PolicyId, PolicySet, Request,
};
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::sync::Arc;

use thiserror::Error;
use tracing::info;

#[derive(Debug, Error)]
pub enum PolicyError {
    #[error("Failed to parse policy: {0}")]
    ParseError(Box<cedar_policy::ParseErrors>),
    #[error("IO error: {0}")]
    IoError(#[from] std::io::Error),
    #[error("Policy error: {0}")]
    PolicySetError(Box<cedar_policy::PolicySetError>),
    #[error("Invalid entity: {0}")]
    EntityError(String),
    /// A load failure at a known site: `path` names the directory that could
    /// not be read, or the `.cedar` file that broke (read, parse, or
    /// policy-set rejection). WHY this variant exists: an operator with five
    /// policy files must be told WHICH one is garbage — a bare parse error
    /// lost the file and sent them hunting. The chain reads "Failed to load
    /// policy from <path>: <cause>".
    #[error("Failed to load policy from {path}: {source}")]
    PolicyFile {
        path: PathBuf,
        source: Box<PolicyError>,
    },
}

impl From<cedar_policy::ParseErrors> for PolicyError {
    fn from(err: cedar_policy::ParseErrors) -> Self {
        PolicyError::ParseError(Box::new(err))
    }
}

impl From<cedar_policy::PolicySetError> for PolicyError {
    fn from(err: cedar_policy::PolicySetError) -> Self {
        PolicyError::PolicySetError(Box::new(err))
    }
}

/// The PolicyEngine enforces permissions using Cedar.
pub struct PolicyEngine {
    policy_set: Arc<PolicySet>,
    authorizer: Authorizer,
}

impl PolicyEngine {
    /// Create a new PolicyEngine, loading all `.cedar` files from the given
    /// directory (if provided).
    ///
    /// # Fail closed at load
    ///
    /// Every load failure — an unreadable directory, a file that cannot be
    /// read, a parse failure, a policy-set rejection — is wrapped in
    /// [`PolicyError::PolicyFile`] so the error chain names the offending
    /// file. What a load failure MEANS is the caller's decision; the server
    /// refuses to start on one (`ivaldi-server/src/state.rs`): a policy
    /// directory that exists but will not load is never allow-all. A typo'd
    /// policy file is exactly the moment silence is worst — the README/ACL
    /// promise the gate fails closed, and guard-first doctrine forbids a
    /// silent fallback to permit.
    pub fn new(policy_dir: Option<&Path>) -> Result<Self, PolicyError> {
        let mut policy_set = PolicySet::new();
        let mut loaded_any = false;

        if let Some(dir) = policy_dir.filter(|d| d.exists()) {
            let read_dir = std::fs::read_dir(dir).map_err(|e| PolicyError::PolicyFile {
                path: dir.to_path_buf(),
                source: Box::new(PolicyError::IoError(e)),
            })?;
            for entry in read_dir {
                let entry = entry.map_err(|e| PolicyError::PolicyFile {
                    path: dir.to_path_buf(),
                    source: Box::new(PolicyError::IoError(e)),
                })?;
                let path = entry.path();
                if path.extension().is_some_and(|ext| ext == "cedar") {
                    let src =
                        std::fs::read_to_string(&path).map_err(|e| PolicyError::PolicyFile {
                            path: path.clone(),
                            source: Box::new(PolicyError::IoError(e)),
                        })?;
                    let filename = path
                        .file_stem()
                        .map(|s| s.to_string_lossy().into_owned())
                        .unwrap_or_else(|| "default".to_string());
                    let policy_id = PolicyId::from_str(&filename).unwrap_or_else(|_| {
                        PolicyId::from_str("default").expect("'default' is a valid PolicyId")
                    });

                    let policy = Policy::parse(Some(policy_id), &src).map_err(|e| {
                        PolicyError::PolicyFile {
                            path: path.clone(),
                            source: Box::new(PolicyError::ParseError(Box::new(e))),
                        }
                    })?;
                    policy_set
                        .add(policy)
                        .map_err(|e| PolicyError::PolicyFile {
                            path: path.clone(),
                            source: Box::new(PolicyError::PolicySetError(Box::new(e))),
                        })?;
                    info!("Loaded policy file: {:?}", path);
                    loaded_any = true;
                }
            }
        }

        if !loaded_any {
            tracing::debug!("No custom policies loaded. Using default ALLOW ALL policy.");
        }

        // Base Policy: ALLOW ALL.
        // This ensures tools work by default, and users only need to add 'forbid' rules to restrict them.
        let src = r#"permit(principal, action, resource);"#;
        let policy_id = PolicyId::from_str("static_permissive").expect("literal PolicyId is valid");
        let policy = Policy::parse(Some(policy_id), src).expect("Static permissive policy failed");
        policy_set
            .add(policy)
            .expect("Failed to add permissive policy");

        Ok(Self {
            policy_set: Arc::new(policy_set),
            authorizer: Authorizer::new(),
        })
    }

    /// A permit-all engine: the base policy with no user rules — the shape
    /// of the documented DEFAULT when no policy directory exists, and of
    /// test fixtures that need no policy.
    ///
    /// This is NOT a fallback for load errors. A policy directory that
    /// exists but whose set will not load must refuse startup (fail
    /// closed); degrading to this engine on a load error is exactly the
    /// fail-open defect this gate must never have — one malformed file
    /// silently disabling the whole set.
    pub fn permissive() -> Self {
        let mut policy_set = PolicySet::new();
        // A simple "permit everything" policy
        // ID: static_permissive
        let src = r#"permit(principal, action, resource);"#;
        let policy_id = PolicyId::from_str("static_permissive").expect("literal PolicyId is valid");
        let policy = Policy::parse(Some(policy_id), src).expect("Static permissive policy failed");
        policy_set
            .add(policy)
            .expect("Failed to add permissive policy");

        Self {
            policy_set: Arc::new(policy_set),
            authorizer: Authorizer::new(),
        }
    }

    /// Check if an action is authorized
    pub fn check(
        &self,
        principal_str: &str,
        action_str: &str,
        resource_str: &str,
    ) -> Result<bool, PolicyError> {
        let principal = EntityUid::from_str(principal_str)
            .map_err(|e| PolicyError::EntityError(format!("Invalid principal: {}", e)))?;
        let action = EntityUid::from_str(action_str)
            .map_err(|e| PolicyError::EntityError(format!("Invalid action: {}", e)))?;
        let resource = EntityUid::from_str(resource_str)
            .map_err(|e| PolicyError::EntityError(format!("Invalid resource: {}", e)))?;

        let request = Request::new(principal, action, resource, Context::empty(), None)
            .map_err(|e| PolicyError::EntityError(format!("Request validation error: {}", e)))?;

        let entities = Entities::empty(); // No entity hierarchy for now
        let response = self
            .authorizer
            .is_authorized(&request, &self.policy_set, &entities);

        match response.decision() {
            Decision::Allow => Ok(true),
            Decision::Deny => {
                info!(
                    "Access denied by policy. Diagnosis: {:?}",
                    response.diagnostics()
                );
                Ok(false)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::tempdir;

    #[test]
    fn test_default_allow_all() {
        let dir = tempdir().unwrap();
        let engine = PolicyEngine::new(Some(dir.path())).unwrap();

        let allowed = engine
            .check(
                "User::\"daryl\"",
                "Action::\"read_file\"",
                "Resource::\"/etc/passwd\"",
            )
            .unwrap();

        assert!(allowed, "Default policy should permit all actions");
    }

    #[test]
    fn test_explicit_forbid() {
        let dir = tempdir().unwrap();
        let policy_path = dir.path().join("secure.cedar");
        fs::write(
            &policy_path,
            r#"forbid(principal, action == Action::"delete_file", resource);"#,
        )
        .unwrap();

        let engine = PolicyEngine::new(Some(dir.path())).unwrap();

        // delete_file should be denied
        let allowed = engine
            .check(
                "User::\"daryl\"",
                "Action::\"delete_file\"",
                "Resource::\"/tags\"",
            )
            .unwrap();
        assert!(!allowed, "Explicit forbid should deny access");

        // other actions should still be allowed by default permit
        let allowed = engine
            .check(
                "User::\"daryl\"",
                "Action::\"read_file\"",
                "Resource::\"/tags\"",
            )
            .unwrap();
        assert!(allowed, "Other actions should still be allowed");
    }

    /// A malformed policy file must fail the load, and the error must
    /// name the OFFENDING FILE — an operator with several policy files has
    /// to be told which one is garbage.
    #[test]
    fn test_malformed_policy_names_the_offending_file() {
        let dir = tempdir().unwrap();
        fs::write(
            dir.path().join("good.cedar"),
            r#"forbid(principal, action == Action::"write_file", resource);"#,
        )
        .unwrap();
        fs::write(
            dir.path().join("broken.cedar"),
            "this is not @# cedar ] [ } {{",
        )
        .unwrap();

        let err = PolicyEngine::new(Some(dir.path()))
            .err()
            .expect("a malformed policy file must fail the load");
        let msg = err.to_string();
        assert!(
            msg.contains("broken.cedar"),
            "the error chain must name the broken file, got: {msg}"
        );
        assert!(
            !msg.contains("good.cedar"),
            "the error must not blame the valid file: {msg}"
        );
        // The chain keeps the underlying parse diagnostics reachable.
        let mut source = std::error::Error::source(&err);
        let mut saw_parse = false;
        while let Some(e) = source {
            if e.to_string().contains("parse") {
                saw_parse = true;
            }
            source = std::error::Error::source(e);
        }
        assert!(
            saw_parse,
            "the parse error must stay in the source chain: {msg}"
        );
    }
}
