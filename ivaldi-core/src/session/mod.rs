pub mod conversation;
pub mod manager;
pub mod scope;
pub mod types;

pub use conversation::{ConversationContext, ConversationMode};
pub use manager::SessionManager;
pub use scope::PathScope;
pub use types::{Session, SessionMetadata};
