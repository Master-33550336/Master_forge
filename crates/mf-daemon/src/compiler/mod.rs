//! Analysis and planning of checked designs.

mod analysis;
mod order;
pub use order::{CommitPlan, Order, OrderError, OrderMode, OrderedRegion, Selector, plan_order};
mod rewrite;
pub use analysis::{Analysis, Checked, Facts, RegionFacts, RowFacts, ValueFacts, analyse};
pub use rewrite::{
    IdentityRule, RewriteProposal, RewriteScope, RuleClass, RuleError, W2Class, apply,
};
#[cfg(test)]
mod tests;
