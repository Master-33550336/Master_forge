#![forbid(unsafe_code)]
//! Judge revision J2: the frozen library J1 plus the check `bool@1` and the
//! output kind `boolean` in the fold.
//!
//! Everything else is J1 itself, re-exported. Nothing of its procedure, its
//! constants, its reasons or their order is written here a second time.
pub use forge_decision::*;

pub mod boolean;
/// Replaces the fold of J1. Keys, requests and receipts stay the types of J1.
pub mod gate;
pub mod seal;
pub mod snapshot;
