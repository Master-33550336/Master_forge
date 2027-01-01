#![forbid(unsafe_code)]
//! Judge revision J3: the library J2 plus the row producer for a discrete or
//! sampled output that reads a tensor above the size limit.
//!
//! Everything else is J2 itself, re-exported.
pub use forge_decision_j2::*;

mod join;
pub mod rows;
mod tensor;
