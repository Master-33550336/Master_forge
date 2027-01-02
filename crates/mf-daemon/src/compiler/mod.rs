//! Analysis and planning of checked designs.

mod analysis;
mod compile;
pub use compile::{CompileChecks, compile};
mod bindings;
mod schedule;
pub use bindings::{RecordLimits, current_support};
pub use schedule::{Binding, Bindings, compile_schedule};
mod kernel;
pub use kernel::{BinaryGuard, GuardError, Kernel, Operand};
mod memory;
pub use memory::{Frame, MemoryError, MemoryPlan, PoolLimits, plan_state};
mod order;
pub use order::{CommitPlan, Order, OrderError, OrderMode, OrderedRegion, Selector, plan_order};
mod rewrite;
pub mod search;
pub use analysis::{Analysis, Checked, Facts, RegionFacts, RowFacts, ValueFacts, analyse};
pub use rewrite::{
    IdentityRule, RewriteProposal, RewriteScope, RuleClass, RuleError, W2Class, apply,
};
#[cfg(test)]
mod tests;
