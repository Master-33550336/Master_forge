//! Analysis and planning of checked designs.

mod analysis;
pub use analysis::{Analysis, Checked, Facts, RegionFacts, RowFacts, ValueFacts, analyse};
#[cfg(test)]
mod tests;
