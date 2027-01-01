//! Source generators. Generated code is data here.

mod scalar;
mod scan;
pub use scalar::{RustPackage, rust};
pub use scan::{ScanError, ScanPlan, plan};

#[cfg(test)]
mod tests;
