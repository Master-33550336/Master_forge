#![forbid(unsafe_code)]
//! The service: composition root, compiler, planners, handlers and recovery.

// Checked design analyses and planning.
pub mod compiler;
// Source generation.
pub mod emission;
pub mod handlers;
#[path = "research/mod.rs"]
pub mod mf_research;
#[path = "verify/mod.rs"]
pub mod mf_verify;
