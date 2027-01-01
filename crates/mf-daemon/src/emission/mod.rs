//! Source generators. Generated code is data here.

mod graphs;
pub use graphs::{F32Vector, Initializer, Lowering, Node, Onnx, Source, StableHlo, Target};
mod scalar;
mod stored;
pub use stored::{Codebook, Int4, Reordered};
mod scan;
pub use scalar::{RustPackage, rust};
pub use scan::{ScanError, ScanPlan, plan};

#[cfg(test)]
mod tests;

#[cfg(test)]
mod stored_tests;
