//! # ivaldi-core
//!
//! Core library for ivaldi-mcp: precision file operations for AI Agents.
//!
//! ## PURPOSE
//!
//! This crate contains the business logic, types, and traits that power ivaldi.
//! It is interface-agnostic - both CLI and MCP server depend on this crate.
//!
//! ## ARCHITECTURE
//!
//! ```text
//! ivaldi-core/src/
//! ├── response.rs, advisory.rs, error.rs → IvaldiResponse<T>, advisories, errors
//! ├── navigate/, list/, observe/         → find, list, read / search / analyze (vecq)
//! ├── mutate/, ast_edit/, markdown/      → write and edit by element, symbol, section
//! ├── undo/                              → operation journal and pre-edit backups
//! └── session/, heuristics/, wisdom.rs, policy.rs, config.rs, meta.rs
//! ```
//!
//! ## KEY TYPES
//!
//! - [`IvaldiResponse<T>`] - All operations return this wrapper
//! - [`AdvisoryMessage`] - Third channel messages (tool/server/adt)
//! - [`error::IvaldiError`] - Structured errors with codes and hints
//!
//! ## THE THIRD CHANNEL (stdinfo)
//!
//! Every response includes an optional `advisory` field:
//!
//! ```json
//! {
//!   "isError": false,
//!   "content": { ... },
//!   "advisory": [
//!     { "source": "adt", "level": "suggest", "message": "..." }
//!   ]
//! }
//! ```
//!
//! This enables coaching without failure - agents receive wisdom even on success.
//!
//! ## PHILOSOPHY
//!
//! 1. **All operations return IvaldiResponse** - never raw data
//! 2. **Advisory channel always available** - populated when relevant
//! 3. **Pre-flight validation** - check before write, not after
//! 4. **Operations are journaled** - undo stack for recovery
//! 5. **AST-first editing** - node references, not line numbers
//!
//! See `docs/AGENTS.md` (the agent contract) and `docs/ADVISORIES.md` (the Third Channel).

pub mod advisory;
pub mod ast_edit; // Phase 2
pub mod config; // Global Configuration
pub mod error;
pub mod heuristics; // The Opinion Module
pub mod list;
pub mod markdown; // Sections as addresses: `section: ["Title", "Tasks"]`
pub mod meta;
pub mod mutate; // Phase 1.4 (The Hammer)
pub mod navigate; // Phase 1 (Radar)
pub mod observe; // Phase 1 (Telescope)
pub mod response; // Phase 1 (Sensors)
pub mod session; // Phase 4 (Sessions)
pub mod undo; // Phase 1.4 (Journal)
pub mod util;
pub mod wisdom; // Phase 4 (The Wisdom Layer)

pub use advisory::{AdvisoryLevel, AdvisoryMessage, AdvisorySource};
pub use meta::IdeMetadata;
pub use response::IvaldiResponse;
pub mod execution;
pub mod policy;
