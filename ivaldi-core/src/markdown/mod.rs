//! # Markdown addressing
//!
//! ## PURPOSE
//! Markdown sections as first-class addresses: `section: ["Title", "Tasks"]`
//! `section: ["Title", "Tasks"]` names the content under a heading path, so
//! an agent toggles, appends, edits, reads and searches "the list under
//! X/Tasks" without a line number. Primitive: vecq's
//! `attributes.heading_path` on every Markdown element.

pub mod sections;

pub use sections::{Section, SectionRefusal, resolve_section, section_paths};
