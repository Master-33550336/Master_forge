#![forbid(unsafe_code)]
//! The service: composition root, compiler, planners, handlers and recovery.

pub mod handlers;
#[path = "research/mod.rs"]
pub mod mf_research;
#[path = "verify/mod.rs"]
pub mod mf_verify;

#[cfg(unix)]
pub mod root;
